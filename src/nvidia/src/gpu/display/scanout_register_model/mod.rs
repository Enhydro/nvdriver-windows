#![forbid(unsafe_code)]

//! S2 scanout-surface registration steps 2-3 (plan s8/s10.2): the
//! GMMU map and ISO ctxdma bind for a step-1-allocated scanout
//! tile. Pure composition of landed core: step-4's
//! `plan_registration_backing` contract is reused as step-2
//! pre-validation, the GA10x v2 / v3 page-table builders produce
//! the entries, and `verify_gmmu_map` walks the arena back to
//! prove VA->PA linkage before anything is installed. All checks
//! run BEFORE any arena word is written; a refusal leaves the
//! arena byte-identical.
//!
//! Kernel/hardware contact is behind the narrow [`S2StepIo`]
//! capability (implemented by the KMD integrator over BAR0 + the
//! session RM layer; host tests mock it — no raw MMIO handle
//! reaches a step signature). Per orchestrator ruling the GMMU
//! root install stays fail-closed: [`S2StepIo::install_gmmu_root`]
//! refuses until an identified RM/G5-3 map control exists.
//!
//! Root ownership, open sources only `[A]`: nouveau's kernel
//! builders (`vmmgp100.c`, `vmmgh100.c` — cited in
//! `gmmu_ga10x`/`gmmu_v3_model`) write page tables in host memory
//! and program the MMU root from the kernel; UVM likewise builds
//! tables host-side. Under GSP-RM the firmware owns client VA
//! spaces and no in-tree open source identifies a host map/root
//! control for the display video aperture: UNVERIFIED, hence the
//! retained deny at install (never an invented control ID).
//! The arena is a kernel DMA buffer (sysmem-coherent tables,
//! matching the v3 builder's fixed PDE aperture and the kernel
//! radix3 precedent).

use super::evo_ctxdma_model::ctxdma_flags_surface;
use super::present_model::PresentFormat;
use super::scanout_presenter::{PresenterError, ScanoutPresenter};
use crate::gpu::gmmu_ga10x::{
    decode_pde0_v2, decode_pte_v2, decode_single_pde_v2, va_indices_ga10x, MapAttr, PageSize,
    PageTableBuilder, Pde0Entry, PdeAperture, PteV2,
};
use crate::gpu::gmmu_v3_model::{
    decode_dual_pde_v3, decode_pde_v3, decode_pte_v3, V3MapAttr, V3PageSize, V3PageTableBuilder,
    V3PdeAperture, V3Pte, V3_MIN_ARENA_WORDS,
};
use crate::gpu::vram_vaspace_model::{
    ReserveKind, ReserveSpec, ScanoutAlloc, ScanoutArch, MAX_RESERVE_SET_ENTRIES,
    MAX_SEGMENT_RESERVATIONS,
};

/// GMMU page granularity for the scanout backing.
pub const PAGE_BYTES: u64 = 4096;

/// Session S2 GMMU arena bound in bytes: the v3 builder minimum
/// (`gmmu_v3_model::V3_MIN_ARENA_WORDS` u64 words = 4 KiB root +
/// headroom for one mapped region) covers the v2 minimum
/// (`gmmu_ga10x::TABLE_4K_WORDS` = 512 words) as well, so one
/// session-sized coherent DMA arena serves both archs.
pub const S2_ARENA_BYTES: usize = V3_MIN_ARENA_WORDS * 8;

/// Real allocation-handle resolution capability. The kernel adapter
/// implements this by calling `DXGKCB_GETHANDLEDATA` through
/// `DXGKRNL_INTERFACE` (`+0x68`, `DXGKCB_GETHANDLEDATA` contract,
/// Microsoft Learn `d3dkmddi.h`): a NULL private-data return means
/// dxgkrnl could not resolve the handle (invalid/untrusted handle or
/// allocation lifetime issue), which the kernel maps to
/// `STATUS_INVALID_HANDLE`; a non-NULL pointer returns the resolved
/// private-data value. Pure tests supply mock resolvers.
pub trait DxgkHandleDataResolver {
    fn resolve_alloc_handle_data(&self, dxgk_handle: u64) -> Option<usize>;
}

/// Opaque DXGK allocation handle validated as a caller-supplied
/// DXGK-domain identity (e.g. `DXGKARG_SETVIDPNSOURCEADDRESS.hAllocation`
/// / `DXGK_ALLOCATIONLIST.hDeviceSpecificAllocation`). The planner
/// `ScanoutAlloc.id` domain is separate and is never mixed with this
/// value. Field private: the only constructor is
/// [`ValidatedAllocHandle::validate_caller_handle`], which requires a
/// [`DxgkHandleDataResolver`] resolution result, so neither a bare
/// nonzero raw handle nor a failed/NULL resolution can be bound.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct ValidatedAllocHandle {
    dxgk_handle: u64,
}

/// Rejected construction of a [`ValidatedAllocHandle`].
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ValidatedAllocHandleError {
    ZeroHandle,
    /// `DXGKCB_GETHANDLEDATA` returned NULL (or the resolver was
    /// unavailable): dxgkrnl could not resolve the handle to the exact
    /// allocation. Kernel callers map this to `STATUS_INVALID_HANDLE`.
    UnresolvedObject,
}

impl ValidatedAllocHandle {
    /// Validate a caller-supplied DXGK allocation handle through a
    /// real resolution capability (`DXGKCB_GETHANDLEDATA` in the
    /// kernel adapter; mock resolvers in host tests). A nonzero value
    /// alone is insufficient: zero denies `ZeroHandle`, and a NULL /
    /// zero private-data resolution denies `UnresolvedObject`. No raw
    /// handle can be wrapped without the resolver returning non-NULL
    /// private data for it.
    pub fn validate_caller_handle<R: DxgkHandleDataResolver>(
        dxgk_handle: u64,
        resolver: &R,
    ) -> Result<Self, ValidatedAllocHandleError> {
        if dxgk_handle == 0 {
            return Err(ValidatedAllocHandleError::ZeroHandle);
        }
        match resolver.resolve_alloc_handle_data(dxgk_handle) {
            Some(private_data) if private_data != 0 => Ok(Self { dxgk_handle }),
            _ => Err(ValidatedAllocHandleError::UnresolvedObject),
        }
    }

    /// The opaque DXGK handle value (never a planner `alloc_id`).
    pub const fn dxgk_handle(self) -> u64 {
        self.dxgk_handle
    }
}

/// Bind a validated DXGK allocation handle to a registration slot's
/// identity: a raw `u64` cannot be bound (only [`ValidatedAllocHandle`]
/// values exist via its constructor), and any duplicate bind refuses
/// `AlreadyBound` (first bind wins).
pub fn bind_dxgk_handle(
    bound: &mut Option<ValidatedAllocHandle>,
    handle: ValidatedAllocHandle,
) -> Result<(), RegisterError> {
    if bound.is_some() {
        return Err(RegisterError::AlreadyBound);
    }
    *bound = Some(handle);
    Ok(())
}

/// Step-5 registration identity key: the bound validated DXGK
/// allocation handle value used as the allocation-identity map key, or
/// the distinct [`RegisterError::UnboundDxgkHandle`] deny when unbound.
/// There is NO planner-id fallback — the DXGK handle and planner
/// `alloc_id` domains are never mixed; registration binds this key to
/// the planner `(slot, alloc_id)` through `AllocationIdentityMap`.
pub fn registration_alloc_id(handle: Option<ValidatedAllocHandle>) -> Result<u64, RegisterError> {
    match handle {
        Some(handle) => Ok(handle.dxgk_handle()),
        None => Err(RegisterError::UnboundDxgkHandle),
    }
}

/// Step 2/3 failures. Every variant fails closed; `CapabilityRefused`
/// is the retained deny for the not-yet-ruled hardware boundaries
/// (root install, RM ctxdma alloc when unavailable).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum RegisterError {
    BadBacking(PresenterError),
    MisalignedVa,
    RangeOutOfAlloc,
    InvalidSize,
    ArchMismatch,
    GmmuV2(crate::gpu::gmmu_ga10x::GmmuError),
    GmmuV3(crate::gpu::gmmu_v3_model::V3Error),
    VerifyMismatch,
    AlreadyMapped,
    BadSlot,
    NotMapped,
    UnverifiedMap,
    AlreadyBound,
    ZeroHandle,
    ZeroChannel,
    /// Step-5 identity deny: no validated DXGK allocation handle is
    /// bound to the slot. Distinct label (never a planner-id fallback;
    /// the two identity domains are never mixed).
    UnboundDxgkHandle,
    CapabilityRefused,
}

/// Narrow hardware capability for steps 2-3 (integrator-built;
/// the kernel impl wraps BAR0 + session RM helpers). Step
/// signatures take only this trait — never a raw MMIO handle.
pub trait S2StepIo {
    /// RM handle of the window channel the ISO ctxdma binds to
    /// (0 = unknown: step 3 refuses).
    fn window_channel(&self) -> u32;
    /// Install the arena PA as the GPU VA root. FAIL-CLOSED by
    /// ruling: no identified open control yet.
    fn install_gmmu_root(&mut self, root_pa: u64) -> Result<(), RegisterError>;
    /// Alloc the NV01_CONTEXT_DMA object for the step-1 tile range
    /// `[pa, pa+size)` (h_memory derived by the impl from that
    /// range, never from a caller echo). `Err(CapabilityRefused)`
    /// when the RM alloc is unavailable at this stage.
    fn alloc_surface_ctxdma(
        &mut self,
        pa: u64,
        size: u64,
        flags: u32,
        limit_inclusive: u64,
    ) -> Result<u32, RegisterError>;
    /// Issue `NV0002_CTRL_CMD_BIND_CONTEXTDMA` (`0x20102`).
    fn bind_ctxdma(&mut self, ctxdma: u32, channel: u32) -> Result<(), RegisterError>;
    /// Bare ctxdma free (teardown per plan s8; no unbind first).
    fn free_ctxdma(&mut self, ctxdma: u32) -> Result<(), RegisterError>;
}

/// Builder write scratch, matched to the session arch by the
/// caller (mismatch refuses before any write).
pub enum WriteScratch<'a> {
    V2(&'a mut [crate::gpu::gmmu_ga10x::EntryWrite]),
    // The v3 builder shares the ga10x `EntryWrite` type (private
    // re-import in `gmmu_v3_model`), so both arms carry one type.
    V3(&'a mut [crate::gpu::gmmu_ga10x::EntryWrite]),
}

/// A validated step-2 map: every check passed before the builder
/// runs (presenter contract + 4 KiB VA alignment + page-rounded
/// end inside the allocation).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct GmmuMapPlan {
    pub va: u64,
    pub pa: u64,
    pub size_bytes: u64,
    pub arch: ScanoutArch,
    pub pages: u64,
}

/// Validate a step-2 GMMU map without touching the arena.
pub fn plan_gmmu_map(
    alloc: &ScanoutAlloc,
    arch: ScanoutArch,
    phys_base: u64,
    backing_va: u64,
) -> Result<GmmuMapPlan, RegisterError> {
    let backing = ScanoutPresenter::plan_registration_backing(
        alloc,
        phys_base,
        backing_va,
        PresentFormat::B8G8R8A8,
    )
    .map_err(RegisterError::BadBacking)?;
    if backing_va == 0 || backing_va & (PAGE_BYTES - 1) != 0 {
        return Err(RegisterError::MisalignedVa);
    }
    let size_bytes = backing
        .size_bytes
        .checked_add(PAGE_BYTES - 1)
        .map(|v| v & !(PAGE_BYTES - 1))
        .filter(|&v| v != 0)
        .ok_or(RegisterError::InvalidSize)?;
    let alloc_end = alloc
        .base
        .checked_add(alloc.size)
        .ok_or(RegisterError::RangeOutOfAlloc)?;
    let phys_end = phys_base
        .checked_add(size_bytes)
        .ok_or(RegisterError::RangeOutOfAlloc)?;
    if phys_base < alloc.base || phys_end > alloc_end {
        return Err(RegisterError::RangeOutOfAlloc);
    }
    Ok(GmmuMapPlan {
        va: backing_va,
        pa: phys_base,
        size_bytes,
        arch,
        pages: size_bytes / PAGE_BYTES,
    })
}

/// A validated step-3 bind over the step-1 slot tile range
/// (authoritative `alloc`, never a caller-supplied PA).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct CtxdmaBindPlan {
    pub pa: u64,
    pub size_bytes: u64,
    pub flags: u32,
    pub limit_inclusive: u64,
    pub channel: u32,
}

/// Validate a step-3 ctxdma bind (pitch layout only: step 1 pins
/// `ScanoutLayout::Pitch`, so the surface flags never claim BL).
pub fn plan_ctxdma_bind(
    alloc: &ScanoutAlloc,
    channel: u32,
) -> Result<CtxdmaBindPlan, RegisterError> {
    if channel == 0 {
        return Err(RegisterError::ZeroChannel);
    }
    if alloc.size == 0 || alloc.base == 0 {
        return Err(RegisterError::InvalidSize);
    }
    let limit_inclusive = alloc
        .base
        .checked_add(alloc.size - 1)
        .ok_or(RegisterError::InvalidSize)?;
    Ok(CtxdmaBindPlan {
        pa: alloc.base,
        size_bytes: alloc.size,
        flags: ctxdma_flags_surface(false),
        limit_inclusive,
        channel,
    })
}

/// Ranges reported by the GSP boot results (Item 2(d)): the
/// values the caller attestation is verified AGAINST, never
/// trusted from the caller alone. `wpr` sources from the session
/// WPR meta carveout `[gsp_fw_rsvd_start, fb_size)` (E5 F1;
/// see `from_wpr_meta`); `gfw` and `display_carve` have no
/// identified fixed FB range in the in-tree open sources
/// (`ReserveKind::Gfw`/`DisplayCarve` citations) —
/// **unidentified** until boot-result parsing sources them, so
/// they stay `None` and caller entries for those kinds refuse
/// as unverified. `vga` and `inst_vram` are the live cited
/// session ranges (kernel `ampere.rs` cited set: Vga at
/// `fb - vga_size` per-arch, InstVram fixed base/size) and are
/// attested like the other named kinds (R3).
///
/// Trust boundary (R2): fields are private. Outside this
/// module the only constructions are [`ReportedReserves::new`]
/// (range-validated) and [`ReportedReserves::from_wpr_meta`]
/// (boot-meta sourced); glue must build the reported set from
/// boot/session results, never from the caller buffer it is
/// about to attest. A fabricated reported set voids the
/// predicate — `attested_complete` likewise remains a caller
/// assertion, so glue must set it only from a completed boot
/// parse, never unconditionally.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct ReportedReserves {
    fb_size: u64,
    wpr: Option<(u64, u64)>,
    gfw: Option<(u64, u64)>,
    display_carve: Option<(u64, u64)>,
    vga: Option<(u64, u64)>,
    inst_vram: Option<(u64, u64)>,
}

impl ReportedReserves {
    /// Validated constructor for session-sourced reported
    /// ranges. Refuses (`None`) a zero framebuffer, any
    /// zero-size or out-of-FB range, and any pairwise overlap
    /// among the named ranges.
    pub fn new(
        fb_size: u64,
        wpr: Option<(u64, u64)>,
        gfw: Option<(u64, u64)>,
        display_carve: Option<(u64, u64)>,
        vga: Option<(u64, u64)>,
        inst_vram: Option<(u64, u64)>,
    ) -> Option<Self> {
        if fb_size == 0 {
            return None;
        }
        let ranges = [wpr, gfw, display_carve, vga, inst_vram];
        for range in ranges.iter().flatten() {
            check_range(fb_size, *range).ok()?;
        }
        for (i, a) in ranges.iter().flatten().enumerate() {
            for b in ranges.iter().flatten().skip(i + 1) {
                if ranges_overlap(*a, *b) {
                    return None;
                }
            }
        }
        Some(Self {
            fb_size,
            wpr,
            gfw,
            display_carve,
            vga,
            inst_vram,
        })
    }

    /// Framebuffer size the reported ranges are checked against.
    pub const fn fb_size(&self) -> u64 {
        self.fb_size
    }
    /// Reported WPR carveout range `(base, size)`, if sourced.
    pub const fn wpr(&self) -> Option<(u64, u64)> {
        self.wpr
    }
    /// Reported GFW range `(base, size)`, if sourced.
    pub const fn gfw(&self) -> Option<(u64, u64)> {
        self.gfw
    }
    /// Reported display-carve range `(base, size)`, if sourced.
    pub const fn display_carve(&self) -> Option<(u64, u64)> {
        self.display_carve
    }
    /// Reported VGA workspace range `(base, size)`, if sourced.
    pub const fn vga(&self) -> Option<(u64, u64)> {
        self.vga
    }
    /// Reported display instance-VRAM range `(base, size)`.
    pub const fn inst_vram(&self) -> Option<(u64, u64)> {
        self.inst_vram
    }

    /// Source the reported set from the boot-built WPR meta.
    /// `gfw`/`display_carve` pass through from boot-result
    /// parsing when identified; `None` until then. `vga` and
    /// `inst_vram` pass through from the session's cited set
    /// (Vga at `fb - vga_size`, InstVram fixed base/size).
    pub fn from_wpr_meta(
        meta: &crate::gpu::ga10x_wpr_meta::WprMetaV1,
        gfw: Option<(u64, u64)>,
        display_carve: Option<(u64, u64)>,
        vga: Option<(u64, u64)>,
        inst_vram: Option<(u64, u64)>,
    ) -> Self {
        // OGKM reserves [gspFwRsvdStart, fbSize): the carveout
        // base is gspFwRsvdStart (= nonWprHeapOffset, BELOW
        // gspFwWprStart by the non-WPR heap) and the size is
        // fbSize - gspFwRsvdStart (kernel_gsp_tu102.c:675,1345;
        // gsp_fw_wpr_meta.h layout diagram). Deriving from
        // gspFwWprStart would leave the non-WPR heap allocatable.
        // The single Wpr-kind carveout entry subsumes the WPR
        // proper range; `apply_reserve_set` refuses a second
        // entry of the same kind, so no separate WPR reserve
        // can (or needs to) ride alongside it.
        let wpr = if meta.gsp_fw_rsvd_start == 0 {
            None
        } else {
            Some((
                meta.gsp_fw_rsvd_start,
                meta.fb_size.saturating_sub(meta.gsp_fw_rsvd_start),
            ))
        };
        Self {
            fb_size: meta.fb_size,
            wpr,
            gfw,
            display_carve,
            vga,
            inst_vram,
        }
    }
}

/// Caller-reserve attestation failures (Item 2(d)). Fail-closed.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ReserveAttestError {
    AttestationMissing,
    TooManyEntries,
    ZeroSize,
    OutOfFb,
    Overlap,
    Duplicate,
    Mismatch,
    UnverifiedCallerRange,
}

fn ranges_overlap(a: (u64, u64), b: (u64, u64)) -> bool {
    a.0 < b.0.saturating_add(b.1) && b.0 < a.0.saturating_add(a.1)
}

fn check_range(fb_size: u64, range: (u64, u64)) -> Result<(), ReserveAttestError> {
    if range.1 == 0 {
        return Err(ReserveAttestError::ZeroSize);
    }
    match range.0.checked_add(range.1) {
        Some(end) if end <= fb_size => Ok(()),
        _ => Err(ReserveAttestError::OutOfFb),
    }
}

/// Verify the caller reserve list AGAINST the reported boot
/// ranges (not caller trust alone): the caller must attest
/// completeness, every reported required range must appear in
/// the caller list exactly once with identical base/size, and
/// no caller entry may invent a required-kind range the boot
/// results did not report. Required kinds are Wpr, Gfw,
/// DisplayCarve, Vga, and InstVram (R3: the live cited set
/// needs Vga at `fb - vga_size` and InstVram at its fixed
/// base/size attested, not generic-only). Generic validity
/// (nonzero, in-FB, disjoint, within entry bounds) is enforced
/// on both sides. `Other` entries pass generic validation
/// only — an attestation of completeness covers the named
/// kinds above, never `Other` ranges, so glue must not read
/// `Ok` as covering them.
pub fn attest_reserve_set(
    reported: &ReportedReserves,
    caller: &[ReserveSpec],
    attested_complete: bool,
) -> Result<(), ReserveAttestError> {
    if !attested_complete {
        return Err(ReserveAttestError::AttestationMissing);
    }
    if reported.fb_size == 0 {
        return Err(ReserveAttestError::OutOfFb);
    }
    if reported.wpr.is_none()
        && reported.gfw.is_none()
        && reported.display_carve.is_none()
        && reported.vga.is_none()
        && reported.inst_vram.is_none()
    {
        // Nothing sourced to attest against: an empty caller
        // list must not pass vacuously (E5 F4).
        return Err(ReserveAttestError::AttestationMissing);
    }
    if caller.len() > MAX_RESERVE_SET_ENTRIES || caller.len() > MAX_SEGMENT_RESERVATIONS {
        return Err(ReserveAttestError::TooManyEntries);
    }
    let required = [
        (ReserveKind::Wpr, reported.wpr),
        (ReserveKind::Gfw, reported.gfw),
        (ReserveKind::DisplayCarve, reported.display_carve),
        (ReserveKind::Vga, reported.vga),
        (ReserveKind::InstVram, reported.inst_vram),
    ];
    for (_, range) in required {
        if let Some(range) = range {
            check_range(reported.fb_size, range)?;
        }
    }
    for (i, (_, a)) in required.iter().enumerate() {
        for (_, b) in required.iter().skip(i + 1) {
            if let (Some(a), Some(b)) = (a, b) {
                if ranges_overlap(*a, *b) {
                    return Err(ReserveAttestError::Overlap);
                }
            }
        }
    }
    for entry in caller {
        check_range(reported.fb_size, (entry.1, entry.2))?;
    }
    for (i, entry) in caller.iter().enumerate() {
        if caller.iter().skip(i + 1).any(|other| other == entry) {
            return Err(ReserveAttestError::Duplicate);
        }
        for other in caller.iter().skip(i + 1) {
            if ranges_overlap((entry.1, entry.2), (other.1, other.2)) {
                return Err(ReserveAttestError::Overlap);
            }
        }
    }
    for (kind, range) in required {
        let mut matches = 0usize;
        let mut exact = false;
        for entry in caller {
            if entry.0 == kind {
                matches += 1;
                exact = range == Some((entry.1, entry.2));
            }
        }
        match range {
            Some(_) if matches != 1 || !exact => return Err(ReserveAttestError::Mismatch),
            None if matches != 0 => return Err(ReserveAttestError::UnverifiedCallerRange),
            _ => {}
        }
    }
    Ok(())
}

/// Per-slot step-2/3 state. Exists only after step-1 success
/// (`step1_live`); the unwind walker emits actions in exact
/// reverse order — free ctxdma, unmap GMMU, step-1 undo — each
/// exactly once, clearing state as it goes.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct S2SlotSteps {
    pub map: Option<GmmuMapPlan>,
    /// Set only after `step2_gmmu_map`'s walk-verify passes.
    /// Step 3 refuses to bind from an unverified walk.
    pub map_verified: bool,
    pub ctxdma: Option<u32>,
    pub channel: Option<u32>,
    step1_live: bool,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum UnwindAction {
    FreeCtxdma(u32),
    UnmapGmmu(GmmuMapPlan),
    UndoStep1,
}

impl Default for S2SlotSteps {
    fn default() -> Self {
        Self::new()
    }
}

impl S2SlotSteps {
    /// Fresh slot: step 1 done, steps 2-3 not started.
    pub const fn new() -> Self {
        Self {
            map: None,
            map_verified: false,
            ctxdma: None,
            channel: None,
            step1_live: true,
        }
    }

    /// Record a validated step-2 plan (marked BEFORE the arena
    /// build/install attempt so any failure unwinds truthfully).
    pub fn mark_mapped(&mut self, plan: GmmuMapPlan) -> Result<(), RegisterError> {
        if self.map.is_some() {
            return Err(RegisterError::AlreadyMapped);
        }
        self.map = Some(plan);
        self.map_verified = false;
        Ok(())
    }

    /// Record that the arena walk-verify passed for the marked
    /// plan. Only `step2_gmmu_map` calls this, after
    /// `verify_gmmu_map` succeeds; step 3 requires it.
    pub fn mark_verified(&mut self) -> Result<(), RegisterError> {
        if self.map.is_none() {
            return Err(RegisterError::NotMapped);
        }
        self.map_verified = true;
        Ok(())
    }

    /// Record the allocated ctxdma handle (marked BEFORE the bind
    /// call so a bind failure still frees it on unwind).
    pub fn mark_bound(&mut self, handle: u32, channel: u32) -> Result<(), RegisterError> {
        if self.map.is_none() {
            return Err(RegisterError::NotMapped);
        }
        if !self.map_verified {
            return Err(RegisterError::UnverifiedMap);
        }
        if self.ctxdma.is_some() {
            return Err(RegisterError::AlreadyBound);
        }
        if handle == 0 {
            return Err(RegisterError::ZeroHandle);
        }
        if channel == 0 {
            return Err(RegisterError::ZeroChannel);
        }
        self.ctxdma = Some(handle);
        self.channel = Some(channel);
        Ok(())
    }

    /// Next unwind action in exact reverse order, clearing the
    /// corresponding state. `None` when fully unwound.
    pub fn unwind_next(&mut self) -> Option<UnwindAction> {
        if let Some(handle) = self.ctxdma.take() {
            self.channel = None;
            return Some(UnwindAction::FreeCtxdma(handle));
        }
        if let Some(plan) = self.map.take() {
            self.map_verified = false;
            return Some(UnwindAction::UnmapGmmu(plan));
        }
        if self.step1_live {
            self.step1_live = false;
            return Some(UnwindAction::UndoStep1);
        }
        None
    }

    /// Snapshot of the full unwind sequence for `self` (test and
    /// pin use; does not mutate).
    pub fn unwind_order(&self) -> [Option<UnwindAction>; 3] {
        // Index-free construction (panic-site audit): the three
        // optional actions compact in exact reverse order.
        let free = self.ctxdma.map(UnwindAction::FreeCtxdma);
        let unmap = self.map.map(UnwindAction::UnmapGmmu);
        let undo = if self.step1_live {
            Some(UnwindAction::UndoStep1)
        } else {
            None
        };
        match (free, unmap, undo) {
            (Some(f), Some(u), o) => [Some(f), Some(u), o],
            (Some(f), None, o) => [Some(f), o, None],
            (None, Some(u), o) => [Some(u), o, None],
            (None, None, o) => [o, None, None],
        }
    }
}

fn apply_writes(
    arena: &mut [u64],
    arena_pa: u64,
    pa_offsets: bool,
    writes: impl Iterator<Item = (u64, u64)>,
) -> Result<(), RegisterError> {
    // v2 records arena-relative byte offsets; v3 records absolute
    // PAs (`table_pa`). Normalize both to a word index.
    for (offset, value) in writes {
        let offset = if pa_offsets {
            offset
                .checked_sub(arena_pa)
                .ok_or(RegisterError::VerifyMismatch)?
        } else {
            offset
        };
        if offset & 7 != 0 {
            return Err(RegisterError::VerifyMismatch);
        }
        let word = (offset / 8) as usize;
        let slot = arena.get_mut(word).ok_or(RegisterError::VerifyMismatch)?;
        *slot = value;
    }
    Ok(())
}

fn table_word_base(pa: u64, arena_pa: u64) -> Result<usize, RegisterError> {
    let rel = pa
        .checked_sub(arena_pa)
        .ok_or(RegisterError::VerifyMismatch)?;
    if rel & 7 != 0 {
        return Err(RegisterError::VerifyMismatch);
    }
    Ok((rel / 8) as usize)
}

fn word_at(arena: &[u64], word: usize) -> Result<u64, RegisterError> {
    arena
        .get(word)
        .copied()
        .ok_or(RegisterError::VerifyMismatch)
}

/// Walk the v2 arena to the leaf word for `va`.
fn walk_v2_leaf(arena: &[u64], arena_pa: u64, va: u64) -> Result<(usize, PteV2), RegisterError> {
    let idx = va_indices_ga10x(va).map_err(RegisterError::GmmuV2)?;
    let pde3 = decode_single_pde_v2(word_at(arena, idx.pde3)?).map_err(RegisterError::GmmuV2)?;
    let b2 = table_word_base(pde3.address, arena_pa)?;
    let pde2 =
        decode_single_pde_v2(word_at(arena, b2 + idx.pde2)?).map_err(RegisterError::GmmuV2)?;
    let b1 = table_word_base(pde2.address, arena_pa)?;
    let pde1 =
        decode_single_pde_v2(word_at(arena, b1 + idx.pde1)?).map_err(RegisterError::GmmuV2)?;
    let b0 = table_word_base(pde1.address, arena_pa)?;
    let lo = word_at(arena, b0 + idx.pde0 * 2)?;
    let hi = word_at(arena, b0 + idx.pde0 * 2 + 1)?;
    let dual = match decode_pde0_v2([lo, hi]).map_err(RegisterError::GmmuV2)? {
        Pde0Entry::Dual(d) => d,
        Pde0Entry::Huge2MPte(_) => return Err(RegisterError::VerifyMismatch),
    };
    if dual.small.aperture == PdeAperture::Invalid {
        return Err(RegisterError::VerifyMismatch);
    }
    let pt = table_word_base(dual.small.address, arena_pa)?;
    let leaf = pt + idx.pte_4k;
    Ok((leaf, decode_pte_v2(word_at(arena, leaf)?)))
}

/// Walk the v3 arena to the leaf word for `va`. Indices mirror
/// `va_indices_v3` (private in the builder module).
fn walk_v3_leaf(arena: &[u64], arena_pa: u64, va: u64) -> Result<(usize, V3Pte), RegisterError> {
    let pde4_words = (va >> 56) & 0x1;
    let pde3_idx = ((va >> 47) & 0x1ff) as usize;
    let pde2_idx = ((va >> 38) & 0x1ff) as usize;
    let pde1_idx = ((va >> 29) & 0x1ff) as usize;
    let pde0_idx = ((va >> 21) & 0xff) as usize;
    let pte_idx = ((va >> 12) & 0x1ff) as usize;
    let mut base = 0usize;
    for idxsel in [pde4_words as usize, pde3_idx, pde2_idx, pde1_idx] {
        let pde = decode_pde_v3(word_at(arena, base + idxsel)?);
        if pde.aperture == V3PdeAperture::Invalid {
            return Err(RegisterError::VerifyMismatch);
        }
        base = table_word_base(pde.address, arena_pa)?;
    }
    let lo = word_at(arena, base + pde0_idx * 2)?;
    let hi = word_at(arena, base + pde0_idx * 2 + 1)?;
    let dual = decode_dual_pde_v3([lo, hi]);
    if dual.small.aperture == V3PdeAperture::Invalid {
        return Err(RegisterError::VerifyMismatch);
    }
    let pt = table_word_base(dual.small.address, arena_pa)?;
    let leaf = pt + pte_idx;
    Ok((
        leaf,
        decode_pte_v3(word_at(arena, leaf)?).map_err(RegisterError::GmmuV3)?,
    ))
}

/// Prove every planned page walks to its planned PA. Any missing
/// or mismatched leaf is `VerifyMismatch` (fail-closed).
pub fn verify_gmmu_map(
    arena: &[u64],
    arena_pa: u64,
    plan: &GmmuMapPlan,
) -> Result<(), RegisterError> {
    let mut i = 0u64;
    while i < plan.pages {
        let va = plan.va + i * PAGE_BYTES;
        let pa = plan.pa + i * PAGE_BYTES;
        let ok = match plan.arch {
            ScanoutArch::Ampere => {
                let (_, pte) = walk_v2_leaf(arena, arena_pa, va)?;
                pte.valid && pte.address == pa
            }
            ScanoutArch::Blackwell => {
                let (_, pte) = walk_v3_leaf(arena, arena_pa, va)?;
                pte.valid && pte.address == pa
            }
        };
        if !ok {
            return Err(RegisterError::VerifyMismatch);
        }
        i += 1;
    }
    Ok(())
}

/// Zero every leaf PTE the walk can reach (best-effort over a
/// partial arena); returns the count zeroed. Directory words are
/// left for the kernel to discard with the arena once the root
/// is detached (install-side ordering, capability owner's job).
pub fn clear_gmmu_map(
    arena: &mut [u64],
    arena_pa: u64,
    plan: &GmmuMapPlan,
) -> Result<u64, RegisterError> {
    let mut cleared = 0u64;
    let mut i = 0u64;
    while i < plan.pages {
        let va = plan.va + i * PAGE_BYTES;
        let walked = match plan.arch {
            ScanoutArch::Ampere => walk_v2_leaf(arena, arena_pa, va).map(|(w, _)| w),
            ScanoutArch::Blackwell => walk_v3_leaf(arena, arena_pa, va).map(|(w, _)| w),
        };
        if let Ok(word) = walked {
            if let Some(slot) = arena.get_mut(word) {
                *slot = 0;
                cleared += 1;
            }
        }
        i += 1;
    }
    Ok(cleared)
}

/// Persistent-builder multi-slot registration session (roadmap
/// s11.7 Item 2(a)): ONE builder over ONE shared arena, created
/// once (root zeroed once at construction). Sequential slots
/// coexist: shared intermediates (root + upper tables) are
/// written once and never re-zeroed; each slot's leaf words are
/// its own. Undo is leaf-only (`clear_slot` via the builder's
/// `unmap_range` over that plan's VA range): intermediates are
/// never zeroed, so no refcounting is needed; the arena is
/// session-lifetime and cleared tables are not reclaimed.
/// Exact leaf-entry double-map across slots refuses at map time
/// (builder overlap). The builder owns the arena borrow for the
/// session's lifetime; verify/clear go through the builder, so
/// no second arena reference is needed.
pub struct GmmuRegistrationSession<'a> {
    arch: ScanoutArch,
    arena_pa: u64,
    builder: SessionBuilder<'a>,
    plans: [Option<GmmuMapPlan>; 4],
}

enum SessionBuilder<'a> {
    V2(PageTableBuilder<'a>),
    V3(V3PageTableBuilder<'a>),
}

impl<'a> GmmuRegistrationSession<'a> {
    /// Create the session over `arena` (root zeroed exactly once).
    pub fn new(
        arch: ScanoutArch,
        arena: &'a mut [u64],
        arena_pa: u64,
    ) -> Result<Self, RegisterError> {
        let builder = match arch {
            ScanoutArch::Ampere => SessionBuilder::V2(
                PageTableBuilder::new(arena, arena_pa, PdeAperture::SystemCoherent)
                    .map_err(RegisterError::GmmuV2)?,
            ),
            ScanoutArch::Blackwell => SessionBuilder::V3(
                V3PageTableBuilder::new(arena, arena_pa).map_err(RegisterError::GmmuV3)?,
            ),
        };
        Ok(Self {
            arch,
            arena_pa,
            builder,
            plans: [None; 4],
        })
    }

    pub const fn arch(&self) -> ScanoutArch {
        self.arch
    }

    pub const fn arena_pa(&self) -> u64 {
        self.arena_pa
    }

    /// The plan stored for `slot` (`None` if unmapped/bad slot).
    pub fn plan(&self, slot: usize) -> Option<GmmuMapPlan> {
        self.plans.get(slot).copied().flatten()
    }

    fn plan_mut(&mut self, slot: usize) -> Result<&mut Option<GmmuMapPlan>, RegisterError> {
        self.plans.get_mut(slot).ok_or(RegisterError::BadSlot)
    }

    /// Map `plan` into `slot` on the persistent builder, then
    /// verify every leaf by builder lookup. The builder writes
    /// the arena directly; `scratch` records the writes for
    /// callers that replay them. Refuses before any write on
    /// bad slot, occupied slot, arch/scratch mismatch.
    pub fn map_slot(
        &mut self,
        slot: usize,
        plan: GmmuMapPlan,
        scratch: WriteScratch,
    ) -> Result<(), RegisterError> {
        if self.plans.get(slot).is_none() {
            return Err(RegisterError::BadSlot);
        }
        if self.plan(slot).is_some() {
            return Err(RegisterError::AlreadyMapped);
        }
        if plan.arch != self.arch {
            return Err(RegisterError::ArchMismatch);
        }
        match (&mut self.builder, scratch) {
            (SessionBuilder::V2(builder), WriteScratch::V2(writes)) => {
                builder
                    .map_range(
                        plan.va,
                        plan.pa,
                        plan.size_bytes,
                        MapAttr::default_vram(PageSize::K4),
                        writes,
                    )
                    .map_err(RegisterError::GmmuV2)?;
            }
            (SessionBuilder::V3(builder), WriteScratch::V3(writes)) => {
                builder
                    .map_range(
                        plan.va,
                        plan.pa,
                        plan.size_bytes,
                        V3MapAttr::vram(V3PageSize::K4),
                        writes,
                    )
                    .map_err(RegisterError::GmmuV3)?;
            }
            _ => return Err(RegisterError::ArchMismatch),
        }
        *self.plan_mut(slot)? = Some(plan);
        self.verify_slot(slot)
    }

    /// Prove every page of `slot`'s plan still walks to its PA
    /// through the persistent builder.
    pub fn verify_slot(&self, slot: usize) -> Result<(), RegisterError> {
        let plan = self.plan(slot).ok_or(RegisterError::NotMapped)?;
        let mut i = 0u64;
        while i < plan.pages {
            let va = plan.va + i * PAGE_BYTES;
            let want = plan.pa + i * PAGE_BYTES;
            let ok = match &self.builder {
                SessionBuilder::V2(builder) => {
                    let found = builder.lookup(va).map_err(RegisterError::GmmuV2)?;
                    found.map(|m| m.pte.valid && m.pte.address == want)
                }
                SessionBuilder::V3(builder) => {
                    let found = builder.lookup(va).map_err(RegisterError::GmmuV3)?;
                    found.map(|m| m.pte.valid && m.pa == want)
                }
            };
            if !ok.unwrap_or(false) {
                return Err(RegisterError::VerifyMismatch);
            }
            i += 1;
        }
        Ok(())
    }

    /// Leaf-only clear of `slot` (exact reverse of `map_slot`):
    /// builder `unmap_range` over the plan VA range zeroes only
    /// that slot's leaf words; shared intermediates untouched.
    /// Returns the cleared page count; the plan is dropped only
    /// after every leaf reads unmapped.
    pub fn clear_slot(&mut self, slot: usize, scratch: WriteScratch) -> Result<u64, RegisterError> {
        let plan = self.plan(slot).ok_or(RegisterError::NotMapped)?;
        let cleared = match (&mut self.builder, scratch) {
            (SessionBuilder::V2(builder), WriteScratch::V2(writes)) => builder
                .unmap_range(plan.va, plan.size_bytes, PageSize::K4, writes)
                .map_err(RegisterError::GmmuV2)?,
            (SessionBuilder::V3(builder), WriteScratch::V3(writes)) => builder
                .unmap_range(plan.va, plan.size_bytes, V3PageSize::K4, writes)
                .map_err(RegisterError::GmmuV3)?,
            _ => return Err(RegisterError::ArchMismatch),
        } as u64;
        let mut i = 0u64;
        while i < plan.pages {
            let va = plan.va + i * PAGE_BYTES;
            let still = match &self.builder {
                SessionBuilder::V2(builder) => builder
                    .lookup(va)
                    .map_err(RegisterError::GmmuV2)?
                    .map(|m| m.pte.valid)
                    .unwrap_or(false),
                SessionBuilder::V3(builder) => builder
                    .lookup(va)
                    .map_err(RegisterError::GmmuV3)?
                    .map(|m| m.pte.valid)
                    .unwrap_or(false),
            };
            if still {
                return Err(RegisterError::VerifyMismatch);
            }
            i += 1;
        }
        *self.plan_mut(slot)? = None;
        Ok(cleared)
    }
}

/// Step 2 (GMMU map): plan (refuse-before-write) -> mark state ->
/// build arena entries -> verify by walk -> install root via the
/// capability (fail-closed today). On any error after marking,
/// the slot state stays truthful for the executor unwind.
#[allow(clippy::too_many_arguments)]
pub fn step2_gmmu_map(
    io: &mut dyn S2StepIo,
    steps: &mut S2SlotSteps,
    alloc: &ScanoutAlloc,
    arch: ScanoutArch,
    phys_base: u64,
    backing_va: u64,
    arena: &mut [u64],
    arena_pa: u64,
    scratch: WriteScratch,
) -> Result<(), RegisterError> {
    let plan = plan_gmmu_map(alloc, arch, phys_base, backing_va)?;
    steps.mark_mapped(plan)?;
    match (arch, scratch) {
        (ScanoutArch::Ampere, WriteScratch::V2(writes)) => {
            let n = {
                let mut builder =
                    PageTableBuilder::new(arena, arena_pa, PdeAperture::SystemCoherent)
                        .map_err(RegisterError::GmmuV2)?;
                builder
                    .map_range(
                        plan.va,
                        plan.pa,
                        plan.size_bytes,
                        MapAttr::default_vram(PageSize::K4),
                        writes,
                    )
                    .map_err(RegisterError::GmmuV2)?
            };
            let pairs = writes.iter().take(n).map(|w| (w.offset, w.value));
            apply_writes(arena, arena_pa, false, pairs)?;
        }
        (ScanoutArch::Blackwell, WriteScratch::V3(writes)) => {
            let n = {
                let mut builder =
                    V3PageTableBuilder::new(arena, arena_pa).map_err(RegisterError::GmmuV3)?;
                builder
                    .map_range(
                        plan.va,
                        plan.pa,
                        plan.size_bytes,
                        V3MapAttr::vram(V3PageSize::K4),
                        writes,
                    )
                    .map_err(RegisterError::GmmuV3)?
            };
            let pairs = writes.iter().take(n).map(|w| (w.offset, w.value));
            apply_writes(arena, arena_pa, true, pairs)?;
        }
        _ => return Err(RegisterError::ArchMismatch),
    }
    verify_gmmu_map(arena, arena_pa, &plan)?;
    steps.mark_verified()?;
    io.install_gmmu_root(arena_pa)?;
    Ok(())
}

/// Step 3 (ctxdma bind): the range and limit derive from the
/// authoritative step-1 `alloc`; the channel comes from the
/// capability. Handle is marked bound BEFORE the bind call so a
/// bind failure still frees it on unwind. An unavailable RM
/// alloc refuses fail-closed with nothing marked.
pub fn step3_ctxdma_bind(
    io: &mut dyn S2StepIo,
    steps: &mut S2SlotSteps,
    alloc: &ScanoutAlloc,
) -> Result<(), RegisterError> {
    if steps.map.is_none() {
        return Err(RegisterError::NotMapped);
    }
    if !steps.map_verified {
        return Err(RegisterError::UnverifiedMap);
    }
    let plan = plan_ctxdma_bind(alloc, io.window_channel())?;
    let handle =
        io.alloc_surface_ctxdma(plan.pa, plan.size_bytes, plan.flags, plan.limit_inclusive)?;
    if handle == 0 {
        return Err(RegisterError::ZeroHandle);
    }
    steps.mark_bound(handle, plan.channel)?;
    io.bind_ctxdma(handle, plan.channel)?;
    Ok(())
}

#[cfg(test)]
mod tests;

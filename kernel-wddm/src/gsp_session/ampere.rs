//! Ampere (GA10x, e.g. GA104) stage-one GSP boot: FWSEC-FRTS -> GSP falcon reset into RISC-V -> Booter Load on SEC2 ->
//! GSP RISC-V start (`kgspBootstrap_TU102`, composed in `nv_win_core::gpu::ga10x_boot::bootstrap`).
//!
//! Evidence: every building block is offline-tested in `src/nvidia`; FWSEC-FRTS alone ran on the RTX 3070 in the VFIO VM
//! (HANDOFF run #8). Booter Load, the GSP RISC-V start and everything staged here have NOT run on hardware yet.
//! Not covered: status queue link and the `GSP_INIT` RPC (stage two), sysmem flush page programming.
//!
//! Firmware files read from `\SystemRoot\System32\drivers\` at PASSIVE_LEVEL (supplied from the user's own system):
//! `gsp_ga10x.bin` (R620 GSP-RM ELF), `booter_load_ga10x.bin` and `bootloader_ga10x.bin` (bin-header images, see
//! `analysis/ampere-ga10x-gsp-boot.md` 5n).

use super::*;
use crate::dxgk::PresentGate;
use crate::firmware::load_driver_store_named;
use crate::ga10x_frts::{boot_err_code, stage_fwsec};
use nv_win_core::gpu::display::evo_gate_model::{action_for_gate, EvoGateAction};
use nv_win_core::gpu::ga10x_boot::{bootstrap, BootPlan, StagedUcode};
use nv_win_core::gpu::ga10x_falcon_ctl::{self as fctl, GSP as FGSP};
use nv_win_core::gpu::ga10x_gfw::{gfw_boot_complete, wpr2_up};
use nv_win_core::gpu::ga10x_wpr_meta::{
    self as wm, clamp_heap_to_prescrubbed, compute_layout, fw_heap_size, fw_heap_size_r570,
    read_hw_fb_inputs, LayoutInputs, WprMetaV1,
};
use nv_win_core::gpu::gsp_sequencer::opcode as seqop;
use nv_win_core::gpu::{ga10x_booter, ga10x_bootloader};
use nv_win_core::hw_gate::{evaluate_gate, Gate6Stage, GateDecision, GateInputs};

const FN_GET_GSP_STATIC_INFO: u32 = 65;
const FN_UNLOADING_GUEST_DRIVER: u32 = 47;
const FN_FREE: u32 = 10;
/// First-pixels gate (docs/EVO_CHANNEL_ALLOC_REA.md section 3), read once per GSP boot from
/// `\SystemRoot\System32\drivers\nvwin_evo_gate.txt` (first byte `'0'..='9'`; absent or anything else = 0 = off), so a
/// gate can be selected without a rebuild. Allocating the RM core channel resets the firmware's window 0 (run #84:
/// monitor went black), so the default stays off.
///   1 = class list + display root + root caps readback only (no channel allocated)
///   2 = gate 1 + retain/register Core and ONE Window push buffer and allocate both channels, NO UPDATE submitted
///   3 = gate 2 + one NOP dword kicked through the Core, then (if consumed) the Window channel (`EvoKick`)
///   4 = gate 3 with NOP + bare UPDATE instead of the NOP alone
///   9 = retired legacy experiment, explicitly denied (no Core/Window path)
///
/// Gates 3 and above submit methods to the live display engine and are additionally protected (host-safety rule,
/// 2026-12-10): see [`evo_kick_begin`].
#[inline(never)]
fn evo_gate() -> u8 {
    // SAFETY: PASSIVE_LEVEL (StartDevice); the buffer is freed when `buf` drops.
    match unsafe { crate::firmware::load_driver_store_named(b"nvwin_evo_gate.txt") } {
        Ok(buf) => {
            let bytes = buf.as_slice();
            if bytes.len() != 1 {
                return 0;
            }
            match bytes.first() {
                Some(&b) if b.is_ascii_digit() => b - b'0',
                _ => 0,
            }
        }
        Err(_) => 0,
    }
}

/// Separate, deny-only namespace for future from-scratch G5 work. It must
/// never share the legacy `nvwin_evo_gate.txt` digit namespace (where `4`
/// remains the bare-UPDATE experiment). No stage has an executor yet.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Gate5Selector {
    Disabled,
    RmOnly,
    FullModeset,
}

#[inline(never)]
fn gate5_selector() -> Gate5Selector {
    // SAFETY: PASSIVE_LEVEL (StartDevice); the buffer is freed when `buf` drops.
    let Ok(buf) = (unsafe { load_driver_store_named(b"nvwin_g5_stage.txt") }) else {
        return Gate5Selector::Disabled;
    };
    match buf.as_slice() {
        [b'1'] => Gate5Selector::RmOnly,
        [b'2'] => Gate5Selector::FullModeset,
        _ => Gate5Selector::Disabled,
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Gate5Disposition {
    Disabled,
    Denied {
        stage: Gate5Selector,
        permit: GateDecision,
    },
}

/// Gate-5 authorization state. The persistent opt-in, crash lock and
/// per-boot counter are deliberately not wired yet, so this KMD constructs
/// only a deny decision. A future implementation must not grant this permit
/// until all three persistent checks and the journal are present.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct G5MutationPermit {
    decision: GateDecision,
}

impl G5MutationPermit {
    fn consult(stage: Gate5Selector, present_gate: &PresentGate) -> Self {
        let requested_stage = match stage {
            Gate5Selector::Disabled => {
                return Self {
                    decision: GateDecision::Deny(nv_win_core::hw_gate::DenyReason::OutOfOrder),
                }
            }
            // T-a single predicate (K5): G5 stages map onto the gate-6
            // predicate owned by PresentGate (6a static <- RmOnly,
            // 6b flip <- FullModeset). No second kernel-side policy: this
            // consult is the only decision construction on this path, and
            // it denies by default until opt-in persistence lands.
            Gate5Selector::RmOnly => Gate6Stage::StaticScanout,
            Gate5Selector::FullModeset => Gate6Stage::FlipChain,
        };
        Self {
            decision: present_gate.consult_gate6(requested_stage),
        }
    }
}

/// Exact-token G5 selector dispatch. This has no executor by design: every
/// selected stage returns Denied, even if the model decision changes later.
#[inline(never)]
fn gate5_deny_dispatch(present_gate: &PresentGate) -> Gate5Disposition {
    match gate5_selector() {
        Gate5Selector::Disabled => Gate5Disposition::Disabled,
        stage => Gate5Disposition::Denied {
            stage,
            permit: G5MutationPermit::consult(stage, present_gate).decision,
        },
    }
}

fn hw_gate_decision(gate: u8) -> GateDecision {
    evaluate_gate(&GateInputs {
        opt_in_present: false,
        boot_kicks: 0,
        prev_boot_abrupt: false,
        ack_crash: false,
        requested_gate: gate,
    })
    .decision
}

/// Consult the shared hardware gate before entering any selector-controlled
/// display allocation or method path. Persistence is intentionally not wired
/// in this KMD yet, so the missing opt-in is explicit and this function always
/// denies. Do not replace this with `true` to enable a gate: the persisted
/// crash lock/counter must be wired first.
#[inline(never)]
fn evo_mutation_permit(gate: u8) -> bool {
    match hw_gate_decision(gate) {
        GateDecision::Allow => true,
        GateDecision::Deny(_) => {
            klog::record(b"EvoSafe", 1, u64::from(gate), 0, 0);
            false
        }
    }
}

/// One display-kick run per driver load (persisted lock below handles the abrupt-boot case).
static EVO_KICK_RUN: core::sync::atomic::AtomicBool = core::sync::atomic::AtomicBool::new(false);

/// Safety interlock for gate >= 3 (`EvoSafe` klog; a = reason): a display-engine kick runs only when
/// (1) the opt-in flag file `nvwin_evo_kick_ok.txt` starts with `'1'` (absent = OFF, the default),
/// (2) the persisted lock `nvwin_evo_lock.txt` does not start with `'B'` (busy): the lock is written `'B'` before the
///     kick and `'D'` after it, so a hang/bugcheck/host crash during a kick leaves `'B'` and every later boot
///     refuses until a human deletes or rewrites the file, and
/// (3) no kick run has happened in this driver load.
/// Returns whether the caller may kick; on `true` the lock now holds `'B'` and `evo_kick_end` must be called.
#[inline(never)]
fn evo_kick_begin() -> bool {
    use core::sync::atomic::Ordering;
    let first = |name: &[u8]| -> Option<u8> {
        // SAFETY: per the load_driver_store_* contract (firmware.rs): returns the driver-store image or None; presence is checked by the caller match
        match unsafe { load_driver_store_named(name) } {
            Ok(b) => b.as_slice().first().copied(),
            Err(_) => None,
        }
    };
    if first(b"nvwin_evo_kick_ok.txt") != Some(b'1') {
        klog::record(b"EvoSafe", 1, 0, 0, 0);
        return false;
    }
    if first(b"nvwin_evo_lock.txt") == Some(b'B') {
        klog::record(b"EvoSafe", 2, 0, 0, 0);
        return false;
    }
    if EVO_KICK_RUN.swap(true, Ordering::AcqRel) {
        klog::record(b"EvoSafe", 3, 0, 0, 0);
        return false;
    }
    // SAFETY: per store_driver_file_named's contract (firmware.rs): name/data validated inside (<= 64 bytes)
    if !unsafe { crate::firmware::store_driver_file_named(b"nvwin_evo_lock.txt", b"B") } {
        klog::record(b"EvoSafe", 4, 0, 0, 0);
        return false;
    }
    klog::record(b"EvoSafe", 0, 0, 0, 0);
    true
}

/// Marks the kick run finished (`'D'` in the lock file). Not reached after a hang/crash, which is the point.
#[inline(never)]
fn evo_kick_end() {
    // SAFETY: per store_driver_file_named's contract (firmware.rs): name/data validated inside (<= 64 bytes)
    let ok = unsafe { crate::firmware::store_driver_file_named(b"nvwin_evo_lock.txt", b"D") };
    klog::record(b"EvoSafe", 0x10, u64::from(ok), 0, 0);
}
const FN_GSP_RM_CONTROL: u32 = 76;
const FN_GSP_RM_ALLOC: u32 = 103;
/// `sizeof(GspStaticConfigInfo)` in the r570 headers (measured with gcc).
const STATIC_INFO_BYTES: usize = 1656;
const TAG: &[u8] = b"AmpBoot";
const POLL_LIMIT: u32 = 4_000_000;
const MIB: u64 = 1 << 20;
/// `kgspGetNonWprHeapSize` for GA10x: align_up(1 MiB GSP portion + 0 PMU reserved, 64 KiB).
const NON_WPR_HEAP: u64 = MIB;

/// Why [`GspRuntimeSession::try_start_ampere`] did not start GSP-RM.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum AmpereBootError {
    /// A firmware file is missing; no hardware was touched.
    NoFirmware,
    /// Anything else, before any hardware could read the staged memory (details in klog tag `AmpBoot`).
    Failed,
    /// The HS falcons / GSP were started: staged memory must stay allocated (it may still be read by the hardware).
    HardwareStarted,
}

fn alloc(len: usize) -> Option<DmaAllocation> {
    let n = align_up(len as u64, GSP_PAGE) as usize;
    // SAFETY: per the DmaAllocation alloc contract (dma.rs); resulting Option is matched immediately below before any use
    unsafe {
        DmaAllocation::alloc_coherent(n, 0xffff_ffff)
            .or_else(|| DmaAllocation::alloc_coherent(n, DEFAULT_DMA_MAX_PHYS))
    }
}

fn alloc_with(bytes: &[u8]) -> Option<DmaAllocation> {
    let mut d = alloc(bytes.len())?;
    // SAFETY: per copy_to_dma's contract; d is the fresh DMA allocation above sized at least the copied image length
    unsafe { copy_to_dma(d.as_mut_ptr(), bytes) };
    Some(d)
}

fn fail(stage: u64, a: u64) -> AmpereBootError {
    klog::record(TAG, stage, 0xf, a, 0);
    AmpereBootError::Failed
}

fn ctl_err_code(e: &fctl::CtlError) -> u64 {
    match *e {
        fctl::CtlError::ScrubTimeout => 1,
        fctl::CtlError::HaltTimeout => 2,
        fctl::CtlError::SwitchTimeout => 3,
    }
}

/// Ampere (nouveau `r535_gsp_msg_run_cpu_sequencer`) sequencer host: implements the core-control opcodes on the GSP
/// falcon and SEC2 (`CORE_RESET/START/WAIT_FOR_HALT/RESUME`), which the Blackwell host leaves as a no-op.
struct AmpSeqHost<'a> {
    bar0: &'a mut MappedBar0,
    saved: [u32; REG_SAVE_AREA_LEN],
    libos_pa: u64,
    app_ver: u32,
}

impl MmioAccess for AmpSeqHost<'_> {
    fn read32(&self, offset: u32) -> u32 {
        self.bar0.read32(offset)
    }
    fn write32(&mut self, offset: u32, value: u32) {
        self.bar0.write32(offset, value);
    }
}

impl AmpSeqHost<'_> {
    fn falcon_start(&mut self, base: u32) {
        if self.bar0.read32(base + 0x100) & 0x40 != 0 {
            self.bar0.write32(base + 0x130, 2);
        } else {
            self.bar0.write32(base + 0x100, 2);
        }
    }

    #[inline(never)]
    fn core_resume(&mut self) -> Result<(), NvStatus> {
        const SEC2_BASE: u32 = 0x84_0000;
        fctl::reset_into_riscv(self, FGSP, 2_000_000).map_err(|_| NvStatus::TIMEOUT)?;
        self.bar0.write32(FGSP.base + 0x40, self.libos_pa as u32);
        self.bar0
            .write32(FGSP.base + 0x44, (self.libos_pa >> 32) as u32);
        self.falcon_start(SEC2_BASE);
        let mut ok = false;
        let mut i = 0u32;
        while i < 2000 {
            if self.bar0.read32(0x11_80f8) & 0x0400_0000 != 0 {
                ok = true;
                break;
            }
            sleep_us(1000);
            i += 1;
        }
        let mbox0 = self.bar0.read32(SEC2_BASE + 0x40);
        klog::record(
            b"AmpResume",
            u64::from(ok),
            u64::from(mbox0),
            u64::from(i),
            0,
        );
        if !ok {
            return Err(NvStatus::TIMEOUT);
        }
        if mbox0 != 0 {
            return Err(NvStatus(mbox0));
        }
        self.bar0.write32(FGSP.base + 0x80, self.app_ver);
        let active = fctl::riscv_active(self, FGSP);
        klog::record(
            b"AmpResume2",
            u64::from(active),
            u64::from(self.app_ver),
            0,
            0,
        );
        if active {
            Ok(())
        } else {
            Err(NvStatus::INVALID_DATA)
        }
    }
}

impl SequencerHost for AmpSeqHost<'_> {
    fn tolerate_poll_timeout(&self) -> bool {
        true
    }
    fn delay_us(&mut self, us: u32) {
        sleep_us(u64::from(us.min(10_000)));
    }
    fn store_reg(&mut self, index: u32, value: u32) -> Result<(), NvStatus> {
        if (index as usize) >= self.saved.len() {
            return Err(NvStatus::INVALID_ARGUMENT);
        }
        self.saved[index as usize] = value;
        Ok(())
    }
    fn core_op(&mut self, op: u32) -> Result<(), NvStatus> {
        klog::record(b"AmpSeqOp", u64::from(op), 0, 0, 0);
        match op {
            seqop::CORE_RESET => {
                // Linux oracle trace: the RISC-V core is selected and running, which priv-locks the falcon
                // registers; select the falcon core (BCR_CTRL = 0) and clear MAILBOX0 before the engine reset.
                self.bar0.write32(FGSP.base + 0x40, 0);
                self.bar0.write32(FGSP.base + 0x668 + 0x1000, 0);
                let mut i = 0u32;
                while i < 1000 && self.bar0.read32(FGSP.base + 0x1668) & 1 == 0 {
                    sleep_us(100);
                    i += 1;
                }
                klog::record(
                    b"AmpRstBcr",
                    u64::from(i),
                    u64::from(self.bar0.read32(FGSP.base + 0x1668)),
                    0,
                    0,
                );
                if let Err(e) = fctl::reset(self, FGSP, 2_000_000) {
                    klog::record(b"AmpRstErr", ctl_err_code(&e), 0, 0, 0);
                    return Err(NvStatus::TIMEOUT);
                }
                let v = self.bar0.read32(FGSP.base + 0x624);
                self.bar0.write32(FGSP.base + 0x624, v | 0x80);
                self.bar0.write32(FGSP.base + 0x10c, 0);
                Ok(())
            }
            seqop::CORE_START => {
                self.falcon_start(FGSP.base);
                Ok(())
            }
            seqop::CORE_WAIT_FOR_HALT => {
                let mut i = 0u32;
                while i < 2000 {
                    if self.bar0.read32(FGSP.base + 0x100) & 0x10 != 0 {
                        break;
                    }
                    sleep_us(1000);
                    i += 1;
                }
                Ok(())
            }
            seqop::CORE_RESUME => self.core_resume(),
            _ => Err(NvStatus::INVALID_ARGUMENT),
        }
    }
}

impl GspRuntimeSession {
    /// Runs the Ampere stage-one boot. On success the GSP RISC-V core is active (or suspended waiting for the host);
    /// all staged memory stays owned by the session. On failure everything staged is released.
    ///
    /// # Safety
    /// PASSIVE_LEVEL; `bar0` must be the live mapping of an Ampere adapter.
    #[inline(never)]
    /// # Safety
    /// self is the live session from alloc_uninit; bar0 is the live mapped BAR0; identity/BAR descriptors are the validated StartDevice probe results; PASSIVE_LEVEL.
    pub unsafe fn try_start_ampere(
        &mut self,
        bar0: &mut MappedBar0,
        bar0_info: PciResourceBar,
        bar1_info: PciResourceBar,
        bar2_info: PciResourceBar,
        pci_bus: u32,
        present_gate: &PresentGate,
    ) -> Result<(), AmpereBootError> {
        self.release_dma();
        self.bar1_size = bar1_info.size;
        self.arch_family = ArchFamily::Ampere;
        if crate::sync::SpinLock::at_or_above_dpc() {
            return Err(AmpereBootError::Failed);
        }
        if wpr2_up(bar0) {
            // A previous session ended without a clean unload (guest restart / crash): WPR2 is still locked and the
            // old GSP-RM may still be running. Same recovery as a clean unload minus the RPC (`tu102_gsp_fini`):
            // FWSEC-SB resets the GSP falcon, Booter Unload on SEC2 drops WPR2, then boot normally.
            klog::record(TAG, 1, 1, 0, 0);
            // nouveau `tu102_gsp_fini`: `nvkm_falcon_reset(&gsp->falcon)` before FWSEC-SB (the old GSP RISC-V may
            // still be active; a clean unload leaves it halted, the stale session does not).
            let rst = fctl::reset(bar0, FGSP, POLL_LIMIT);
            klog::record(
                b"AmpRecRst",
                u64::from(rst.is_ok()),
                u64::from(bar0.read32(NV_PGSP_RISCV_CPUCTL)),
                0,
                0,
            );
            let ok = self.ampere_wpr_teardown(bar0);
            klog::record(b"AmpRecov", u64::from(ok), u64::from(wpr2_up(bar0)), 0, 0);
            self.release_dma();
            if !ok || wpr2_up(bar0) {
                return Err(AmpereBootError::Failed);
            }
        }
        if let Err(e) = gfw_boot_complete(bar0, POLL_LIMIT) {
            klog::record(TAG, 1, 2, crate::ga10x_frts::e_code(&e), 0);
            return Err(AmpereBootError::Failed);
        }

        // 2: firmware files.
        // SAFETY: per the load_driver_store_* contract (firmware.rs): returns the driver-store image or None; presence is checked by the caller match
        let Ok(fw_buf) = (unsafe { load_driver_store_gsp(ArchFamily::Ampere) }) else {
            klog::record(TAG, 2, 1, 0, 0);
            return Err(AmpereBootError::NoFirmware);
        };
        // SAFETY: per the load_driver_store_* contract (firmware.rs): returns the driver-store image or None; presence is checked by the caller match
        let Ok(booter_buf) = (unsafe { load_driver_store_named(b"booter_load_ga10x.bin") }) else {
            klog::record(TAG, 2, 2, 0, 0);
            return Err(AmpereBootError::NoFirmware);
        };
        // SAFETY: per the load_driver_store_* contract (firmware.rs): returns the driver-store image or None; presence is checked by the caller match
        let Ok(bl_buf) = (unsafe { load_driver_store_named(b"bootloader_ga10x.bin") }) else {
            klog::record(TAG, 2, 3, 0, 0);
            return Err(AmpereBootError::NoFirmware);
        };
        let res = self.ampere_boot_with(
            bar0,
            fw_buf.as_slice(),
            booter_buf.as_slice(),
            bl_buf.as_slice(),
            (bar0_info, bar1_info, bar2_info, pci_bus),
        );
        match res {
            // Failed before the GSP RISC-V core was started: nothing is reading the staged memory, free it.
            Err(AmpereBootError::HardwareStarted) => Err(AmpereBootError::HardwareStarted),
            Err(e) => {
                self.release_dma();
                Err(e)
            }
            Ok(()) => {
                // GSP-RM is running and reads the staged memory: never free it on a later failure.
                match self.ampere_pump_ready(bar0, present_gate) {
                    Ok(()) => Ok(()),
                    Err(st) => {
                        klog::record(TAG, 12, 0xf, u64::from(st.0), 0);
                        Err(AmpereBootError::HardwareStarted)
                    }
                }
            }
        }
    }

    #[inline(never)]
    fn ampere_boot_with(
        &mut self,
        bar0: &mut MappedBar0,
        fw: &[u8],
        booter_blob: &[u8],
        bl_blob: &[u8],
        bars: (PciResourceBar, PciResourceBar, PciResourceBar, u32),
    ) -> Result<(), AmpereBootError> {
        // 3: parse (small copies only; the images stay in the firmware buffers).
        let img = GspElfImage::parse(fw, ArchFamily::Ampere, false).map_err(|_| fail(3, 1))?;
        let booter = ga10x_booter::parse(booter_blob).map_err(|_| fail(3, 2))?;
        let bl = ga10x_bootloader::parse(bl_blob).map_err(|_| fail(3, 3))?;
        klog::record(
            TAG,
            3,
            0,
            img.fw_image.len() as u64,
            img.signature.len() as u64,
        );
        let r570 = img.fw_version.starts_with(b"570.");
        self.ampere_r570 = r570;
        self.ampere_app_ver = bl.desc.app_version;
        klog::record(
            b"AmpFwVer",
            u64::from(r570),
            img.fw_version.len() as u64,
            0,
            0,
        );
        let mut meta = Self::ampere_layout(bar0, img.fw_image.len() as u64, bl.payload_size, r570)?;
        let radix3_pa = self.ampere_stage_gsp_image(img.fw_image)?;
        self.signature_dma = alloc_with(img.signature);
        self.bootloader_dma = alloc_with(bl.payload(bl_blob));
        let (Some(sig_pa), Some(bl_pa)) = (
            self.signature_dma.as_ref().map(|d| d.phys_addr()),
            self.bootloader_dma.as_ref().map(|d| d.phys_addr()),
        ) else {
            return Err(fail(5, 5));
        };
        meta.sysmem_addr_of_radix3_elf = radix3_pa;
        meta.sysmem_addr_of_bootloader = bl_pa;
        meta.bootloader_code_offset = u64::from(bl.desc.monitor_code_offset);
        meta.bootloader_data_offset = u64::from(bl.desc.monitor_data_offset);
        meta.bootloader_manifest_offset = u64::from(bl.desc.manifest_offset);
        meta.sysmem_addr_of_signature = sig_pa;
        meta.size_of_signature = img.signature.len() as u64;
        // R620: bBootGspRmWithBoostClocks. R570 (nouveau `tu102_gsp_wpr_meta_init`) leaves `flags` at 0.
        meta.flags = if r570 { 0 } else { wm::FLAG_CLOCK_BOOST };
        meta.paging_config = 0;
        klog::record(TAG, 5, 0, radix3_pa, bl_pa);

        let booter_pa = self.ampere_stage_booter(bar0, &booter, booter_blob)?;

        // 7: FWSEC-FRTS image from the VBIOS (reads the ROM through the PROM window).
        // SAFETY: per stage_fwsec's contract (ga10x_frts); the ROM window and FRTS offset were validated by the caller above
        let (fwsec_dma, fwsec) = match unsafe {
            stage_fwsec(
                bar0,
                meta.frts_offset,
                nv_win_core::gpu::ga10x_fwsec::CMD_FRTS,
            )
        } {
            Ok(v) => v,
            Err(_) => return Err(fail(7, 1)),
        };
        self.hs_fwsec_dma = Some(fwsec_dma);

        // 8: LibOS logs, shared queues, RMARGS, LibOS args, crash report page.
        let (libos_pa, crash_pa) = if r570 {
            self.ampere_stage_libos_r570()?
        } else {
            let (ucodes_radix3_addr, ucodes_size) = self.stage_ucodes_radix3();
            self.ampere_stage_libos(ucodes_radix3_addr, ucodes_size)?
        };
        meta.sysmem_addr_of_crash_report_queue = crash_pa;
        meta.size_of_crash_report_queue = GSP_PAGE as u32;

        // 9: WPR metadata page.
        let wpr_meta_pa = self.ampere_stage_meta(&meta)?;
        klog::record(TAG, 9, 0, wpr_meta_pa, libos_pa);

        // 9a: sysmem flush page (`kmemsysProgramSysmemFlushBuffer_GA100`: NV_PFB_NISO_FLUSH_SYSMEM_ADDR{,_HI}).
        self.ampere_program_flush_page(bar0)?;

        // 9b: pre-queue `GMCAPI_CMD_GSP_INIT` into the command queue (published after the GSP starts).
        if r570 {
            self.ampere_queue_init_r570(bar0, bars.0, bars.1, bars.2, bars.3)?;
        } else {
            self.ampere_queue_gsp_init(bar0, bars.0, bars.1, bars.2, bars.3)?;
        }

        // 10: stage-one bootstrap.
        let r = self.ampere_bootstrap(
            bar0,
            &BootPlan {
                fwsec: Some(StagedUcode {
                    ucode: fwsec.ucode,
                    phys: fwsec.phys,
                }),
                frts_offset: meta.frts_offset,
                frts_size: MIB,
                booter_load: StagedUcode {
                    ucode: booter.hs_ucode(),
                    phys: booter_pa,
                },
                wpr_meta_phys: wpr_meta_pa,
                libos_args_phys: libos_pa,
                riscv_app_version: bl.desc.app_version,
                poll_limit: POLL_LIMIT,
            },
        );
        r
    }

    /// Layout from the hardware inputs (GA10x: no MMU-lock bound; heap per `kgspGetFwHeapSize`).
    #[inline(never)]
    fn ampere_layout(
        bar0: &MappedBar0,
        elf_size: u64,
        boot_bin_size: u32,
        r570: bool,
    ) -> Result<WprMetaV1, AmpereBootError> {
        let hw = read_hw_fb_inputs(bar0, false).map_err(|_| fail(4, 1))?;
        let mut li = LayoutInputs {
            fb_size: hw.fb_size,
            vga_workspace_base: hw.vga_workspace_base,
            pramin_size: wm::PRAMIN_SIZE,
            mmu_lock_lo: None,
            elf_size,
            boot_bin_size: u64::from(boot_bin_size),
            frts_size: MIB,
            wpr_end_margin: 0,
            non_wpr_heap_size: NON_WPR_HEAP,
            wpr_heap_size: 0,
        };
        let gsp_fw_offset = compute_layout(&li).map_err(|_| fail(4, 2))?.gsp_fw_offset;
        li.wpr_heap_size = clamp_heap_to_prescrubbed(
            if r570 {
                fw_heap_size_r570(hw.fb_size)
            } else {
                fw_heap_size(hw.fb_size)
            },
            wm::align_up(wm::WPR_META_SIZE as u64, MIB) + wm::align_up(NON_WPR_HEAP, MIB),
            wm::align_up(hw.fb_size - gsp_fw_offset, MIB),
        );
        let meta = compute_layout(&li).map_err(|_| fail(4, 3))?;
        klog::record_u64x2(b"AmpLay1", meta.frts_offset, meta.gsp_fw_offset);
        klog::record_u64x2(b"AmpLay2", meta.gsp_fw_wpr_start, meta.non_wpr_heap_offset);
        klog::record_u64x2(b"AmpLay3", meta.gsp_fw_heap_offset, meta.gsp_fw_heap_size);
        Ok(meta)
    }

    /// Stages the GSP-RM image in 1 MiB runs and builds its radix3 tables; returns the radix3 physical address.
    #[inline(never)]
    fn ampere_stage_gsp_image(&mut self, image: &[u8]) -> Result<u64, AmpereBootError> {
        let runs = image.len().div_ceil(IMAGE_RUN_BYTES);
        if runs == 0 || runs > MAX_IMAGE_RUNS {
            return Err(fail(5, 1));
        }
        for run in 0..runs {
            let off = run * IMAGE_RUN_BYTES;
            let raw = (image.len() - off).min(IMAGE_RUN_BYTES);
            let Some(d) = alloc_with(&image[off..off + raw]) else {
                return Err(fail(5, 2));
            };
            self.page_runs[run] = PageRun::new(d.phys_addr(), align_up(raw as u64, GSP_PAGE));
            self.image_runs[run] = Some(d);
            self.image_run_count = run + 1;
        }
        let radix3 = GspRadix3Layout::compute(image.len() as u64).ok_or_else(|| fail(5, 3))?;
        self.radix3_dma = alloc(radix3.pt_bytes as usize);
        self.radix3_dma
            .as_mut()
            .and_then(|d| {
                let pa = d.phys_addr();
                radix3
                    .build_page_tables(
                        // SAFETY: exclusive CPU access at this staging point (DMA use starts only after submission); see as_bytes_mut's # Safety contract
                        unsafe { d.as_bytes_mut() },
                        pa,
                        &self.page_runs[..self.image_run_count],
                    )
                    .map(|()| pa)
            })
            .ok_or_else(|| fail(5, 4))
    }

    /// Stages the Booter Load payload with the signature that matches this device's fuse version.
    #[inline(never)]
    fn ampere_stage_booter(
        &mut self,
        bar0: &MappedBar0,
        booter: &ga10x_booter::BooterImage,
        blob: &[u8],
    ) -> Result<u64, AmpereBootError> {
        let fuse =
            ga10x_booter::fuse_reg(booter.engine_id, booter.ucode_id).map_err(|_| fail(6, 1))?;
        let raw_fuse = bar0.read32(fuse);
        let Ok(idx) = ga10x_booter::select_signature(raw_fuse, booter.fuse_ver, booter.sig_count)
        else {
            klog::record(TAG, 6, 0xe, u64::from(raw_fuse), u64::from(booter.fuse_ver));
            return Err(AmpereBootError::Failed);
        };
        let pstart = booter.payload_file_offset as usize;
        let Some(payload) = blob.get(pstart..pstart + booter.payload_size as usize) else {
            return Err(fail(6, 2));
        };
        self.hs_booter_dma = alloc_with(payload);
        let pa = self
            .hs_booter_dma
            .as_mut()
            .and_then(|d| {
                booter
                    // SAFETY: exclusive CPU access at this staging point (DMA use starts only after submission); see as_bytes_mut's # Safety contract
                    .patch_signature(blob, unsafe { d.as_bytes_mut() }, idx)
                    .ok()
                    .map(|()| d.phys_addr())
            })
            .ok_or_else(|| fail(6, 3))?;
        klog::record(TAG, 6, 0, u64::from(raw_fuse) << 8 | u64::from(idx), pa);
        Ok(pa)
    }

    #[inline(never)]
    fn ampere_stage_meta(&mut self, meta: &WprMetaV1) -> Result<u64, AmpereBootError> {
        self.wpr_meta_dma = alloc(GSP_PAGE as usize);
        let d = self.wpr_meta_dma.as_mut().ok_or_else(|| fail(9, 1))?;
        let bytes = meta.to_bytes();
        // SAFETY: per copy_to_dma's contract; d is the fresh DMA allocation above sized at least the copied image length
        unsafe { copy_to_dma(d.as_mut_ptr(), &bytes) };
        Ok(d.phys_addr())
    }

    #[inline(never)]
    fn ampere_bootstrap(
        &self,
        bar0: &mut MappedBar0,
        plan: &BootPlan,
    ) -> Result<(), AmpereBootError> {
        match bootstrap(bar0, plan) {
            Ok(()) => {
                klog::record(TAG, 10, 0, u64::from(plan.riscv_app_version), 0);
                Ok(())
            }
            Err(e) => {
                klog::record(TAG, 10, 1, boot_err_code(&e), 0);
                self.ampere_log_regs(bar0);
                Err(AmpereBootError::HardwareStarted)
            }
        }
    }

    /// Allocates a zeroed 4 KiB flush page and programs `NV_PFB_NISO_FLUSH_SYSMEM_ADDR` (`0x100c10`, bits 39:8) and
    /// `_HI` (`0x100c40`, bits 63:40) the way RM does before any GSP/FB flush (`kern_mem_sys_ga100.c`).
    #[inline(never)]
    fn ampere_program_flush_page(&mut self, bar0: &mut MappedBar0) -> Result<(), AmpereBootError> {
        const LO: u32 = 0x0010_0c10;
        const HI: u32 = 0x0010_0c40;
        let (old_lo, old_hi) = (bar0.read32(LO), bar0.read32(HI));
        self.sysmem_flush_dma = alloc(GSP_PAGE as usize);
        let pa = self
            .sysmem_flush_dma
            .as_ref()
            .map(|d| d.phys_addr())
            .ok_or_else(|| fail(9, 2))?;
        let v = pa >> 8;
        bar0.write32(HI, ((v >> 32) as u32) & 0x00ff_ffff);
        bar0.write32(LO, v as u32);
        klog::record(
            b"AmpFlush",
            u64::from(old_lo),
            u64::from(old_hi),
            pa,
            u64::from(bar0.read32(LO)),
        );
        Ok(())
    }

    /// Builds the R620 `GspSystemInfo` for this Ampere adapter (PCI ids from the BAR0 config mirror `0x88000`, the
    /// pre-Hopper mirror base) and queues `GMCAPI_CMD_GSP_INIT` (`kgspSendInitRpcs`, `kernel_gsp.c:6396`).
    #[inline(never)]
    fn ampere_queue_gsp_init(
        &mut self,
        bar0: &MappedBar0,
        bar0_info: PciResourceBar,
        bar1_info: PciResourceBar,
        bar2_info: PciResourceBar,
        pci_bus: u32,
    ) -> Result<(), AmpereBootError> {
        const PCFG: u32 = 0x0008_8000;
        let id = bar0.read32(PCFG);
        let sub = bar0.read32(PCFG + 0x2c);
        let rev = bar0.read32(PCFG + 0x08) & 0xff;
        klog::record(b"AmpPcfg", u64::from(id), u64::from(sub), u64::from(rev), 0);
        if id & 0xffff != 0x10de {
            return Err(fail(11, 1));
        }
        self.rpc_seq = 0;
        let sys_info = GspSystemInfo {
            gpu_phys_addr: bar0_info.physical_address,
            gpu_phys_fb_addr: bar1_info.physical_address,
            gpu_phys_inst_addr: bar2_info.physical_address,
            gpu_phys_io_addr: 0,
            nv_domain_bus_device_func: u64::from((pci_bus & 0xff) << 8),
            max_user_va: 0x0000_7fff_ffff_0000,
            pci_config_mirror_base: PCFG,
            pci_config_mirror_size: 0x1000,
            pci_vendor_device_id: id,
            pci_sub_id: sub,
            pci_rev_id: rev,
            cl_pdb_properties: 1,
            behind_bridge: true,
            flr_supported: true,
            bar0_64b: bar0_info.physical_address > 0xffff_ffff,
            is_passthru: true,
            link_cap: 0,
            host_page_size: 0x1000,
        };
        let tlv_len = sys_info
            .encode_r620_gsp_init_tlv(&mut self.wire_buf)
            .map_err(|_| fail(11, 2))?;
        self.push_wire_gmcapi(None, gmcapi_cmd::GSP_INIT, tlv_len, 0xc000)
            .map_err(|_| fail(11, 3))?;
        self.phase = BootPhase::RegistrySent;
        klog::record(TAG, 11, 0, tlv_len as u64, 0);
        Ok(())
    }

    /// Publishes the queued `GSP_INIT` and pumps messages until its response (static config) arrives, handling
    /// `GSP_RUN_CPU_SEQUENCER`; `Ready` is set only after a valid response (copy of the shared tail of
    /// `execute_fsp_and_gsp_handshake`, left untouched for the Blackwell path).
    #[inline(never)]
    fn ampere_pump_ready(
        &mut self,
        bar0: &mut MappedBar0,
        present_gate: &PresentGate,
    ) -> Result<(), NvStatus> {
        if self.ampere_r570 {
            return self.ampere_pump_ready_r570(bar0, present_gate);
        }
        bar0.write32(NV_PGSP_MSGQ_TAIL_0, self.msgq_read_ptr);
        bar0.write32(NV_PGSP_QUEUE_HEAD_0, self.cmdq_write_ptr);
        let t0 = now_us();
        let deadline = t0.saturating_add(45_000_000);
        let mut nocat: u64 = 0;
        let mut done = false;
        let mut log_seen = false;
        while now_us() < deadline && !done {
            if !log_seen {
                // SAFETY: d is the live log DMA allocation when Some (map_or otherwise yields 0); its first dword is read volatile
                let put = self.log_init_dma.as_ref().map_or(0u64, |d| unsafe {
                    ptr::read_volatile(d.as_ptr().cast::<u64>())
                });
                if put != 0 {
                    log_seen = true;
                    klog::record(b"AmpLogUp", put, now_us().saturating_sub(t0) / 1000, 0, 0);
                }
            }
            let left = deadline.saturating_sub(now_us());
            match self.recv_msg_620(bar0, left.min(250_000))? {
                None => {}
                Some(Msg620::Rpc(rpc, plen)) => {
                    if rpc.function == event::GSP_POST_NOCAT_RECORD {
                        nocat = nocat.saturating_add(1);
                    } else if rpc.function == event::GSP_RUN_CPU_SEQUENCER {
                        let pstart = MSG_ELEM_HDR_620_NO_ENC + RPC_HEADER_BYTES;
                        let mut host = LiveSequencerHost {
                            bar0,
                            saved: [0; REG_SAVE_AREA_LEN],
                        };
                        let r = gsp_sequencer::execute_rpc_sequencer(
                            &mut host,
                            &self.scratch[pstart..pstart + plen],
                        );
                        klog::record(
                            b"AmpSeqDn",
                            r.as_ref().copied().unwrap_or(0) as u64,
                            r.err().map_or(0, |e| u64::from(e.0)),
                            0,
                            0,
                        );
                    } else if rpc.function == event::GSP_INIT_DONE {
                        klog::record(b"AmpInitDn", u64::from(rpc.rpc_result), 0, 0, 0);
                        if rpc.rpc_result != 0 {
                            return Err(NvStatus(rpc.rpc_result));
                        }
                    }
                }
                Some(Msg620::GmcApi(hdr, plen)) => {
                    klog::record(
                        b"AmpGmcRx",
                        u64::from(hdr.command),
                        u64::from(hdr.param),
                        plen as u64,
                        nocat,
                    );
                    if hdr.is_response() && hdr.command_id() == gmcapi_cmd::GSP_INIT {
                        if hdr.param != 0 {
                            return Err(NvStatus(hdr.param));
                        }
                        let pstart = MSG_ELEM_HDR_620_NO_ENC + GMCAPI_HEADER_BYTES;
                        let info = (pstart + plen <= self.scratch.len())
                            .then(|| {
                                GspStaticConfigInfo::decode_r620_gsp_init_tlv(
                                    &self.scratch[pstart..pstart + plen],
                                )
                                .ok()
                            })
                            .flatten()
                            .ok_or(NvStatus::INVALID_DATA)?;
                        self.static_info = info;
                        klog::record_u64x2(
                            b"AmpStat0",
                            self.static_info.fb_length,
                            self.static_info.bar1_pde_base,
                        );
                        klog::record_u64x2(
                            b"AmpStat1",
                            self.static_info.bar2_pde_base,
                            (u64::from(self.static_info.internal_client) << 32)
                                | u64::from(self.static_info.internal_device),
                        );
                        self.release_ucodes_dma();
                        self.internal_subdevice = self.static_info.internal_subdevice;
                        self.phase = BootPhase::Ready;
                        self.ready = true;
                        done = true;
                    }
                }
            }
        }
        if !done {
            self.ampere_log_regs(bar0);
            Self::ampere_log_riscv_trace(bar0);
            self.ampere_peek_fb(bar0);
            self.log_hw_state(b"AmpInitTo", bar0);
            return Err(NvStatus::TIMEOUT);
        }
        klog::record(
            b"AmpReady",
            self.static_info.fb_length,
            u64::from(self.static_info.internal_client),
            u64::from(self.static_info.internal_device),
            u64::from(self.internal_subdevice),
        );
        Ok(())
    }

    /// SEC2 / GSP state after a failed or finished bootstrap (diagnostic, 64-bit safe).
    #[inline(never)]
    fn ampere_log_regs(&self, bar0: &MappedBar0) {
        let rd = |o: u32| u64::from(bar0.read32(o));
        // SEC2: MAILBOX0:MAILBOX1, CPUCTL:HWCFG2; GSP: MAILBOX0:MAILBOX1, RISCV_CPUCTL:FALCON_OS.
        klog::record_u64x2(
            b"AmpSec2A",
            rd(0x84_0040) << 32 | rd(0x84_0044),
            rd(0x84_0100) << 32 | rd(0x84_00f4),
        );
        klog::record_u64x2(
            b"AmpGspA",
            rd(0x11_0040) << 32 | rd(0x11_0044),
            rd(0x11_1388) << 32 | rd(0x11_0080),
        );
        klog::record_u64x2(b"AmpWpr2", rd(0x1f_a824), rd(0x1f_a828));
    }

    /// Reads 8 bytes of VRAM through the BAR0 window (`NV_PBUS_BAR0_WINDOW` 0x1700, PRAMIN 0x700000), restoring the window.
    fn fb_peek(bar0: &mut MappedBar0, addr: u64) -> u64 {
        let old = bar0.read32(0x1700);
        bar0.write32(0x1700, (addr >> 16) as u32 & 0x00ff_ffff);
        let o = 0x70_0000 + (addr & 0xfff8) as u32;
        let v = (u64::from(bar0.read32(o + 4)) << 32) | u64::from(bar0.read32(o));
        bar0.write32(0x1700, old);
        v
    }

    /// Reads back what the Booter left in VRAM (WPR2 meta copy incl. `verified` flag, GSP ELF header, boot binary,
    /// non-WPR heap) through PRAMIN, to see how far the secure boot chain got. Diagnostic only.
    #[inline(never)]
    fn ampere_peek_fb(&self, bar0: &mut MappedBar0) {
        let Some(wm) = self.wpr_meta_dma.as_ref() else {
            return;
        };
        let p = wm.as_ptr();
        // SAFETY: p is the signature/bootloader-info DMA allocation base (page-sized, allocated at bring-up); field offsets are within the documented boot-info layout
        let rd = |o: usize| unsafe { ptr::read_volatile(p.add(o).cast::<u64>()) };
        let (wpr, fw, boot, nonwpr, heap) = (rd(0x70), rd(0x88), rd(0x90), rd(0x60), rd(0x78));
        klog::record_u64x2(
            b"AmpPk0",
            Self::fb_peek(bar0, wpr),
            Self::fb_peek(bar0, wpr + 8),
        );
        klog::record_u64x2(
            b"AmpPk1",
            Self::fb_peek(bar0, wpr + 0xf8),
            Self::fb_peek(bar0, wpr + 0x70),
        );
        klog::record_u64x2(
            b"AmpPk2",
            Self::fb_peek(bar0, fw),
            Self::fb_peek(bar0, fw + 8),
        );
        klog::record_u64x2(
            b"AmpPk3",
            Self::fb_peek(bar0, boot),
            Self::fb_peek(bar0, boot + 8),
        );
        klog::record_u64x2(
            b"AmpPk4",
            Self::fb_peek(bar0, nonwpr),
            Self::fb_peek(bar0, nonwpr + 8),
        );
        klog::record_u64x2(
            b"AmpPk5",
            Self::fb_peek(bar0, heap),
            Self::fb_peek(bar0, heap + 8),
        );
    }

    /// One GSP RISC-V in-circuit-debugger read command; returns `0xdead_0000_0000_000x` on busy timeout (1) / error (2).
    #[inline(never)]
    fn ampere_icd(bar0: &mut MappedBar0, cmd: u32) -> u64 {
        const B: u32 = 0x11_1000;
        const ICD_CMD: u32 = B + 0x3d0;
        let wait_idle = |bar0: &MappedBar0| -> bool {
            let dl = now_us().saturating_add(125_000);
            while bar0.read32(ICD_CMD) & 0x8000 != 0 {
                if now_us() >= dl {
                    return false;
                }
            }
            true
        };
        if !wait_idle(bar0) {
            return 0xdead_0000_0000_0001;
        }
        bar0.write32(ICD_CMD, cmd);
        if !wait_idle(bar0) {
            return 0xdead_0000_0000_0001;
        }
        if bar0.read32(ICD_CMD) & 0x4000 != 0 {
            return 0xdead_0000_0000_0002;
        }
        (u64::from(bar0.read32(B + 0x3e8)) << 32) | u64::from(bar0.read32(B + 0x3e4))
    }

    /// GSP RISC-V trace buffer (`NV_PRISCV_RISCV_TRACE*`, GSP RISC-V base `0x111000`): shows where the core is
    /// executing. Read-only except for selecting the read index.
    #[inline(never)]
    fn ampere_log_riscv_trace(bar0: &mut MappedBar0) {
        const B: u32 = 0x11_1000;
        let wt = bar0.read32(B + 0x408) >> 24;
        let max = (bar0.read32(B + 0x404) >> 16) & 0xff;
        klog::record(
            b"AmpTrc",
            u64::from(bar0.read32(B + 0x400)),
            u64::from(wt),
            u64::from(max),
            u64::from(bar0.read32(B + 0x388)),
        );
        // Bootrom return code, RISCV_RPC, PRIV_ERR_{STAT,INFO,ADDR}, HUB_ERR_STAT, IRQMASK/IRQDEST, falcon IRQSTAT/DEBUGINFO.
        klog::record(
            b"AmpDbg0",
            u64::from(bar0.read32(B + 0x65c)),
            u64::from(bar0.read32(B + 0x3ec)),
            u64::from(bar0.read32(B + 0x510)),
            u64::from(bar0.read32(B + 0x500)),
        );
        klog::record(
            b"AmpDbg1",
            u64::from(bar0.read32(B + 0x504)),
            u64::from(bar0.read32(B + 0x508)),
            u64::from(bar0.read32(B + 0x528)),
            u64::from(bar0.read32(B + 0x52c)),
        );
        klog::record(
            b"AmpDbg2",
            u64::from(bar0.read32(0x11_0008)),
            u64::from(bar0.read32(0x11_0094)),
            u64::from(bar0.read32(0x11_0080)),
            u64::from(bar0.read32(0x11_1668)),
        );
        // ICD reads (`kflcnRiscvIcd*_TU102/GA102`): PC, RSTAT, then mepc/mcause/mtval and sepc/scause.
        let pc = Self::ampere_icd(bar0, 0x12);
        let rstat = Self::ampere_icd(bar0, 0x0e);
        klog::record_u64x2(b"AmpIcd0", pc, rstat);
        let mepc = Self::ampere_icd(bar0, 0x10 | (0x341 << 16));
        let mcause = Self::ampere_icd(bar0, 0x10 | (0x342 << 16));
        klog::record_u64x2(b"AmpIcd1", mepc, mcause);
        let mtval = Self::ampere_icd(bar0, 0x10 | (0x343 << 16));
        let sepc = Self::ampere_icd(bar0, 0x10 | (0x141 << 16));
        klog::record_u64x2(b"AmpIcd2", mtval, sepc);
    }

    /// Allocates and fills the LibOS logs, shared queues, RMARGS, LibOS init args and crash page. Copy of the
    /// allocation/fill half of `stage_libos_and_wpr_meta` (left untouched for the Blackwell path); returns
    /// `(libos_args_pa, crash_report_pa)`.
    #[inline(never)]
    fn ampere_stage_libos(
        &mut self,
        ucodes_radix3_addr: u64,
        ucodes_size: u64,
    ) -> Result<(u64, u64), AmpereBootError> {
        let max = DEFAULT_DMA_MAX_PHYS;
        let log = LIBOS_LOG_BYTES as usize;
        // SAFETY: per alloc_coherent's # Safety contract (dma.rs); size is a page multiple bounded by the DMA mask check inside
        self.log_init_dma = unsafe { DmaAllocation::alloc_coherent(log, max) };
        // SAFETY: per alloc_coherent's # Safety contract (dma.rs); size is a page multiple bounded by the DMA mask check inside
        self.log_intr_dma = unsafe { DmaAllocation::alloc_coherent(log, max) };
        // SAFETY: per alloc_coherent's # Safety contract (dma.rs); size is a page multiple bounded by the DMA mask check inside
        self.log_rm_dma = unsafe { DmaAllocation::alloc_coherent(log, max) };
        // SAFETY: per alloc_coherent's # Safety contract (dma.rs); size is a page multiple bounded by the DMA mask check inside
        self.log_mnoc_dma = unsafe { DmaAllocation::alloc_coherent(log, max) };
        // SAFETY: per alloc_coherent's # Safety contract (dma.rs); size is a page multiple bounded by the DMA mask check inside
        self.log_dbg_dma = unsafe { DmaAllocation::alloc_coherent(log, max) };
        // SAFETY: per alloc_coherent's # Safety contract (dma.rs); size is a page multiple bounded by the DMA mask check inside
        self.log_root_dma = unsafe { DmaAllocation::alloc_coherent(GSP_PAGE as usize, max) };
        // SAFETY: per alloc_coherent's # Safety contract (dma.rs); size is a page multiple bounded by the DMA mask check inside
        self.log_rmon_dma = unsafe { DmaAllocation::alloc_coherent(GSP_PAGE as usize, max) };
        // SAFETY: per alloc_coherent's # Safety contract (dma.rs); size is a page multiple bounded by the DMA mask check inside
        self.log_krnl_dma = unsafe { DmaAllocation::alloc_coherent(log, max) };
        self.queues = Queues::new(GSP_QUEUE_BYTES);
        self.shm_dma =
            // SAFETY: per alloc_coherent's # Safety contract (dma.rs); size is a page multiple bounded by the DMA mask check inside
            unsafe { DmaAllocation::alloc_coherent(self.queues.total_bytes() as usize, max) };
        // SAFETY: per alloc_coherent's # Safety contract (dma.rs); size is a page multiple bounded by the DMA mask check inside
        self.rmargs_dma = unsafe { DmaAllocation::alloc_coherent(GSP_PAGE as usize, max) };
        self.rmargs_shared_page_dma =
            // SAFETY: per alloc_coherent's # Safety contract (dma.rs); size is a page multiple bounded by the DMA mask check inside
            unsafe { DmaAllocation::alloc_coherent(GSP_PAGE as usize, max) };
        // SAFETY: per alloc_uncached's # Safety contract (dma.rs); size validation happens inside
        self.libos_args_dma = unsafe { DmaAllocation::alloc_uncached(GSP_PAGE as usize, max) };
        // SAFETY: per alloc_coherent's # Safety contract (dma.rs); size is a page multiple bounded by the DMA mask check inside
        self.oom_report_dma = unsafe { DmaAllocation::alloc_coherent(0x4000, max) };
        // SAFETY: per alloc_coherent's # Safety contract (dma.rs); size is a page multiple bounded by the DMA mask check inside
        self.crash_report_dma = unsafe { DmaAllocation::alloc_coherent(GSP_PAGE as usize, max) };

        let (
            Some(log_init),
            Some(log_intr),
            Some(log_rm),
            Some(log_mnoc),
            Some(log_dbg),
            Some(log_root),
            Some(log_rmon),
            Some(log_krnl),
        ) = (
            self.log_init_dma.as_ref(),
            self.log_intr_dma.as_ref(),
            self.log_rm_dma.as_ref(),
            self.log_mnoc_dma.as_ref(),
            self.log_dbg_dma.as_ref(),
            self.log_root_dma.as_ref(),
            self.log_rmon_dma.as_ref(),
            self.log_krnl_dma.as_ref(),
        )
        else {
            klog::record(TAG, 8, 1, 0, 0);
            return Err(AmpereBootError::Failed);
        };
        let (
            Some(shm),
            Some(rmargs),
            Some(rmargs_shared_page),
            Some(libos_args),
            Some(oom_report),
            Some(crash_report),
        ) = (
            self.shm_dma.as_mut(),
            self.rmargs_dma.as_mut(),
            self.rmargs_shared_page_dma.as_ref(),
            self.libos_args_dma.as_mut(),
            self.oom_report_dma.as_ref(),
            self.crash_report_dma.as_ref(),
        )
        else {
            klog::record(TAG, 8, 2, 0, 0);
            return Err(AmpereBootError::Failed);
        };
        let shm_pa = shm.phys_addr();
        let rmargs_pa = rmargs.phys_addr();
        let rmargs_shared_pa = rmargs_shared_page.phys_addr();
        let libos_pa = libos_args.phys_addr();
        let crash_pa = crash_report.phys_addr();
        let args = LibosR620InitArgs {
            log_init_pa: log_init.phys_addr(),
            log_intr_pa: log_intr.phys_addr(),
            log_rm_pa: log_rm.phys_addr(),
            log_mnoc_pa: log_mnoc.phys_addr(),
            log_dbg_pa: log_dbg.phys_addr(),
            log_root_pa: log_root.phys_addr(),
            log_rmon_pa: log_rmon.phys_addr(),
            log_krnl_pa: log_krnl.phys_addr(),
            rmargs_pa,
            oom_report_pa: oom_report.phys_addr(),
            log_size: LIBOS_LOG_BYTES,
            small_log_size: GSP_PAGE,
            oom_report_size: 0x4000,
        };
        if self
            .queues
            // SAFETY: exclusive CPU access at this staging point (DMA use starts only after submission); see as_bytes_mut's # Safety contract
            .write_headers_r620(unsafe { shm.as_bytes_mut() }, shm_pa)
            .is_err()
            || self
                .queues
                .write_rm_args_r620_ext(
                    // SAFETY: exclusive CPU access at this staging point (DMA use starts only after submission); see as_bytes_mut's # Safety contract
                    unsafe { rmargs.as_bytes_mut() },
                    shm_pa,
                    rmargs_shared_pa,
                    GSP_PAGE,
                    ucodes_radix3_addr,
                    ucodes_size,
                )
                .is_err()
            // SAFETY: exclusive CPU access at this staging point (DMA use starts only after submission); see as_bytes_mut's # Safety contract
            || write_libos3_rmargs_r620_full(unsafe { libos_args.as_bytes_mut() }, &args).is_err()
        {
            klog::record(TAG, 8, 3, 0, 0);
            return Err(AmpereBootError::Failed);
        }
        Ok((libos_pa, crash_pa))
    }
    /// R570: LOGINIT/LOGINTR/LOGRM (64 KiB, put ptr + own PTE array), shared queues, 72-byte RMARGS and the 4-entry
    /// LibOS init table, exactly as `r535_gsp_libos_init` / `r535_gsp_shared_init` / `r535_gsp_set_rmargs`.
    #[inline(never)]
    fn ampere_stage_libos_r570(&mut self) -> Result<(u64, u64), AmpereBootError> {
        use nv_win_core::gpu::ga10x_r570 as r;
        let max = DEFAULT_DMA_MAX_PHYS;
        let log = LIBOS_LOG_BYTES as usize;
        // SAFETY: per alloc_coherent's # Safety contract (dma.rs); size is a page multiple bounded by the DMA mask check inside
        self.log_init_dma = unsafe { DmaAllocation::alloc_coherent(log, max) };
        // SAFETY: per alloc_coherent's # Safety contract (dma.rs); size is a page multiple bounded by the DMA mask check inside
        self.log_intr_dma = unsafe { DmaAllocation::alloc_coherent(log, max) };
        // SAFETY: per alloc_coherent's # Safety contract (dma.rs); size is a page multiple bounded by the DMA mask check inside
        self.log_rm_dma = unsafe { DmaAllocation::alloc_coherent(log, max) };
        self.queues = Queues::new(GSP_QUEUE_BYTES);
        self.shm_dma =
            // SAFETY: per alloc_coherent's # Safety contract (dma.rs); size is a page multiple bounded by the DMA mask check inside
            unsafe { DmaAllocation::alloc_coherent(self.queues.total_bytes() as usize, max) };
        // SAFETY: per alloc_coherent's # Safety contract (dma.rs); size is a page multiple bounded by the DMA mask check inside
        self.rmargs_dma = unsafe { DmaAllocation::alloc_coherent(GSP_PAGE as usize, max) };
        // SAFETY: per alloc_uncached's # Safety contract (dma.rs); size validation happens inside
        self.libos_args_dma = unsafe { DmaAllocation::alloc_uncached(GSP_PAGE as usize, max) };
        // SAFETY: per alloc_coherent's # Safety contract (dma.rs); size is a page multiple bounded by the DMA mask check inside
        self.crash_report_dma = unsafe { DmaAllocation::alloc_coherent(GSP_PAGE as usize, max) };
        let (Some(li), Some(lt), Some(lr), Some(shm), Some(rma), Some(la), Some(cr)) = (
            self.log_init_dma.as_mut(),
            self.log_intr_dma.as_mut(),
            self.log_rm_dma.as_mut(),
            self.shm_dma.as_mut(),
            self.rmargs_dma.as_mut(),
            self.libos_args_dma.as_mut(),
            self.crash_report_dma.as_ref(),
        ) else {
            klog::record(TAG, 8, 1, 0, 0);
            return Err(AmpereBootError::Failed);
        };
        let (li_pa, lt_pa, lr_pa) = (li.phys_addr(), lt.phys_addr(), lr.phys_addr());
        // SAFETY: exclusive CPU access at this staging point (DMA use starts only after submission); see as_bytes_mut's # Safety contract
        r::init_log_buffer(unsafe { li.as_bytes_mut() }, li_pa);
        // SAFETY: exclusive CPU access at this staging point (DMA use starts only after submission); see as_bytes_mut's # Safety contract
        r::init_log_buffer(unsafe { lt.as_bytes_mut() }, lt_pa);
        // SAFETY: exclusive CPU access at this staging point (DMA use starts only after submission); see as_bytes_mut's # Safety contract
        r::init_log_buffer(unsafe { lr.as_bytes_mut() }, lr_pa);
        let shm_pa = shm.phys_addr();
        let Some((cmdq, msgq, nr)) = r::init_shm(
            // SAFETY: exclusive CPU access at this staging point (DMA use starts only after submission); see as_bytes_mut's # Safety contract
            unsafe { shm.as_bytes_mut() },
            shm_pa,
            GSP_QUEUE_BYTES as usize,
        ) else {
            klog::record(TAG, 8, 3, 0, 0);
            return Err(AmpereBootError::Failed);
        };
        let rma_pa = rma.phys_addr();
        let ok = r::write_rmargs(
            // SAFETY: exclusive CPU access at this staging point (DMA use starts only after submission); see as_bytes_mut's # Safety contract
            unsafe { rma.as_bytes_mut() },
            shm_pa,
            nr as u32,
            cmdq as u64,
            msgq as u64,
        )
        .is_some();
        // SAFETY: exclusive CPU access at this staging point (DMA use starts only after submission); see as_bytes_mut's # Safety contract
        let t = unsafe { la.as_bytes_mut() };
        let ok = ok
            && r::write_libos_entry(t, 0, b"LOGINIT", li_pa, LIBOS_LOG_BYTES).is_some()
            && r::write_libos_entry(t, 1, b"LOGINTR", lt_pa, LIBOS_LOG_BYTES).is_some()
            && r::write_libos_entry(t, 2, b"LOGRM", lr_pa, LIBOS_LOG_BYTES).is_some()
            && r::write_libos_entry(t, 3, b"RMARGS", rma_pa, GSP_PAGE).is_some();
        if !ok {
            klog::record(TAG, 8, 4, 0, 0);
            return Err(AmpereBootError::Failed);
        }
        klog::record_u64x2(b"AmpR570Q", cmdq as u64, msgq as u64);
        klog::record_u64x2(b"AmpR570L", li_pa, lt_pa);
        klog::record_u64x2(b"AmpR570M", lr_pa, shm_pa);
        Ok((la.phys_addr(), cr.phys_addr()))
    }

    /// R570: queues `GSP_SET_SYSTEM_INFO` then `SET_REGISTRY` (empty table) before the boot (`r535_gsp_oneinit`).
    #[inline(never)]
    fn ampere_queue_init_r570(
        &mut self,
        bar0: &MappedBar0,
        bar0_info: PciResourceBar,
        bar1_info: PciResourceBar,
        bar2_info: PciResourceBar,
        pci_bus: u32,
    ) -> Result<(), AmpereBootError> {
        use nv_win_core::gpu::ga10x_r570 as r;
        const PCFG: u32 = 0x0008_8000;
        let id = bar0.read32(PCFG);
        let sub = bar0.read32(PCFG + 0x2c);
        let rev = bar0.read32(PCFG + 0x08) & 0xff;
        klog::record(b"AmpPcfg", u64::from(id), u64::from(sub), u64::from(rev), 0);
        if id & 0xffff != 0x10de {
            return Err(fail(11, 1));
        }
        self.rpc_seq = 0;
        self.cmdq_write_ptr = 0;
        self.msgq_read_ptr = 0;
        let n = r::encode_system_info(
            &mut self.wire_buf,
            &r::SysInfo {
                bar0: bar0_info.physical_address,
                bar1: bar1_info.physical_address,
                bar2: bar2_info.physical_address,
                bus_dev_func: u64::from((pci_bus & 0xff) << 8),
                max_user_va: 0x0000_7fff_ffff_0000,
                cfg_mirror_base: PCFG,
                cfg_mirror_size: 0x1000,
                pci_device_id: id,
                pci_sub_device_id: sub,
                pci_revision_id: rev,
            },
        )
        .ok_or_else(|| fail(11, 2))?;
        self.ampere_push_r570(r::FN_GSP_SET_SYSTEM_INFO, n)?;
        let n = r::nouveau_registry(&mut self.wire_buf).ok_or_else(|| fail(11, 4))?;
        self.ampere_push_r570(r::FN_SET_REGISTRY, n)?;
        klog::record(TAG, 11, 0, u64::from(self.cmdq_write_ptr), 0);
        Ok(())
    }

    /// Copies one element built from `wire_buf[..payload_len]` into the next free `cmdq` slots and publishes `writePtr`.
    #[inline(never)]
    fn ampere_push_r570(
        &mut self,
        function: u32,
        payload_len: usize,
    ) -> Result<(), AmpereBootError> {
        use nv_win_core::gpu::ga10x_r570 as r;
        let n = r::encode_cmd_element(
            &mut self.scratch,
            self.rpc_seq,
            function,
            &self.wire_buf[..payload_len],
        )
        .ok_or_else(|| fail(11, 5))?;
        let pages = (n / r::PAGE) as u32;
        let cnt = self.queues.count;
        let wptr = self.cmdq_write_ptr;
        if wptr + pages > cnt {
            return Err(fail(11, 6));
        }
        let base = self.queues.cmdq as usize + r::PAGE + wptr as usize * r::PAGE;
        let Some(shm) = self.shm_dma.as_mut() else {
            return Err(fail(11, 7));
        };
        // SAFETY: shm is the live shm_dma allocation (Some-checked immediately above); offset is queue-layout math bounded within the allocation
        let dst = unsafe { shm.as_mut_ptr().add(base) };
        let mut i = 0usize;
        while i < n {
            // SAFETY: dst was computed from shm immediately above; i < n loop guard with n bounded by the checked wire length
            unsafe { ptr::write_volatile(dst.add(i), self.scratch[i]) };
            i += 1;
        }
        self.cmdq_write_ptr = wptr + pages;
        self.rpc_seq = self.rpc_seq.wrapping_add(1);
        let wp_off = self.queues.cmdq + 0x10;
        let wp = self.cmdq_write_ptr;
        self.shm_wr32(wp_off, wp);
        Ok(())
    }

    /// R570 status-queue pump: rings the doorbell, logs every message, handles `GSP_RUN_CPU_SEQUENCER`, returns on
    /// `GSP_INIT_DONE` (static info is not fetched yet).
    #[inline(never)]
    fn ampere_pump_ready_r570(
        &mut self,
        bar0: &mut MappedBar0,
        present_gate: &PresentGate,
    ) -> Result<(), NvStatus> {
        use nv_win_core::gpu::ga10x_r570 as r;
        bar0.write32(NV_PGSP_QUEUE_HEAD_0, 0);
        let t0 = now_us();
        let deadline = t0.saturating_add(45_000_000);
        let mut log_seen = false;
        let mut nmsg = 0u32;
        let mut done = false;
        while now_us() < deadline && !done {
            if !log_seen {
                // SAFETY: d is the live log DMA allocation when Some (map_or otherwise yields 0); its first dword is read volatile
                let put = self.log_init_dma.as_ref().map_or(0u64, |d| unsafe {
                    ptr::read_volatile(d.as_ptr().cast::<u64>())
                });
                if put != 0 {
                    log_seen = true;
                    klog::record(b"AmpLogUp", put, now_us().saturating_sub(t0) / 1000, 0, 0);
                }
            }
            let cnt = self.queues.count;
            let wptr = {
                let Some(shm) = self.shm_dma.as_ref() else {
                    return Err(NvStatus::INSUFFICIENT_RESOURCES);
                };
                // SAFETY: shm is the live shm_dma allocation (Some-checked immediately above); offsets are queue-layout constants within the allocation
                unsafe {
                    ptr::read_volatile(
                        shm.as_ptr()
                            .add(self.queues.msgq as usize + 0x10)
                            .cast::<u32>(),
                    )
                }
            };
            let rptr = self.msgq_read_ptr;
            if wptr >= cnt || rptr == wptr {
                sleep_us(1000);
                continue;
            }
            let hdr_off = self.queues.msgq as usize + r::PAGE + rptr as usize * r::PAGE;
            let Some(shm) = self.shm_dma.as_ref() else {
                return Err(NvStatus::INSUFFICIENT_RESOURCES);
            };
            // SAFETY: shm is the live shm_dma allocation (Some-checked immediately above); offset is queue-layout math bounded within the allocation
            let src = unsafe { shm.as_ptr().add(hdr_off) };
            let mut i = 0usize;
            while i < r::PAGE {
                // SAFETY: base is the live DMA allocation (shm/scratch source); offsets are bounded by the loop count computed above (<= allocation size)
                self.scratch[i] = unsafe { ptr::read_volatile(src.add(i)) };
                i += 1;
            }
            let Some(h) = r::parse_msg_element(&self.scratch[..r::PAGE]) else {
                klog::record(b"AmpMsgBad", u64::from(rptr), u64::from(wptr), 0, 0);
                self.msgq_read_ptr = wptr;
                continue;
            };
            let pages = h.elem_count.max(1).min(cnt);
            // Continuation pages (non-wrapping copy, bounded by the scratch size).
            let mut p = 1u32;
            while p < pages && ((p as usize) + 1) * r::PAGE <= self.scratch.len() {
                let slot = (rptr + p) % cnt;
                let o = self.queues.msgq as usize + r::PAGE + slot as usize * r::PAGE;
                // SAFETY: shm is the live shm_dma allocation (Some-checked immediately above); offset is queue-layout math bounded within the allocation
                let s = unsafe { shm.as_ptr().add(o) };
                let mut j = 0usize;
                while j < r::PAGE {
                    self.scratch[p as usize * r::PAGE + j] =
                        // SAFETY: s points into the live shm allocation at a queue-layout offset; j is bounded by the message-length loop above
                        unsafe { ptr::read_volatile(s.add(j)) };
                    j += 1;
                }
                p += 1;
            }
            nmsg = nmsg.saturating_add(1);
            if nmsg <= 24 {
                klog::record(
                    b"AmpMsg",
                    u64::from(h.function),
                    u64::from(h.rpc_result),
                    u64::from(h.rpc_len),
                    u64::from(rptr) << 32 | u64::from(wptr),
                );
            }
            let plen = (h.rpc_len as usize).saturating_sub(r::RPC_HDR_BYTES);
            let pstart = r::ELEM_HDR_BYTES + r::RPC_HDR_BYTES;
            if h.function == 0x100c && nmsg <= 8 {
                self.ampere_dump_scratch(b"AmpPrn", pstart, plen.min(0x40));
            }
            if h.function == 0x1020 && nmsg <= 3 {
                self.ampere_dump_scratch(b"AmpNoc", pstart, plen.min(0x200));
            }
            if h.function == r::EVENT_GSP_RUN_CPU_SEQUENCER && pstart + plen <= self.scratch.len() {
                let libos_pa = self.libos_args_dma.as_ref().map_or(0, |d| d.phys_addr());
                let mut host = AmpSeqHost {
                    bar0,
                    saved: [0; REG_SAVE_AREA_LEN],
                    libos_pa,
                    app_ver: self.ampere_app_ver,
                };
                let res = gsp_sequencer::execute_rpc_sequencer(
                    &mut host,
                    &self.scratch[pstart..pstart + plen],
                );
                klog::record(
                    b"AmpSeqDn",
                    res.as_ref().copied().unwrap_or(0) as u64,
                    res.err().map_or(0, |e| u64::from(e.0)),
                    0,
                    0,
                );
            } else if h.function == r::EVENT_GSP_INIT_DONE {
                klog::record(b"AmpInitDn", u64::from(h.rpc_result), u64::from(nmsg), 0, 0);
                done = h.rpc_result == 0;
                if !done {
                    return Err(NvStatus(h.rpc_result));
                }
            }
            let next = (rptr + pages) % cnt;
            self.msgq_read_ptr = next;
            let rp_off = self.queues.cmdq + 0x20;
            self.shm_wr32(rp_off, next);
        }
        if !done {
            self.ampere_log_regs(bar0);
            Self::ampere_log_riscv_trace(bar0);
            self.log_hw_state(b"AmpInitTo", bar0);
            return Err(NvStatus::TIMEOUT);
        }
        klog::record(b"AmpReady570", u64::from(nmsg), 0, 0, 0);
        self.ampere_live = true;
        // nouveau `nvkm_gsp_rpc_rd(fn, sizeof(reply))` sends a zeroed payload as large as the reply struct.
        self.wire_buf[..STATIC_INFO_BYTES].fill(0);
        match self.ampere_rpc_r570(bar0, FN_GET_GSP_STATIC_INFO, STATIC_INFO_BYTES, 5_000_000) {
            Ok(plen) => self.ampere_log_static_info(plen),
            Err(st) => klog::record(b"AmpStatErr", u64::from(st.0), 0, 0, 0),
        }
        self.ampere_display_probe(bar0, present_gate);
        Ok(())
    }

    /// `rpc_gsp_rm_alloc_v03_00` (0x28-byte header + params) over the R570 transport; returns the RM status.
    #[inline(never)]
    pub(super) fn ampere_rm_alloc_r570(
        &mut self,
        bar0: &mut MappedBar0,
        h: [u32; 4],
        params: &[u8],
    ) -> Result<u32, NvStatus> {
        self.ampere_rm_alloc_r570_to(bar0, h, params, 3_000_000)
    }

    /// `rpc_free_v03_00` (`NV_VGPU_MSG_FUNCTION_FREE`, 10; nouveau
    /// GPLv2 `r535_gsp_rpc_rm_free`, `r535/nvrm/alloc.h:22-36` and
    /// `alloc.c:28-46`): free one RM object under the display client.
    /// Returns the reply status (0 = success). Used by the S2 ctxdma
    /// teardown path; no other caller issues object frees.
    #[inline(never)]
    pub(super) fn ampere_rm_free_r570(
        &mut self,
        bar0: &mut MappedBar0,
        client: u32,
        object: u32,
    ) -> Result<u32, NvStatus> {
        if client == 0 || object == 0 {
            return Err(NvStatus::INVALID_ARGUMENT);
        }
        let Some(frame) = self.wire_buf.get_mut(..16) else {
            return Err(NvStatus::INVALID_ARGUMENT);
        };
        frame.fill(0);
        if let Some(dst) = frame.get_mut(0..4) {
            dst.copy_from_slice(&client.to_le_bytes());
        }
        if let Some(dst) = frame.get_mut(8..12) {
            dst.copy_from_slice(&object.to_le_bytes());
        }
        let plen = self.ampere_rpc_r570(bar0, FN_FREE, 16, 3_000_000)?;
        if plen < 16 {
            return Err(NvStatus::INVALID_DATA);
        }
        let o = nv_win_core::gpu::ga10x_r570::ELEM_HDR_BYTES
            + nv_win_core::gpu::ga10x_r570::RPC_HDR_BYTES
            + 12;
        let status = match self.scratch.get(o..o + 4) {
            Some(b) => match <[u8; 4]>::try_from(b) {
                Ok(arr) => u32::from_le_bytes(arr),
                Err(_) => return Err(NvStatus::INVALID_DATA),
            },
            None => return Err(NvStatus::INVALID_DATA),
        };
        Ok(status)
    }

    #[inline(never)]
    fn ampere_rm_alloc_r570_to(
        &mut self,
        bar0: &mut MappedBar0,
        h: [u32; 4],
        params: &[u8],
        timeout_us: u64,
    ) -> Result<u32, NvStatus> {
        let n = 0x28 + params.len();
        if n > self.wire_buf.len() {
            return Err(NvStatus::INVALID_ARGUMENT);
        }
        self.wire_buf[..n].fill(0);
        for (i, v) in h.iter().enumerate() {
            self.wire_buf[i * 4..i * 4 + 4].copy_from_slice(&v.to_le_bytes());
        }
        self.wire_buf[0x14..0x18].copy_from_slice(&(params.len() as u32).to_le_bytes());
        self.wire_buf[0x28..n].copy_from_slice(params);
        let o = nv_win_core::gpu::ga10x_r570::ELEM_HDR_BYTES
            + nv_win_core::gpu::ga10x_r570::RPC_HDR_BYTES;
        self.ampere_rpc_r570(bar0, FN_GSP_RM_ALLOC, n, timeout_us)?;
        Ok(u32::from_le_bytes([
            self.scratch[o + 16],
            self.scratch[o + 17],
            self.scratch[o + 18],
            self.scratch[o + 19],
        ]))
    }

    /// `rpc_gsp_rm_control_v03_00` (0x18-byte header + params); the reply params are copied back into `params`.
    #[inline(never)]
    pub(super) fn ampere_rm_ctrl_r570(
        &mut self,
        bar0: &mut MappedBar0,
        client: u32,
        object: u32,
        cmd: u32,
        params: &mut [u8],
    ) -> Result<u32, NvStatus> {
        let n = 0x18 + params.len();
        if n > self.wire_buf.len() {
            return Err(NvStatus::INVALID_ARGUMENT);
        }
        self.wire_buf[..n].fill(0);
        self.wire_buf[0..4].copy_from_slice(&client.to_le_bytes());
        self.wire_buf[4..8].copy_from_slice(&object.to_le_bytes());
        self.wire_buf[8..12].copy_from_slice(&cmd.to_le_bytes());
        self.wire_buf[16..20].copy_from_slice(&(params.len() as u32).to_le_bytes());
        self.wire_buf[0x18..n].copy_from_slice(params);
        let plen = self.ampere_rpc_r570(bar0, FN_GSP_RM_CONTROL, n, 3_000_000)?;
        let o = nv_win_core::gpu::ga10x_r570::ELEM_HDR_BYTES
            + nv_win_core::gpu::ga10x_r570::RPC_HDR_BYTES;
        let take = plen.saturating_sub(0x18).min(params.len());
        params[..take].copy_from_slice(&self.scratch[o + 0x18..o + 0x18 + take]);
        Ok(u32::from_le_bytes([
            self.scratch[o + 12],
            self.scratch[o + 13],
            self.scratch[o + 14],
            self.scratch[o + 15],
        ]))
    }

    /// `rpc_gsp_rm_control_v03_00` like [`Self::ampere_rm_ctrl_r570`], but the zeroed `params_len`-byte parameter block is
    /// staged directly in `wire_buf` (no stack copy, for large replies) and the reply parameters are left in
    /// `self.scratch` at `ELEM_HDR + RPC_HDR + 0x18`. Returns `(rm_status, reply_payload_len)`.
    #[inline(never)]
    fn ampere_rm_ctrl_r570_raw(
        &mut self,
        bar0: &mut MappedBar0,
        client: u32,
        object: u32,
        cmd: u32,
        params_len: usize,
    ) -> Result<(u32, usize), NvStatus> {
        let n = 0x18 + params_len;
        if n > self.wire_buf.len() {
            return Err(NvStatus::INVALID_ARGUMENT);
        }
        self.wire_buf[..n].fill(0);
        self.wire_buf[0..4].copy_from_slice(&client.to_le_bytes());
        self.wire_buf[4..8].copy_from_slice(&object.to_le_bytes());
        self.wire_buf[8..12].copy_from_slice(&cmd.to_le_bytes());
        self.wire_buf[16..20].copy_from_slice(&(params_len as u32).to_le_bytes());
        let plen = self.ampere_rpc_r570(bar0, FN_GSP_RM_CONTROL, n, 3_000_000)?;
        let o = nv_win_core::gpu::ga10x_r570::ELEM_HDR_BYTES
            + nv_win_core::gpu::ga10x_r570::RPC_HDR_BYTES;
        Ok((self.scratch_u32(o + 12), plen))
    }

    /// Little-endian `u32` at `off` in the last received message page (0 when out of range).
    fn scratch_u32(&self, off: usize) -> u32 {
        match self.scratch.get(off..off + 4) {
            Some(b) => u32::from_le_bytes([b[0], b[1], b[2], b[3]]),
            None => 0,
        }
    }

    /// Gate 1a (`EvoClasses`): `NV0080_CTRL_CMD_GPU_GET_CLASSLIST_V2` (0x800292, `{numClasses, classList[200]}`, 804 B
    /// measured against the 620.85 headers) on the device, to see which `*70/*7D/*7E` display classes this RM exposes.
    /// `[A]` the display class family is chosen from this list in NVKMS (`nvkms-hal.c`); nouveau uses its chip table.
    /// Records `EvoClasses a=rm_status b=numClasses c=bitmask d=windowPresentMask<<32|numHeads`. Bits: 0 `c670`,
    /// 1 `c67d`, 2 `c67e`, 3 `c57d`, 4 `c57e`, 5 `c37d`, 6 `c37e`, 7 `c970`, 8 `c97d`, 9 `c97e`, 10 `ca70`, 11 `ca7d`,
    /// 12 `ca7e`, 13 `c770`, 14 `c77d`, 15 `c77e`.
    #[inline(never)]
    fn ampere_evo_classes(
        &mut self,
        bar0: &mut MappedBar0,
        client: u32,
        device: u32,
        win_mask: u32,
        nheads: u32,
    ) {
        const WANT: [u32; 16] = [
            0xc670, 0xc67d, 0xc67e, 0xc57d, 0xc57e, 0xc37d, 0xc37e, 0xc970, 0xc97d, 0xc97e, 0xca70,
            0xca7d, 0xca7e, 0xc770, 0xc77d, 0xc77e,
        ];
        let tail = (u64::from(win_mask) << 32) | u64::from(nheads);
        let (st, plen) = match self.ampere_rm_ctrl_r570_raw(bar0, client, device, 0x0080_0292, 804)
        {
            Ok(v) => v,
            Err(e) => {
                klog::record(b"EvoClasses", 0xe000_0000, u64::from(e.0), 0, tail);
                return;
            }
        };
        let base = nv_win_core::gpu::ga10x_r570::ELEM_HDR_BYTES
            + nv_win_core::gpu::ga10x_r570::RPC_HDR_BYTES
            + 0x18;
        let n = self.scratch_u32(base) as usize;
        let cnt = n.min(200).min(plen.saturating_sub(0x18 + 4) / 4);
        let mut bits = 0u64;
        let mut i = 0usize;
        while i < cnt {
            let c = self.scratch_u32(base + 4 + 4 * i);
            let mut k = 0usize;
            while k < WANT.len() {
                if WANT[k] == c {
                    bits |= 1 << k;
                }
                k += 1;
            }
            i += 1;
        }
        klog::record(b"EvoClasses", u64::from(st), n as u64, bits, tail);
    }

    /// Gate 1b (`EvoRoot`, `EvoCaps`): allocate the display root `NV50_DISPLAY`-family class `0xc670` (`GA102_DISP`)
    /// under the device (nouveau `r535_disp_init`: handle `class << 16`, no params), then
    /// `NV5070_CTRL_CMD_SYSTEM_GET_CAPS_V2` (0x50700709, `{subdeviceIndex, capsTbl[1]}` = 8 B) on it. Returns whether
    /// the root exists.
    #[inline(never)]
    fn ampere_evo_root(&mut self, bar0: &mut MappedBar0, client: u32, device: u32) -> bool {
        const ROOT: u32 = 0xc670_0000;
        let r = self.ampere_rm_alloc_r570(bar0, [client, device, ROOT, 0xc670], &[]);
        klog::record(
            b"EvoRoot",
            r.as_ref().copied().unwrap_or(0xe000_0000) as u64,
            r.as_ref().err().map_or(0, |e| u64::from(e.0)),
            0,
            0,
        );
        if r != Ok(0) {
            return false;
        }
        match self.ampere_rm_ctrl_r570_raw(bar0, client, ROOT, 0x5070_0709, 8) {
            Ok((st, _)) => {
                let o = nv_win_core::gpu::ga10x_r570::ELEM_HDR_BYTES
                    + nv_win_core::gpu::ga10x_r570::RPC_HDR_BYTES
                    + 0x18;
                klog::record(
                    b"EvoCaps",
                    u64::from(st),
                    u64::from(self.scratch_u32(o + 4) & 0xff),
                    0,
                    0,
                );
            }
            Err(e) => klog::record(b"EvoCaps", 0xe000_0000, u64::from(e.0), 0, 0),
        }
        true
    }

    /// Registers a 4 KiB host-coherent push buffer for display channel (`class`, `inst`) through the GSP-internal
    /// subdevice (`NV2080_CTRL_CMD_INTERNAL_DISPLAY_CHANNEL_PUSHBUFFER` 0x20800a58, nouveau
    /// `r570_disp_chan_set_pushbuf`). The 56-byte layout was measured against the 620.85 headers.
    #[inline(never)]
    fn ampere_evo_register_pb(
        &mut self,
        bar0: &mut MappedBar0,
        ic: u32,
        isub: u32,
        class: u32,
        inst: u32,
        pa: u64,
    ) -> Result<u32, NvStatus> {
        let mut pb = [0u8; 56];
        pb[0..4].copy_from_slice(&1u32.to_le_bytes()); // addressSpace = ADDR_SYSMEM
        pb[8..16].copy_from_slice(&pa.to_le_bytes());
        pb[16..24].copy_from_slice(&0xfffu64.to_le_bytes()); // inclusive limit of a 4 KiB buffer
        pb[24..28].copy_from_slice(&1u32.to_le_bytes()); // cacheSnoop
        pb[28..32].copy_from_slice(&class.to_le_bytes());
        pb[32..36].copy_from_slice(&inst.to_le_bytes());
        pb[36] = 1; // valid
        pb[40..44].copy_from_slice(&3u32.to_le_bytes()); // pbTargetAperture = PHYS_PCI_COHERENT
        pb[48..52].copy_from_slice(&1u32.to_le_bytes()); // subDeviceId = BIT(0)
        self.ampere_rm_ctrl_r570(bar0, ic, isub, 0x2080_0a58, &mut pb)
    }

    /// Gate 2a (`EvoAlloc` stages 1-3): register the Core push buffer and allocate `NVC67D` instance 0 under the root,
    /// WITHOUT submitting any method (no UPDATE). Stage 1 = PB registration (b status, c phys addr), stage 2 = channel
    /// alloc (b status, c ms, d attempt), stage 3 = control page after alloc (b PUT, c GET).
    #[inline(never)]
    fn ampere_evo_core_alloc(
        &mut self,
        bar0: &mut MappedBar0,
        client: u32,
        ic: u32,
        isub: u32,
    ) -> bool {
        const CLASS: u32 = 0xc67d;
        const ROOT: u32 = 0xc670_0000;
        const USER: u32 = 0x68_0000;
        if self.disp_pb_dma.is_none() {
            self.disp_pb_dma = alloc(0x1000);
        }
        let Some(pa) = self.disp_pb_dma.as_ref().map(|d| d.phys_addr()) else {
            klog::record(b"EvoAlloc", 1, 0xdead, 0, 0);
            return false;
        };
        let r = self.ampere_evo_register_pb(bar0, ic, isub, CLASS, 0, pa);
        klog::record(
            b"EvoAlloc",
            1,
            r.as_ref().copied().unwrap_or(0xe000_0000) as u64,
            pa,
            0,
        );
        if r != Ok(0) {
            return false;
        }
        // NV50VAIO_CHANNELDMA_ALLOCATION_PARAMETERS (40 B): channelInstance +0 (0), offset +12 (0), subDeviceId +32.
        let mut cp = [0u8; 40];
        cp[32..36].copy_from_slice(&1u32.to_le_bytes());
        let mut attempt = 0u32;
        let r = loop {
            let t0 = now_us();
            // nouveau r570_dmac_alloc: handle (class << 16) | instance, parent = display root.
            let r = self.ampere_rm_alloc_r570_to(
                bar0,
                [client, ROOT, CLASS << 16, CLASS],
                &cp,
                10_000_000,
            );
            klog::record(
                b"EvoAlloc",
                2,
                r.as_ref().copied().unwrap_or(0xe000_0000) as u64,
                now_us().saturating_sub(t0) / 1000,
                u64::from(attempt),
            );
            attempt += 1;
            if r == Ok(0) || attempt >= 3 {
                break r;
            }
            sleep_us(3_000_000);
        };
        if r != Ok(0) {
            return false;
        }
        klog::record(
            b"EvoAlloc",
            3,
            u64::from(bar0.read32(USER)),
            u64::from(bar0.read32(USER + 4)),
            0,
        );
        true
    }

    /// Gate 2b (`EvoAlloc` stages `0x20|inst` PB, `0x30|inst` alloc, `0x40|inst` control page; `EvoWinDg` on failure):
    /// register one Window push buffer and allocate `NVC67E` for the first instances present in `windowPresentMask`
    /// (nouveau takes the Window instances from that mask, `r570_disp_get_static_info`; the old experiment hardcoded
    /// instance 0). No method is submitted. Stops at the first success (at most 3 tries).
    #[inline(never)]
    fn ampere_evo_window_alloc(
        &mut self,
        bar0: &mut MappedBar0,
        client: u32,
        ic: u32,
        isub: u32,
        win_mask: u32,
    ) -> Option<u32> {
        const CLASS: u32 = 0xc67e;
        const ROOT: u32 = 0xc670_0000;
        if self.disp_win_pb_dma.is_none() {
            self.disp_win_pb_dma = alloc(0x1000);
        }
        let Some(pa) = self.disp_win_pb_dma.as_ref().map(|d| d.phys_addr()) else {
            klog::record(b"EvoAlloc", 0x20, 0xdead, 0, 0);
            return None;
        };
        let mut cand = if win_mask != 0 { win_mask } else { 1 };
        let mut tried = 0u32;
        while cand != 0 && tried < 3 {
            let inst = cand.trailing_zeros();
            cand &= cand - 1;
            tried += 1;
            let user = 0x69_0000 + inst * 0x1000;
            let r = self.ampere_evo_register_pb(bar0, ic, isub, CLASS, inst, pa);
            klog::record(
                b"EvoAlloc",
                0x20 | u64::from(inst),
                r.as_ref().copied().unwrap_or(0xe000_0000) as u64,
                pa,
                0,
            );
            if r != Ok(0) {
                continue;
            }
            let mut cp = [0u8; 40];
            cp[0..4].copy_from_slice(&inst.to_le_bytes()); // channelInstance
            cp[32..36].copy_from_slice(&1u32.to_le_bytes()); // subDeviceId
            let t0 = now_us();
            let r = self.ampere_rm_alloc_r570_to(
                bar0,
                [client, ROOT, (CLASS << 16) | inst, CLASS],
                &cp,
                8_000_000,
            );
            klog::record(
                b"EvoAlloc",
                0x30 | u64::from(inst),
                r.as_ref().copied().unwrap_or(0xe000_0000) as u64,
                now_us().saturating_sub(t0) / 1000,
                r.as_ref().err().map_or(0, |e| u64::from(e.0)),
            );
            if r == Ok(0) {
                klog::record(
                    b"EvoAlloc",
                    0x40 | u64::from(inst),
                    u64::from(bar0.read32(user)),
                    u64::from(bar0.read32(user + 4)),
                    0,
                );
                return Some(inst);
            }
            // Failure diagnostics: Core and this Window's control pages and the NvDisplay window mask/count registers.
            klog::record(
                b"EvoWinDg",
                u64::from(inst),
                (u64::from(bar0.read32(0x68_0000)) << 32) | u64::from(bar0.read32(0x68_0004)),
                (u64::from(bar0.read32(user)) << 32) | u64::from(bar0.read32(user + 4)),
                (u64::from(bar0.read32(0x61_0064)) << 32) | u64::from(bar0.read32(0x61_0074)),
            );
        }
        None
    }

    /// Gate 3 / 3b (`EvoKick`): one bounded submission on an allocated, still-pristine channel. `words` are method
    /// words written at ring offset 0 of the channel's registered push buffer (`PushRing` bookkeeping), then PUT (BAR0
    /// control page `user`+0) is set to the byte length and GET (`user`+4) is polled for at most 200 ms. Record:
    /// `a` = `stage` (`1` Core NOP, `2` Core UPDATE, `0x10|inst` Window NOP, `0x20|inst` Window UPDATE),
    /// `b` = PUT<<32 | GET before, `c` = PUT<<32 | GET after the wait, `d` = polls | ring error code << 16 |
    /// 1<<32 when GET reached PUT. Returns whether the channel consumed the stream. Refuses (records `d` bit 63) when
    /// PUT/GET are not both equal on entry or the push buffer is missing.
    #[inline(never)]
    fn ampere_evo_kick(
        &mut self,
        bar0: &mut MappedBar0,
        stage: u64,
        user: u32,
        window: bool,
        words: &[u32],
    ) -> bool {
        use nv_win_core::gpu::display::evo_ring::{PushRing, RingWrite};
        let (put0, get0) = (bar0.read32(user), bar0.read32(user + 4));
        let before = (u64::from(put0) << 32) | u64::from(get0);
        let dma = if window {
            self.disp_win_pb_dma.as_mut()
        } else {
            self.disp_pb_dma.as_mut()
        };
        let Some(dma) = dma else {
            klog::record(b"EvoKick", stage, before, 0, 1 << 63);
            return false;
        };
        if put0 != get0 || put0 != 0 {
            klog::record(b"EvoKick", stage, before, 0, 1 << 63);
            return false;
        }
        let mut ring = PushRing::default();
        let res = match ring.reserve(words.len() as u32) {
            Ok(r) => r,
            Err(e) => {
                klog::record(b"EvoKick", stage, before, 0, (e as u64 + 1) << 16);
                return false;
            }
        };
        let RingWrite::Packet { byte_offset, .. } = res.write() else {
            klog::record(b"EvoKick", stage, before, 0, 0x7f << 16);
            return false;
        };
        {
            // SAFETY: exclusive CPU access at this staging point (DMA use starts only after submission); see as_bytes_mut's # Safety contract
            let buf = unsafe { dma.as_bytes_mut() };
            let mut i = 0usize;
            while i < words.len() {
                let at = byte_offset as usize + i * 4;
                let Some(dst) = buf.get_mut(at..at + 4) else {
                    klog::record(b"EvoKick", stage, before, 0, 0x7e << 16);
                    return false;
                };
                dst.copy_from_slice(&words[i].to_le_bytes());
                i += 1;
            }
        }
        let Ok(put) = ring.publish(res) else {
            klog::record(b"EvoKick", stage, before, 0, 0x7d << 16);
            return false;
        };
        core::sync::atomic::fence(core::sync::atomic::Ordering::SeqCst);
        bar0.write32(user, put);
        let mut n = 0u32;
        let mut get = bar0.read32(user + 4);
        while get != put && n < 200 {
            sleep_us(1_000);
            get = bar0.read32(user + 4);
            n += 1;
        }
        let done = get == put;
        let after = (u64::from(bar0.read32(user)) << 32) | u64::from(get);
        klog::record(
            b"EvoKick",
            stage,
            before,
            after,
            u64::from(n) | (u64::from(done) << 32),
        );
        done
    }

    /// Read-only head/SOR/link evidence (`EvoHead`, `EvoHeadLk`; docs/DISPLAY_READBACK_REA.md, encoders from
    /// `nv_win_core::gpu::display::head_readback`): per head `SYSTEM_GET_ACTIVE`; for an active head also
    /// `SPECIFIC_OR_GET_INFO`, `DP_GET_LINK_CONFIG`, `SYSTEM_GET_SCANLINE` and `SYSTEM_GET_VBLANK_COUNTER` on the
    /// Display Common object. `tag` = 0 before / 1 after a gate. `EvoHead`: a = tag<<8|head, b = displayId,
    /// c = sor<<32|protocol, d = orType<<32|status bits (0x1 get_active ok, 0x2 or_info ok, 0x4 dp ok, 0x8 scan ok).
    /// `EvoHeadLk`: a = tag<<8|head, b = lanes<<32|link_bw, c = fec, d = scanline<<32|vblank. Returns the number of
    /// heads with a nonzero displayId (an "active head to restore").
    #[inline(never)]
    fn ampere_evo_head_readback(&mut self, bar0: &mut MappedBar0, client: u32, tag: u64) -> u32 {
        use nv_win_core::gpu::display::head_readback as hr;
        const DISP: u32 = 0x0073_0000;
        let mut active = 0u32;
        let mut head = 0u32;
        while head < 4 {
            let mut st = 0u64;
            let mut buf = [0u8; 64];
            let id_tag = (tag << 8) | u64::from(head);
            let req = hr::SystemGetActiveReq {
                subdevice: 0,
                head,
                flags: 0,
            };
            // `ctrl0073system.h:646-647` and `nvkms-rm.c:1337-1345`: NV_OK with displayId 0
            // means no display is active. nvkms sends this same 20-byte struct, subDeviceInstance 0,
            // flags CLIENT_DISABLE (0). Our encoder matches that. `0x1f` is INVALID_ARGUMENT, not
            // INVALID_PARAM_STRUCT (`0x3a`), so the size was accepted and an argument was not.
            // The 2026 open `rpc_gsp_rm_control_v03_00` puts `params` 16 bytes later than this
            // R570 wrapper's `0x18`. That wrapper is what returned the coherent `0x7f00` mask, so
            // it is not retargeted here.
            let mut rm_status = 0xffff_ffffu32;
            let mut raw_id = 0u32;
            let mut raw_sor = 0u32;
            let mut display_id = 0u32;
            let mut sor = 0u32;
            if let Some(n) = hr::encode_system_get_active(&req, &mut buf) {
                match self.ampere_rm_ctrl_r570(
                    bar0,
                    client,
                    DISP,
                    hr::NV0073_CTRL_CMD_SYSTEM_GET_ACTIVE,
                    &mut buf[..n],
                ) {
                    Ok(status) => {
                        rm_status = status;
                        if let Some(rep) = hr::decode_system_get_active_reply(&buf[..n]) {
                            raw_id = rep.display_id;
                            raw_sor = rep.stale_sor_index;
                            if status == 0 {
                                st |= 1;
                                display_id = rep.display_id;
                                sor = rep.stale_sor_index;
                            }
                        }
                    }
                    Err(err) => rm_status = err.0,
                }
            }
            klog::record(
                b"EvoAct",
                id_tag,
                u64::from(rm_status),
                u64::from(raw_id),
                u64::from(raw_sor),
            );
            if display_id == 0 {
                klog::record(b"EvoHead", id_tag, 0, u64::from(sor) << 32, st);
                head += 1;
                continue;
            }
            active += 1;
            let (mut proto, mut ortype) = (0u32, 0u32);
            let mut ob = [0u8; 64];
            let oreq = hr::OrGetInfoReq {
                subdevice: 0,
                display_id,
            };
            if let Some(n) = hr::encode_or_get_info_req(&oreq, &mut ob) {
                let r = self.ampere_rm_ctrl_r570(
                    bar0,
                    client,
                    DISP,
                    hr::NV0073_CTRL_CMD_SPECIFIC_OR_GET_INFO,
                    &mut ob[..n],
                );
                if r == Ok(0) {
                    if let Some(rep) = hr::decode_or_get_info_reply(&ob[..n]) {
                        st |= 2;
                        sor = rep.index;
                        proto = rep.protocol;
                        ortype = rep.or_type;
                    }
                }
            }
            klog::record(
                b"EvoHead",
                id_tag,
                u64::from(display_id),
                (u64::from(sor) << 32) | u64::from(proto),
                (u64::from(ortype) << 32) | st,
            );
            let (mut lanes, mut bw, mut fec) = (0u32, 0u32, 0u64);
            let mut lb = [0u8; 32];
            let lreq = hr::DpLinkConfigReq {
                subdevice: 0,
                display_id,
            };
            if let Some(n) = hr::encode_dp_link_config_req(&lreq, &mut lb) {
                let r = self.ampere_rm_ctrl_r570(
                    bar0,
                    client,
                    DISP,
                    hr::NV0073_CTRL_CMD_DP_GET_LINK_CONFIG,
                    &mut lb[..n],
                );
                if r == Ok(0) {
                    if let Some(rep) = hr::decode_dp_link_config_reply(&lb[..n]) {
                        lanes = rep.lane_count;
                        bw = rep.link_bw;
                        fec = u64::from(rep.fec_enabled);
                    }
                }
            }
            let (mut scan, mut vb) = (0xffff_ffffu32, 0u32);
            let mut sb = [0u8; 24];
            if let Some(n) = hr::encode_scanline_req(0, head, &mut sb) {
                let r = self.ampere_rm_ctrl_r570(
                    bar0,
                    client,
                    DISP,
                    hr::NV0073_CTRL_CMD_SYSTEM_GET_SCANLINE,
                    &mut sb[..n],
                );
                if r == Ok(0) {
                    if let Some(rep) = hr::decode_scanline_reply(&sb[..n]) {
                        scan = rep.scanline;
                    }
                }
            }
            let mut vbuf = [0u8; 16];
            if let Some(n) = hr::encode_vblank_req(0, head, &mut vbuf) {
                let r = self.ampere_rm_ctrl_r570(
                    bar0,
                    client,
                    DISP,
                    hr::NV0073_CTRL_CMD_SYSTEM_GET_VBLANK_COUNTER,
                    &mut vbuf[..n],
                );
                if r == Ok(0) {
                    if let Some(v) = hr::decode_vblank_reply(&vbuf[..n]) {
                        vb = v;
                    }
                }
            }
            klog::record(
                b"EvoHeadLk",
                id_tag,
                (u64::from(lanes) << 32) | u64::from(bw),
                fec,
                (u64::from(scan) << 32) | u64::from(vb),
            );
            head += 1;
        }
        self.ampere_evo_connector_probe(bar0, client, tag);
        active
    }

    /// Read-only supported/connected displays and per-connector SOR/DFP info. No `DP_CTRL`, no UPDATE.
    #[inline(never)]
    fn ampere_evo_connector_probe(&mut self, bar0: &mut MappedBar0, client: u32, tag: u64) {
        use nv_win_core::gpu::display::head_readback as hr;
        const DISP: u32 = 0x0073_0000;
        let mut mask = 0u32;
        let mut sup = [0u8; 12];
        if let Some(n) = hr::encode_system_get_supported(0, &mut sup) {
            match self.ampere_rm_ctrl_r570(
                bar0,
                client,
                DISP,
                hr::NV0073_CTRL_CMD_SYSTEM_GET_SUPPORTED,
                &mut sup[..n],
            ) {
                Ok(status) => {
                    let (m, ddc) = hr::decode_system_get_supported_reply(&sup[..n])
                        .map(|rep| (rep.display_mask, rep.display_mask_ddc))
                        .unwrap_or((0, 0));
                    if status == 0 {
                        mask = m;
                    }
                    klog::record(
                        b"EvoSup",
                        tag,
                        u64::from(status),
                        u64::from(m),
                        u64::from(ddc),
                    );
                }
                Err(err) => klog::record(b"EvoSup", tag, u64::from(err.0), 0, 0),
            }
        }
        let mut hot = [0u8; 16];
        if let Some(n) =
            hr::encode_connect_state(0, hr::CONNECT_STATE_FLAGS_CACHED_NO_DDC, mask, &mut hot)
        {
            match self.ampere_rm_ctrl_r570(
                bar0,
                client,
                DISP,
                hr::NV0073_CTRL_CMD_SYSTEM_GET_CONNECT_STATE,
                &mut hot[..n],
            ) {
                Ok(status) => {
                    let (m, retry) = hr::decode_connect_state_reply(&hot[..n])
                        .map(|rep| (rep.display_mask, rep.retry_time_ms))
                        .unwrap_or((0, 0));
                    klog::record(
                        b"EvoHot",
                        tag,
                        u64::from(status),
                        u64::from(m),
                        u64::from(retry),
                    );
                }
                Err(err) => klog::record(b"EvoHot", tag, u64::from(err.0), 0, 0),
            }
        }
        let mut bit = 0u32;
        let mut seen = 0u32;
        while bit < 32 && seen < 8 {
            let id = 1u32 << bit;
            if mask & id != 0 {
                seen += 1;
                self.ampere_evo_one_connector(bar0, client, tag, id);
            }
            bit += 1;
        }
    }

    /// One supported displayId: type, SOR/protocol, DFP signal flags. Read-only.
    #[inline(never)]
    fn ampere_evo_one_connector(
        &mut self,
        bar0: &mut MappedBar0,
        client: u32,
        tag: u64,
        display_id: u32,
    ) {
        use nv_win_core::gpu::display::head_readback as hr;
        const DISP: u32 = 0x0073_0000;
        let id_tag = (tag << 32) | u64::from(display_id);
        let mut kind = [0u8; 12];
        if let Some(n) = hr::encode_specific_get_type(0, display_id, &mut kind) {
            match self.ampere_rm_ctrl_r570(
                bar0,
                client,
                DISP,
                hr::NV0073_CTRL_CMD_SPECIFIC_GET_TYPE,
                &mut kind[..n],
            ) {
                Ok(status) => {
                    let ty = hr::decode_specific_get_type_reply(&kind[..n]).unwrap_or(0);
                    klog::record(b"EvoTyp", id_tag, u64::from(status), u64::from(ty), 0);
                }
                Err(err) => klog::record(b"EvoTyp", id_tag, u64::from(err.0), 0, 0),
            }
        }
        let mut ob = [0u8; 64];
        let oreq = hr::OrGetInfoReq {
            subdevice: 0,
            display_id,
        };
        if let Some(n) = hr::encode_or_get_info_req(&oreq, &mut ob) {
            match self.ampere_rm_ctrl_r570(
                bar0,
                client,
                DISP,
                hr::NV0073_CTRL_CMD_SPECIFIC_OR_GET_INFO,
                &mut ob[..n],
            ) {
                Ok(status) => match hr::decode_or_get_info_reply(&ob[..n]) {
                    Some(rep) => {
                        // `record` prints 8 hex digits, so a value above 32 bits is truncated.
                        // SOR index gets its own record instead of the high half of `EvoOr` c.
                        klog::record(
                            b"EvoOr",
                            u64::from(display_id),
                            u64::from(status),
                            u64::from(rep.or_type),
                            u64::from(rep.protocol),
                        );
                        klog::record(
                            b"EvoIdx",
                            u64::from(display_id),
                            u64::from(status),
                            u64::from(rep.index),
                            u64::from(rep.dcb_index),
                        );
                        if status == 0
                            && rep.or_type
                                == nv_win_abi::rm_display_ctrl::NV0073_CTRL_SPECIFIC_OR_TYPE_SOR
                            && rep.protocol
                                == nv_win_abi::rm_display_ctrl::NV0073_CTRL_SPECIFIC_OR_PROTOCOL_DP_A
                        {
                            self.ampere_evo_dp_caps_readback(
                                bar0,
                                client,
                                display_id,
                                rep.index,
                            );
                        }
                    }
                    None => klog::record(b"EvoOr", id_tag, u64::from(status), 0, 0),
                },
                Err(err) => klog::record(b"EvoOr", id_tag, u64::from(err.0), 0, 0),
            }
        }
        let mut dfp = [0u8; 16];
        let dreq = hr::DfpGetInfoReq {
            subdevice: 0,
            display_id,
        };
        if let Some(n) = hr::encode_dfp_get_info_req(&dreq, &mut dfp) {
            match self.ampere_rm_ctrl_r570(
                bar0,
                client,
                DISP,
                hr::NV0073_CTRL_CMD_DFP_GET_INFO,
                &mut dfp[..n],
            ) {
                Ok(status) => match hr::decode_dfp_get_info_reply(&dfp[..n]) {
                    Some(rep) => klog::record(
                        b"EvoDfp",
                        id_tag,
                        u64::from(status),
                        u64::from(rep.flags),
                        u64::from(rep.uhbr_supported),
                    ),
                    None => klog::record(b"EvoDfp", id_tag, u64::from(status), 0, 0),
                },
                Err(err) => klog::record(b"EvoDfp", id_tag, u64::from(err.0), 0, 0),
            }
        }
    }

    /// Read-only DP source capability query. The SOR index comes only from the successful
    /// `SPECIFIC_OR_GET_INFO` result above; do not infer it from connector order or a fixed value.
    #[inline(never)]
    fn ampere_evo_dp_caps_readback(
        &mut self,
        bar0: &mut MappedBar0,
        client: u32,
        display_id: u32,
        sor_index: u32,
    ) {
        use nv_win_abi::rm_display_ctrl::{DpGetCaps, NV0073_CTRL_CMD_DP_GET_CAPS};
        use nv_win_abi::Wire;

        let mut wire = [0u8; DpGetCaps::SIZE];
        let req = DpGetCaps {
            subdevice: 0,
            sor_index,
            max_link_rate: 0,
            dp_versions: 0,
            uhbr_supported: 0,
            multistream: false,
            sc_enabled: false,
            high_watermarks: false,
            pc2_disabled: false,
            single_head_mst: false,
            fec_supported: false,
            train_phy_repeater: false,
            override_link_bw: false,
            use_rg_flush: false,
            support_downspread: false,
            avoid_hbr3: false,
            polling_dp_mst: false,
            dp_tunneling_bug_war: false,
            internal_dp_tunneling: false,
            dsc: nv_win_abi::rm_display_ctrl::DscCaps {
                supported: false,
                format_mask: 0,
                line_buf_kb: 0,
                rate_buf_kb: 0,
                bpp_precision: 0,
                max_slices: 0,
                line_buf_depth: 0,
            },
        };
        if req.encode(&mut wire).is_err() {
            klog::record(b"EvoDpc", u64::from(display_id), u64::MAX, 0, 0);
            return;
        }
        match self.ampere_rm_ctrl_r570(
            bar0,
            client,
            0x0073_0000,
            NV0073_CTRL_CMD_DP_GET_CAPS,
            &mut wire,
        ) {
            Ok(status) => match DpGetCaps::decode(&wire) {
                Ok(rep) if status == 0 => klog::record(
                    b"EvoDpc",
                    u64::from(display_id),
                    u64::from(status),
                    (u64::from(rep.max_link_rate) << 32) | u64::from(rep.dp_versions),
                    (u64::from(rep.uhbr_supported) << 32) | u64::from(rep.fec_supported),
                ),
                _ => klog::record(b"EvoDpc", u64::from(display_id), u64::from(status), 0, 0),
            },
            Err(err) => klog::record(b"EvoDpc", u64::from(display_id), u64::from(err.0), 0, 0),
        }
    }

    /// Gates 1-4 (see [`evo_gate`]). Gate 1: class list, display root, root caps. Gate 2: Core + one Window channel
    /// allocated, nothing submitted. Gate 3: NOP kick each. Gate 4: NOP + bare UPDATE each. The klog is flushed to the file after each phase (the ring is small).
    #[inline(never)]
    #[allow(clippy::too_many_arguments)]
    fn ampere_evo_gates(
        &mut self,
        bar0: &mut MappedBar0,
        client: u32,
        device: u32,
        ic: u32,
        isub: u32,
        gate: u8,
        win_mask: u32,
        nheads: u32,
    ) {
        // DENY-MORE (gate-9 bypass closure): this function used to trust
        // raw `gate >= 3` / `gate >= 4` numeric thresholds, so any caller
        // passing 5..=9 reached kick + bare UPDATE. Fail closed on the
        // action mapping instead: only Probe/Allocate/NopKick/BareUpdate
        // may proceed at all; every other digit returns before any work.
        let action = action_for_gate(gate);
        if !matches!(
            action,
            EvoGateAction::Probe
                | EvoGateAction::AllocateChannels
                | EvoGateAction::NopKick
                | EvoGateAction::LegacyBareUpdate
        ) {
            return;
        }
        self.ampere_evo_classes(bar0, client, device, win_mask, nheads);
        let root_ok = self.ampere_evo_root(bar0, client, device);
        let heads_before = self.ampere_evo_head_readback(bar0, client, 0);
        // SAFETY: called at Evo gate milestones; flushes the initialized klog ring to the Evo dump file
        unsafe { klog::flush_to_evo_file() };
        if gate < 2 || action == EvoGateAction::Probe || !root_ok {
            return;
        }
        if !self.ampere_evo_core_alloc(bar0, client, ic, isub) {
            // SAFETY: called at Evo gate milestones; flushes the initialized klog ring to the Evo dump file
            unsafe { klog::flush_to_evo_file() };
            return;
        }
        let win = self.ampere_evo_window_alloc(bar0, client, ic, isub, win_mask);
        self.window_channel = win.unwrap_or(0);
        // SAFETY: called at Evo gate milestones; flushes the initialized klog ring to the Evo dump file
        unsafe { klog::flush_to_evo_file() };
        // A kick (NopKick/LegacyBareUpdate actions) changes display
        // state: it needs an active head to compare against / restore.
        if gate < 3
            || !matches!(
                action,
                EvoGateAction::NopKick | EvoGateAction::LegacyBareUpdate
            )
            || heads_before == 0
            || !evo_kick_begin()
        {
            if gate >= 3 && heads_before == 0 {
                klog::record(b"EvoSafe", 5, 0, 0, 0);
            }
            // SAFETY: called at Evo gate milestones; flushes the initialized klog ring to the Evo dump file
            unsafe { klog::flush_to_evo_file() };
            return;
        }
        // Gate 3: one NOP dword (`NVC67x_DMA_DATA_NOP`, a count-0 method header) per channel. Gate 4: NOP followed by
        // a bare UPDATE (`NVC67x_UPDATE` 0x200, data 1 = RELEASE_ELV, the encoding already consumed by Core in
        // runs #81/#84). Core first; Window only if Core consumed its stream.
        let upd = [0u32, (1 << 18) | 0x200, 1];
        let (words, cs, ws): (&[u32], u64, u64) = if action == EvoGateAction::LegacyBareUpdate {
            (&upd, 2, 0x20)
        } else {
            (&upd[..1], 1, 0x10)
        };
        let core_ok = self.ampere_evo_kick(bar0, cs, 0x68_0000, false, words);
        // SAFETY: called at Evo gate milestones; flushes the initialized klog ring to the Evo dump file
        unsafe { klog::flush_to_evo_file() };
        if core_ok {
            if let Some(inst) = win {
                self.ampere_evo_kick(
                    bar0,
                    ws | u64::from(inst),
                    0x69_0000 + inst * 0x1000,
                    true,
                    words,
                );
                // SAFETY: called at Evo gate milestones; flushes the initialized klog ring to the Evo dump file
                unsafe { klog::flush_to_evo_file() };
            }
        }
        evo_kick_end();
        self.ampere_evo_head_readback(bar0, client, 1);
        // SAFETY: called at Evo gate milestones; flushes the initialized klog ring to the Evo dump file
        unsafe { klog::flush_to_evo_file() };
    }

    /// Output topology of a connected display: DFP info, connector data, and active display per head.
    /// SOR ownership is logged by the read-only `SPECIFIC_OR_GET_INFO` probe; do not call
    /// `DFP_ASSIGN_SOR` from this diagnostic path because it changes RM output ownership.
    #[inline(never)]
    fn ampere_log_output(&mut self, bar0: &mut MappedBar0, client: u32, disp: u32, bit: u32) {
        let rd = |b: &[u8], o: usize| {
            u64::from(u32::from_le_bytes([b[o], b[o + 1], b[o + 2], b[o + 3]]))
        };
        let mut di = [0u8; 16];
        di[4..8].copy_from_slice(&(1u32 << bit).to_le_bytes());
        let r = self.ampere_rm_ctrl_r570(bar0, client, disp, 0x73_1140, &mut di);
        klog::record(
            b"AmpOutDfp",
            r.as_ref().copied().unwrap_or(0xe000_0000) as u64,
            rd(&di, 8),
            rd(&di, 12),
            0,
        );
        let mut cd = [0u8; 72];
        cd[4..8].copy_from_slice(&(1u32 << bit).to_le_bytes());
        let r = self.ampere_rm_ctrl_r570(bar0, client, disp, 0x73_0250, &mut cd);
        klog::record(
            b"AmpOutCon",
            r.as_ref().copied().unwrap_or(0xe000_0000) as u64,
            rd(&cd, 16),
            rd(&cd, 20) << 32 | rd(&cd, 24),
            rd(&cd, 28),
        );
        use nv_win_core::gpu::display::head_readback as hr;
        let mut head = 0u32;
        while head < 4 {
            let mut ga = [0u8; hr::SYSTEM_GET_ACTIVE_SIZE];
            let req = hr::SystemGetActiveReq {
                subdevice: 0,
                head,
                flags: 0,
            };
            let encoded = hr::encode_system_get_active(&req, &mut ga);
            let r = if encoded == Some(hr::SYSTEM_GET_ACTIVE_SIZE) {
                self.ampere_rm_ctrl_r570(
                    bar0,
                    client,
                    disp,
                    hr::NV0073_CTRL_CMD_SYSTEM_GET_ACTIVE,
                    &mut ga,
                )
            } else {
                Err(nv_win_abi::NvStatus::INVALID_ARGUMENT)
            };
            klog::record(
                b"AmpOutAct",
                u64::from(head),
                r.as_ref().copied().unwrap_or(0xe000_0000) as u64,
                rd(&ga, 12),
                0,
            );
            head += 1;
        }
    }

    /// Reads the EDID of display `bit` (`NV0073_CTRL_CMD_SPECIFIC_GET_EDID_V2`, 2064-byte params built in place in
    /// `wire_buf`, reply read from `scratch`) and logs size, vendor/product, first detailed timing and 128 raw bytes.
    #[inline(never)]
    fn ampere_log_edid(&mut self, bar0: &mut MappedBar0, client: u32, disp: u32, bit: u32) {
        const PARAMS: usize = 16 + 2048;
        self.wire_buf[..0x18 + PARAMS].fill(0);
        self.wire_buf[0..4].copy_from_slice(&client.to_le_bytes());
        self.wire_buf[4..8].copy_from_slice(&disp.to_le_bytes());
        self.wire_buf[8..12].copy_from_slice(&0x73_0245u32.to_le_bytes());
        self.wire_buf[16..20].copy_from_slice(&(PARAMS as u32).to_le_bytes());
        self.wire_buf[0x18 + 4..0x18 + 8].copy_from_slice(&(1u32 << bit).to_le_bytes());
        let r = self.ampere_rpc_r570(bar0, FN_GSP_RM_CONTROL, 0x18 + PARAMS, 3_000_000);
        let o = nv_win_core::gpu::ga10x_r570::ELEM_HDR_BYTES
            + nv_win_core::gpu::ga10x_r570::RPC_HDR_BYTES;
        let st = u32::from_le_bytes(self.scratch[o + 12..o + 16].try_into().unwrap_or([0; 4]));
        let sz = u32::from_le_bytes(
            self.scratch[o + 0x18 + 8..o + 0x18 + 12]
                .try_into()
                .unwrap_or([0; 4]),
        );
        klog::record(
            b"AmpEdid",
            u64::from(bit),
            r.as_ref().copied().unwrap_or(0xe000_0000) as u64,
            u64::from(st),
            u64::from(sz),
        );
        if r.is_err() || st != 0 || sz < 128 {
            return;
        }
        let e = o + 0x18 + 16;
        if !self.edid_valid {
            // Widen the GSP cache to the retained extent (3 blocks / 384 B):
            // copy only bytes actually returned by the RPC (sz), validate the
            // whole buffer through the core helper, and fail closed (no
            // published bytes) on any checksum/truncation/over-cap error.
            let copy_len = (sz as usize).min(self.edid.len());
            let mut candidate = [0u8; crate::display_state::RETAINED_EDID_BYTES];
            let valid = match (
                e.checked_add(copy_len),
                self.scratch.get(e..e.saturating_add(copy_len)),
            ) {
                (Some(end), Some(src)) if end <= self.scratch.len() => {
                    nv_win_core::gpu::display::edid::copy_validated_edid(src, &mut candidate)
                        .is_ok()
                }
                _ => false,
            };
            let sum = candidate[..128.min(copy_len)]
                .iter()
                .fold(0u8, |a, &b| a.wrapping_add(b));
            if valid {
                self.edid = candidate;
            }
            self.edid_valid = valid;
            klog::record(b"AmpEdOk", u64::from(self.edid_valid), u64::from(sum), 0, 0);
        }
        let mut i = 0usize;
        while i < 128 {
            let a = u64::from_le_bytes(self.scratch[e + i..e + i + 8].try_into().unwrap_or([0; 8]));
            let b = u64::from_le_bytes(
                self.scratch[e + i + 8..e + i + 16]
                    .try_into()
                    .unwrap_or([0; 8]),
            );
            klog::record_u64x2(b"AmpEdRaw", a, b);
            i += 16;
        }
    }

    /// First display look through GSP-RM (nouveau `r535_disp_oneinit` order): client / device / subdevice /
    /// `NV04_DISPLAY_COMMON`, then supported-display mask, head count and per-display connect state.
    #[inline(never)]
    fn ampere_display_probe(&mut self, bar0: &mut MappedBar0, present_gate: &PresentGate) {
        let gate = evo_gate();
        match gate5_deny_dispatch(present_gate) {
            Gate5Disposition::Disabled => {}
            Gate5Disposition::Denied { stage, permit } => {
                let stage_code = match stage {
                    Gate5Selector::Disabled => 0,
                    Gate5Selector::RmOnly => 1,
                    Gate5Selector::FullModeset => 2,
                };
                let reason_code = match permit {
                    GateDecision::Allow => 0,
                    GateDecision::Deny(nv_win_core::hw_gate::DenyReason::NoOptIn) => 1,
                    GateDecision::Deny(nv_win_core::hw_gate::DenyReason::NeedAckCrash) => 2,
                    GateDecision::Deny(nv_win_core::hw_gate::DenyReason::OutOfOrder) => 3,
                    GateDecision::Deny(nv_win_core::hw_gate::DenyReason::CounterSaturated) => 4,
                };
                klog::record(b"G5Deny", stage_code, reason_code, 0, 0);
                // K8 hard mask: a presented G5 stage file denies the whole
                // probe — no legacy selector path runs alongside it.
                return;
            }
        }
        let action = action_for_gate(gate);
        // Probe (gate 1) is read-only end to end: ampere_evo_gates returns
        // before any channel allocation at gate < 2, and the diagnostic
        // setup below is the same RM query path selector 0 always runs.
        // It therefore needs no mutation permit; AllocateChannels/NopKick/
        // LegacyBareUpdate stay experimental and permit-dominated.
        let experimental = matches!(
            action,
            EvoGateAction::AllocateChannels
                | EvoGateAction::NopKick
                | EvoGateAction::LegacyBareUpdate
        );
        // hw_gate is consulted before the first selector-controlled RM object,
        // channel allocation, pushbuffer submission, or EVO UPDATE. It is
        // deny-by-default until persisted opt-in/lock/counter state is wired.
        let mutation_allowed = experimental && evo_mutation_permit(gate);
        if experimental && !mutation_allowed {
            // Do not continue into the diagnostic setup below: it allocates
            // RM objects as well as querying them. Ordinary selector 0
            // discovery remains unchanged; selector-controlled paths fail
            // closed before their first RM allocation.
            klog::record(b"EvoSafe", 1, u64::from(gate), 0, 0);
            return;
        }
        let (ic, isub) = (self.static_info.internal_client, self.internal_subdevice);
        if mutation_allowed
            && matches!(
                action,
                EvoGateAction::AllocateChannels
                    | EvoGateAction::NopKick
                    | EvoGateAction::LegacyBareUpdate
            )
        {
            self.ampere_display_instance_memory_setup(bar0, ic, isub);
        } else {
            // b=1 marks the skipped sentinel (setup path records b=0 with
            // a=status): u64::MAX low32 (0xffffffff) is otherwise ambiguous
            // with an RM failure status in the 8-digit klog rendering.
            klog::record(b"AmpDspIns", u64::MAX, 1, 0, 0);
        }
        // R570 `NV2080_CTRL_INTERNAL_DISPLAY_GET_STATIC_INFO_PARAMS` (nouveau r570/nvrm/disp.h): feHwSysCap +0,
        // windowPresentMask +4, bFbRemapperEnabled +8, numHeads +12, i2cPort +16, internalDispActiveMask +20,
        // embeddedDisplayPortMask +24, bExternalMux +28, bInternalMux +29, numDispChannels +32 = 36 bytes.
        let mut si = [0u8; 36];
        let r = self.ampere_rm_ctrl_r570(bar0, ic, isub, 0x2080_0a01, &mut si);
        klog::record(
            b"AmpDspSti",
            r.as_ref().copied().unwrap_or(0xe000_0000) as u64,
            u64::from(u32::from_le_bytes([si[4], si[5], si[6], si[7]])),
            u64::from(u32::from_le_bytes([si[12], si[13], si[14], si[15]])),
            0,
        );
        const CLIENT: u32 = 0xc1d0_0001;
        const DEVICE: u32 = 0xde1d_0000;
        const SUBDEV: u32 = 0x5d1d_0000;
        const DISP: u32 = 0x0073_0000;
        let mut cp = [0u8; 104];
        cp[0..4].copy_from_slice(&CLIENT.to_le_bytes());
        cp[4..8].copy_from_slice(&u32::MAX.to_le_bytes());
        let r = self.ampere_rm_alloc_r570(bar0, [CLIENT, CLIENT, CLIENT, 0x0], &cp);
        klog::record(
            b"AmpDspCli",
            r.as_ref().copied().unwrap_or(0xe000_0000) as u64,
            0,
            0,
            0,
        );
        if r != Ok(0) {
            return;
        }
        self.disp_client = CLIENT;
        let mut dp = [0u8; 56];
        dp[4..8].copy_from_slice(&CLIENT.to_le_bytes()); // hClientShare
        let r = self.ampere_rm_alloc_r570(bar0, [CLIENT, CLIENT, DEVICE, 0x80], &dp);
        klog::record(
            b"AmpDspDev",
            r.as_ref().copied().unwrap_or(0xe000_0000) as u64,
            0,
            0,
            0,
        );
        if r != Ok(0) {
            return;
        }
        let r = self.ampere_rm_alloc_r570(bar0, [CLIENT, DEVICE, SUBDEV, 0x2080], &[0u8; 4]);
        klog::record(
            b"AmpDspSub",
            r.as_ref().copied().unwrap_or(0xe000_0000) as u64,
            0,
            0,
            0,
        );
        if r != Ok(0) {
            return;
        }
        let r = self.ampere_rm_alloc_r570(bar0, [CLIENT, DEVICE, DISP, 0x73], &[]);
        klog::record(
            b"AmpDspObj",
            r.as_ref().copied().unwrap_or(0xe000_0000) as u64,
            0,
            0,
            0,
        );
        if r != Ok(0) {
            return;
        }
        // Run #81: allocate the core channel right after the display common object, as in run #44 (before the
        // DP/connect/EDID/output queries below, which may change what GSP-RM display init waits on).
        let rd = |b: &[u8], o: usize| u32::from_le_bytes([b[o], b[o + 1], b[o + 2], b[o + 3]]);
        let (win_mask, nheads, nchan) = (rd(&si, 4), rd(&si, 12), rd(&si, 32));
        klog::record(
            b"EvoGate",
            u64::from(gate),
            u64::from(win_mask),
            u64::from(nheads),
            u64::from(nchan),
        );
        match action {
            EvoGateAction::Probe
            | EvoGateAction::AllocateChannels
            | EvoGateAction::NopKick
            | EvoGateAction::LegacyBareUpdate => {
                self.ampere_evo_gates(bar0, CLIENT, DEVICE, ic, isub, gate, win_mask, nheads);
            }
            EvoGateAction::DpTrainingDenied => {
                // Gate 4a selector is deliberately deny-only pending an audited AUX-only executor.
                // This branch is before channel allocation and has no EVO method or RM write path.
                klog::record(b"Evo4a", 1, 0, 0, 0);
            }
            EvoGateAction::Off | EvoGateAction::Unsupported => {
                if gate != 0 {
                    klog::record(b"EvoGate", u64::from(gate), u64::MAX, 0, 0);
                }
            }
            EvoGateAction::LegacyExperimentDenied => {
                klog::record(b"EvoGate", u64::from(gate), u64::MAX, 0, 0);
            }
        }
        // DP capability lookup needs the SOR index returned by OR_GET_INFO. This path does not
        // assign a SOR, so defer DP_GET_CAPS until the read-only OR result is wired through here.
        let mut hm = [0u8; 8];
        let r = self.ampere_rm_ctrl_r570(bar0, CLIENT, DISP, 0x730287, &mut hm);
        klog::record(
            b"AmpDspHm",
            r.as_ref().copied().unwrap_or(0xe000_0000) as u64,
            u64::from(u32::from_le_bytes([hm[4], hm[5], hm[6], hm[7]])),
            0,
            0,
        );
        // GET_SUPPORTED {subDeviceInstance, displayMask, displayMaskDDC}
        let mut sp = [0u8; 12];
        let r = self.ampere_rm_ctrl_r570(bar0, CLIENT, DISP, 0x730107, &mut sp);
        let mask = u32::from_le_bytes([sp[4], sp[5], sp[6], sp[7]]);
        klog::record(
            b"AmpDspSup",
            r.as_ref().copied().unwrap_or(0xe000_0000) as u64,
            u64::from(mask),
            u64::from(u32::from_le_bytes([sp[8], sp[9], sp[10], sp[11]])),
            0,
        );
        let mut hp = [0u8; 12];
        let r = self.ampere_rm_ctrl_r570(bar0, CLIENT, DISP, 0x730102, &mut hp);
        klog::record(
            b"AmpDspHds",
            r.as_ref().copied().unwrap_or(0xe000_0000) as u64,
            u64::from(u32::from_le_bytes([hp[8], hp[9], hp[10], hp[11]])),
            0,
            0,
        );
        // GET_CONNECT_STATE {subDeviceInstance, flags, displayMask, retryTimeMs}, one display at a time.
        let mut bit = 0u32;
        let mut connected = 0u32;
        while bit < 32 {
            if mask & (1 << bit) != 0 {
                let mut cs = [0u8; 16];
                // METHOD_CACHED | DDC_DISABLE | LOAD_DISABLE: avoid DDC and connector load-detect
                // activity in the gate-1 diagnostic path.
                cs[4..8].copy_from_slice(
                    &nv_win_core::gpu::display::head_readback::CONNECT_STATE_FLAGS_CACHED_NO_DDC
                        .to_le_bytes(),
                );
                cs[8..12].copy_from_slice(&(1u32 << bit).to_le_bytes());
                let r = self.ampere_rm_ctrl_r570(bar0, CLIENT, DISP, 0x730108, &mut cs);
                let out = u32::from_le_bytes([cs[8], cs[9], cs[10], cs[11]]);
                klog::record(
                    b"AmpDspCon",
                    u64::from(bit),
                    r.as_ref().copied().unwrap_or(0xe000_0000) as u64,
                    u64::from(out),
                    0,
                );
                connected |= out;
                if out != 0 {
                    self.ampere_log_edid(bar0, CLIENT, DISP, bit);
                    self.ampere_log_output(bar0, CLIENT, DISP, bit);
                }
            }
            bit += 1;
        }
        klog::record(b"AmpDspAll", u64::from(connected), 0, 0, 0);
        // Retention seat: flush the full probe snapshot to the durable evo
        // file before post-enable DWM traffic wraps the small main ring
        // (2026-12-11 exception run: readbacks evicted before collection).
        // Bound (K6): one synchronous <=16 KiB ZwWriteFile at PASSIVE_LEVEL,
        // once per StartDevice, failure ignored by flush_to_path — the same
        // unbounded-until-error file IO class as the multi-MB firmware loads
        // above; it adds no new blocking surface to StartDevice.
        // SAFETY: called at StartDevice completion milestones; PASSIVE_LEVEL
        unsafe { klog::flush_to_evo_file() };
    }

    /// Stateful display initialization for gate 2 and above. Public `ctrl2080internal.h` documents
    /// `0x20800a49` as writing instance-memory information to display hardware registers; gate 1 must not call it.
    #[inline(never)]
    fn ampere_display_instance_memory_setup(
        &mut self,
        bar0: &mut MappedBar0,
        internal_client: u32,
        internal_subdevice: u32,
    ) {
        let mut wi = [0u8; 24];
        wi[0..8].copy_from_slice(&S2_INST_VRAM_BASE.to_le_bytes());
        wi[8..16].copy_from_slice(&S2_INST_VRAM_SIZE.to_le_bytes());
        wi[16..20].copy_from_slice(&2u32.to_le_bytes()); // ADDR_FBMEM
        wi[20..24].copy_from_slice(&2u32.to_le_bytes()); // NV_MEMORY_WRITECOMBINED
        let r = self.ampere_rm_ctrl_r570(
            bar0,
            internal_client,
            internal_subdevice,
            0x2080_0a49,
            &mut wi,
        );
        klog::record(
            b"AmpDspIns",
            r.as_ref().copied().unwrap_or(0xe000_0000) as u64,
            0,
            0,
            0,
        );
    }

    /// Frees the display RM client (`RPC FREE`, `rpc_free_v03_00 {hRoot, hObjectParent=0, hObjectOld, status}`, nouveau
    /// `r535_gsp_rpc_rm_free`): RM tears down every object under it, including the core/window display channels. Without
    /// this the display engine keeps the channels across a GSP restart and the next boot's core channel alloc times out
    /// (NV_ERR_TIMEOUT 0x65 after ~4 s, runs #78-#82).
    #[inline(never)]
    fn ampere_free_display_client(&mut self, bar0: &mut MappedBar0) {
        let c = self.disp_client;
        if c == 0 {
            return;
        }
        self.disp_client = 0;
        self.wire_buf[..16].fill(0);
        self.wire_buf[0..4].copy_from_slice(&c.to_le_bytes());
        self.wire_buf[8..12].copy_from_slice(&c.to_le_bytes());
        let r = self.ampere_rpc_r570(bar0, FN_FREE, 16, 3_000_000);
        klog::record(
            b"AmpFreeCli",
            r.as_ref().copied().unwrap_or(0) as u64,
            r.err().map_or(0, |e| u64::from(e.0)),
            0,
            0,
        );
    }

    /// Driver unload for a running R570 GSP-RM: `UNLOADING_GUEST_DRIVER` (nouveau `r535_gsp_fini`, non-suspend), then
    /// wait for GSP MAILBOX0 == 0x8000_0000 (2 s). DMA stays pinned unless the GSP confirmed it stopped using it.
    /// Booter Unload / FWSEC-SB (WPR2 teardown) are not done yet; WPR2 state is logged.
    #[inline(never)]
    pub(crate) fn ampere_unload_r570(&mut self, bar0: &mut MappedBar0) {
        if bar0.read32(0) == u32::MAX {
            klog::record(b"AmpUnlDead", 0, 0, 0, 0);
            return;
        }
        self.ampere_free_display_client(bar0);
        // rpc_unloading_guest_driver_v1F_07 {bInPMTransition=0, bGc6Entering=0, newLevel=0}.
        self.wire_buf[..8].fill(0);
        let rc = self.ampere_rpc_r570(bar0, FN_UNLOADING_GUEST_DRIVER, 8, 3_000_000);
        klog::record(
            b"AmpUnlRpc",
            rc.as_ref().copied().unwrap_or(0) as u64,
            rc.err().map_or(0, |e| u64::from(e.0)),
            0,
            0,
        );
        let dl = now_us().saturating_add(2_000_000);
        let mut mb0 = bar0.read32(0x110040);
        while mb0 != 0x8000_0000 && now_us() < dl {
            sleep_us(1_000);
            mb0 = bar0.read32(0x110040);
        }
        klog::record(
            b"AmpUnlMb",
            u64::from(mb0),
            u64::from(bar0.read32(NV_PGSP_RISCV_CPUCTL)),
            u64::from(bar0.read32(NV_PFB_PRI_MMU_WPR2_ADDR_LO)),
            u64::from(bar0.read32(NV_PFB_PRI_MMU_WPR2_ADDR_HI)),
        );
        if mb0 != 0x8000_0000 {
            return; // GSP still running: keep every buffer pinned.
        }
        klog::record(b"AmpUnlOk", 1, 0, 0, 0);
        // tu102_gsp_fini: FWSEC-SB on the GSP falcon, then Booter Unload on SEC2 (drops WPR2).
        let ok = self.ampere_wpr_teardown(bar0);
        klog::record(
            b"AmpUnlWpr",
            u64::from(ok),
            u64::from(bar0.read32(NV_PFB_PRI_MMU_WPR2_ADDR_LO)),
            u64::from(bar0.read32(NV_PFB_PRI_MMU_WPR2_ADDR_HI)),
            0,
        );
        if ok {
            // GSP is reset and WPR2 is gone: nothing reads the staged buffers any more.
            self.release_dma();
        }
    }

    #[inline(never)]
    fn ampere_wpr_teardown(&mut self, bar0: &mut MappedBar0) -> bool {
        use nv_win_core::gpu::ga10x_boot::{booter_unload, run_fwsec_sb};
        let Ok((sb_dma, sb)) =
            // SAFETY: per stage_fwsec's contract (ga10x_frts); the ROM window and FRTS offset were validated by the caller above
            (unsafe { stage_fwsec(bar0, 0, nv_win_core::gpu::ga10x_fwsec::CMD_SB) })
        else {
            klog::record(b"AmpUnlSb", 1, 0, 0, 0);
            return false;
        };
        let r = run_fwsec_sb(bar0, &sb, POLL_LIMIT);
        klog::record(
            b"AmpUnlSb",
            0,
            r.err().map_or(0, |e| boot_err_code(&e)),
            0,
            0,
        );
        drop(sb_dma);
        if r.is_err() {
            return false;
        }
        // SAFETY: per the load_driver_store_* contract (firmware.rs): returns the driver-store image or None; presence is checked by the caller match
        let Ok(buf) = (unsafe { load_driver_store_named(b"booter_unload_ga10x.bin") }) else {
            klog::record(b"AmpUnlBu", 1, 0, 0, 0);
            return false;
        };
        let Ok(booter) = ga10x_booter::parse(buf.as_slice()) else {
            klog::record(b"AmpUnlBu", 2, 0, 0, 0);
            return false;
        };
        if let Some(mut d) = self.hs_booter_dma.take() {
            d.free();
        }
        if self
            .ampere_stage_booter(bar0, &booter, buf.as_slice())
            .is_err()
        {
            klog::record(b"AmpUnlBu", 3, 0, 0, 0);
            return false;
        }
        let Some(pa) = self.hs_booter_dma.as_ref().map(|d| d.phys_addr()) else {
            return false;
        };
        let staged = StagedUcode {
            ucode: booter.hs_ucode(),
            phys: pa,
        };
        let r = booter_unload(bar0, &staged, POLL_LIMIT);
        klog::record(
            b"AmpUnlBu",
            0,
            r.err().map_or(0, |e| boot_err_code(&e)),
            0,
            0,
        );
        r.is_ok()
    }

    /// Sends one R570 RPC (`payload_len` bytes already in `wire_buf`), rings the doorbell and waits for the reply with
    /// the same function id (other messages are consumed and dropped). The reply payload is left at
    /// `scratch[ELEM_HDR_BYTES + RPC_HDR_BYTES..]`; returns its length.
    #[inline(never)]
    fn ampere_rpc_r570(
        &mut self,
        bar0: &mut MappedBar0,
        function: u32,
        payload_len: usize,
        timeout_us: u64,
    ) -> Result<usize, NvStatus> {
        use nv_win_core::gpu::ga10x_r570 as r;
        self.ampere_push_r570(function, payload_len)
            .map_err(|_| NvStatus::INSUFFICIENT_RESOURCES)?;
        bar0.write32(NV_PGSP_QUEUE_HEAD_0, 0);
        let deadline = now_us().saturating_add(timeout_us);
        let cnt = self.queues.count;
        while now_us() < deadline {
            let Some(shm) = self.shm_dma.as_ref() else {
                return Err(NvStatus::INSUFFICIENT_RESOURCES);
            };
            // SAFETY: shm is the live shm_dma allocation (Some-checked immediately above); offsets are queue-layout constants within the allocation
            let wptr = unsafe {
                ptr::read_volatile(
                    shm.as_ptr()
                        .add(self.queues.msgq as usize + 0x10)
                        .cast::<u32>(),
                )
            };
            let rptr = self.msgq_read_ptr;
            if wptr >= cnt || rptr == wptr {
                sleep_us(500);
                continue;
            }
            let mut i = 0usize;
            let base = self.queues.msgq as usize + r::PAGE + rptr as usize * r::PAGE;
            // SAFETY: shm is the live shm_dma allocation (Some-checked immediately above); offset is queue-layout math bounded within the allocation
            let src = unsafe { shm.as_ptr().add(base) };
            while i < r::PAGE {
                // SAFETY: base is the live DMA allocation (shm/scratch source); offsets are bounded by the loop count computed above (<= allocation size)
                self.scratch[i] = unsafe { ptr::read_volatile(src.add(i)) };
                i += 1;
            }
            let Some(h) = r::parse_msg_element(&self.scratch[..r::PAGE]) else {
                self.msgq_read_ptr = wptr;
                continue;
            };
            let pages = h.elem_count.max(1).min(cnt);
            let mut p = 1u32;
            while p < pages && ((p as usize) + 1) * r::PAGE <= self.scratch.len() {
                let o = self.queues.msgq as usize + r::PAGE + ((rptr + p) % cnt) as usize * r::PAGE;
                // SAFETY: shm is the live shm_dma allocation (Some-checked immediately above); offset is queue-layout math bounded within the allocation
                let s = unsafe { shm.as_ptr().add(o) };
                let mut j = 0usize;
                while j < r::PAGE {
                    self.scratch[p as usize * r::PAGE + j] =
                        // SAFETY: s points into the live shm allocation at a queue-layout offset; j is bounded by the message-length loop above
                        unsafe { ptr::read_volatile(s.add(j)) };
                    j += 1;
                }
                p += 1;
            }
            let next = (rptr + pages) % cnt;
            self.msgq_read_ptr = next;
            let rp_off = self.queues.cmdq + 0x20;
            self.shm_wr32(rp_off, next);
            if h.function == function {
                klog::record(
                    b"AmpRpcRsp",
                    u64::from(h.function),
                    u64::from(h.rpc_result),
                    u64::from(h.rpc_len),
                    0,
                );
                if h.rpc_result != 0 {
                    return Err(NvStatus(h.rpc_result));
                }
                return Ok((h.rpc_len as usize).saturating_sub(r::RPC_HDR_BYTES));
            }
        }
        Err(NvStatus::TIMEOUT)
    }

    /// Logs the identity fields of the `GspStaticConfigInfo` reply (nouveau r570 layout, offsets measured with gcc).
    #[inline(never)]
    fn ampere_log_static_info(&mut self, plen: usize) {
        use nv_win_core::gpu::ga10x_r570 as r;
        let o = r::ELEM_HDR_BYTES + r::RPC_HDR_BYTES;
        let rd32 = |off: usize| -> u64 {
            let a = o + off;
            if a + 4 > self.scratch.len() {
                return 0;
            }
            u64::from(u32::from_le_bytes([
                self.scratch[a],
                self.scratch[a + 1],
                self.scratch[a + 2],
                self.scratch[a + 3],
            ]))
        };
        let (ic, id, isub) = (rd32(1600) as u32, rd32(1604) as u32, rd32(1608) as u32);
        self.static_info.internal_client = ic;
        self.static_info.internal_device = id;
        self.internal_subdevice = isub;
        klog::record(b"AmpStLen", plen as u64, 1656, 0, 0);
        klog::record(b"AmpStHnd", rd32(1600), rd32(1604), rd32(1608), 0);
        klog::record(
            b"AmpStBar",
            rd32(1536) | rd32(1540) << 32,
            rd32(1544) | rd32(1548) << 32,
            0,
            0,
        );
        klog::record(b"AmpStFb", rd32(1224) | rd32(1228) << 32, 0, 0, 0);
        klog::record(
            b"AmpStName",
            rd32(1260) | rd32(1264) << 32,
            rd32(1268) | rd32(1272) << 32,
            rd32(1276) | rd32(1280) << 32,
            0,
        );
    }
    /// Diagnostic: logs `len` bytes of `scratch[off..]` as 16-byte klog records (little-endian u64 pairs).
    #[inline(never)]
    fn ampere_dump_scratch(&self, tag: &[u8], off: usize, len: usize) {
        let mut o = off;
        let end = (off + len).min(self.scratch.len().saturating_sub(16));
        while o < end {
            let mut a = [0u8; 8];
            let mut b = [0u8; 8];
            a.copy_from_slice(&self.scratch[o..o + 8]);
            b.copy_from_slice(&self.scratch[o + 8..o + 16]);
            klog::record_u64x2(tag, u64::from_le_bytes(a), u64::from_le_bytes(b));
            o += 16;
        }
    }
}

/// Display instance-memory carve, single cited source (P3):
/// base/size as programmed by
/// `ampere_display_instance_memory_setup`; origin per core
/// `ReserveKind::InstVram` (OGKM
/// `generated/g_disp_inst_mem_nvoc.h` allocation base/size +
/// setter, via public ctrl2080internal.h control 0x20800a49).
const S2_INST_VRAM_BASE: u64 = 0x0200_0000;
const S2_INST_VRAM_SIZE: u64 = 0x1_0000;

/// S2 registration request (plan s10.2): one scanout buffer to
/// register once the per-stage steps land. `alloc` is the
/// caller-carried handle retained for the step-4 shell's
/// fallback identity only — step 4 validates the step-1 bound
/// slot alloc (authoritative); `geometry` feeds step-1.
pub struct S2RegisterRequest {
    pub slot: usize,
    pub alloc: nv_win_core::gpu::vram_vaspace_model::ScanoutAlloc,
    pub phys_base: u64,
    pub backing_va: u64,
    pub geometry: Option<nv_win_core::gpu::vram_vaspace_model::ScanoutGeometry>,
    /// Caller-supplied fixed reservations (kind, base, size):
    /// WPR/GFW/display-carve ranges sourced from GSP boot
    /// results by the display bring-up caller — never guessed
    /// (P1). Applied before alloc; handles released on undo.
    pub caller_reserves: [(nv_win_core::gpu::vram_vaspace_model::ReserveKind, u64, u64); 4],
    pub caller_reserve_count: usize,
    /// Completeness attestation: the caller asserts the list
    /// covers every required kind {Wpr, Gfw, DisplayCarve} or
    /// that a kind is not present on this arch. False refuses.
    pub caller_reserves_complete: bool,
}

impl GspRuntimeSession {
    /// S2 registration executor (plan s10.2): permit-first,
    /// step 1 real alloc/bind/store (cited reserves + caller
    /// attestation gate), steps 2–3 deny-stubbed fail-closed,
    /// step 4 non-mutating validation shell and step 5 real
    /// chain registration (step 4 consumes the step-1 bound
    /// slot alloc). Downstream failure after step-1 success
    /// runs the step-1 undo ladder. Return 0 means step 1
    /// bound a slot, both shells passed, and step 5 registered
    /// + marked the buffer resident in the flip chain — still
    /// nothing GMMU-mapped or ctxdma-bound, and unreachable
    /// today because steps 2–3 deny fail-closed.
    ///
    /// Lock/IRQL: PASSIVE_LEVEL; the caller does NOT hold the
    /// adapter `state_lock` across the executor. The PASSIVE notifier
    /// bind/map helper takes the lock only for its bounded publish
    /// slices (mapping stays outside the lock, plan s11.4/§11.5), and
    /// step 5's chain bookkeeping takes a brief lock hold. Gate
    /// fields are read under the caller's serialization before
    /// dispatch. Returns 0 = all steps passed, 2 = deny/reject.
    pub(super) fn ampere_s2_register_scanout(
        &mut self,
        gate: &PresentGate,
        state: &mut crate::vblank_chain::VblankChainState,
        lock: &crate::sync::SpinLock,
        cap: &mut dyn nv_win_core::gpu::display::scanout_register_model::S2StepIo,
        request: &S2RegisterRequest,
    ) -> u64 {
        if gate.consult_gate6(nv_win_core::hw_gate::Gate6Stage::StaticScanout)
            != nv_win_core::hw_gate::GateDecision::Allow
        {
            return 2;
        }
        let code = self.ampere_s2_step1_alloc_pin(state, request);
        if code != 0 {
            return code;
        }
        let code = self.ampere_s2_step2_gmmu_map(cap, request);
        if code != 0 {
            crate::vblank_chain::note_s2_refusal(state);
            self.ampere_s2_step1_undo(cap, state, request.slot);
            return code;
        }
        let code = self.ampere_s2_step3_ctxdma_bind(cap, request);
        if code != 0 {
            crate::vblank_chain::note_s2_refusal(state);
            self.ampere_s2_step1_undo(cap, state, request.slot);
            return code;
        }
        let code = self.ampere_s2_step4_plan_shell(request);
        if code != 0 {
            self.ampere_s2_step1_undo(cap, state, request.slot);
            return code;
        }
        let mut code = {
            // SAFETY: state_lock was initialized at AddDevice before
            // first use; acquisition raises IRQL to DISPATCH_LEVEL and
            // step 5 performs bounded chain bookkeeping/publishes only.
            let _guard = unsafe { lock.lock_raise_to_dpc() };
            self.ampere_s2_step5_register(state, request)
        };
        // S1b notifier binding seat (FLIP-4): after steps 2-3 and
        // registration succeed, bind the core UPDATE record from the
        // executor-stored slot coordinates (core_sync/core_record, never
        // a caller-echo PA), refresh the sampler, then mark registration
        // ready (F4b order: bind -> sampler -> ready). Refuses fail-closed
        // when the coordinates are absent; deny-first today (zero live
        // callers, steps 2-3 deny, StaticScanout denies).
        if code == 0 {
            let (core_sync, core_record) =
                match self.s2_slots.get(request.slot).and_then(|s| s.as_ref()) {
                    Some(slot) => (slot.core_sync, slot.core_record),
                    None => (None, None),
                };
            code = crate::dxgk::notifier_bind::bind_notifier_for_registration(
                state,
                lock,
                core_sync,
                core_record,
            );
            if code != 0 {
                // SAFETY: state_lock was initialized at AddDevice before
                // first use; acquisition raises IRQL to DISPATCH_LEVEL
                // and the rollback unregister is bounded chain state.
                let _guard = unsafe { lock.lock_raise_to_dpc() };
                let _ = crate::vblank_chain::unregister_buffer(state, request.slot);
            }
        }
        if code != 0 {
            self.ampere_s2_step1_undo(cap, state, request.slot);
        }
        code
    }

    /// Step 1 (alloc/pin): occupied guard, pure geometry/layout
    /// validation, then planner ensure (cited reserves into the
    /// session planner), pinned alloc + scanout bind + slot
    /// store. Every failure path refuses (2) with no slot stored;
    /// a bind failure frees the just-allocated tile first.
    fn ampere_s2_step1_alloc_pin(
        &mut self,
        state: &crate::vblank_chain::VblankChainState,
        request: &S2RegisterRequest,
    ) -> u64 {
        if request.slot >= 4 || self.s2_slots[request.slot].is_some() {
            return 2;
        }
        let Some(geometry) = request.geometry else {
            return 2;
        };
        if geometry.bytes_per_pixel != 4
            || geometry.layout != nv_win_core::gpu::vram_vaspace_model::ScanoutLayout::Pitch
        {
            return 2;
        }
        let (w, h) = match (
            u16::try_from(geometry.width),
            u16::try_from(geometry.height),
        ) {
            (Ok(w), Ok(h)) => (w, h),
            _ => return 2,
        };
        let Ok(frame) = nv_win_core::gpu::vram_vaspace_model::scanout_frame_bytes(geometry) else {
            return 2;
        };
        let Some(size) = frame.checked_add(4095).map(|v| v & !4095u64) else {
            return 2;
        };
        if nv_win_core::gpu::display::scanout_backing::validate_scanout_layout(
            geometry.pitch_bytes,
            w,
            h,
            size,
        )
        .is_err()
        {
            return 2;
        }
        // P1 completeness gate BEFORE planner creation (F-A11):
        // the caller attests its reserve list covers {WPR, GFW,
        // display carve} (or a kind is absent on this arch).
        if !request.caller_reserves_complete || request.caller_reserve_count > 4 {
            crate::vblank_chain::note_s2_refusal(state);
            return 2;
        }
        // F-A10 session-global caller set: once live, every
        // request must match it exactly (count + specs).
        if self.s2_caller_live
            && (request.caller_reserve_count != self.s2_caller_count
                || request.caller_reserves[..request.caller_reserve_count]
                    != self.s2_caller_specs[..self.s2_caller_count])
        {
            crate::vblank_chain::note_s2_refusal(state);
            return 2;
        }
        if !self.ampere_s2_ensure_planner(request) {
            return 2;
        }
        let Some(arch) = self.ampere_s2_scanout_arch() else {
            return 2;
        };
        // Placement (fail-closed default): VramInvisible first —
        // the display engine fetches scanout via the EVO path and
        // no CPU write to the surface is assumed (present writes
        // go CE-DMA/GSP, never BAR1 CPU writes).
        let Some(planner) = self.s2_planner.as_mut() else {
            return 2;
        };
        let kind = if planner
            .segment_size(nv_win_core::gpu::vram_vaspace_model::PhysicalSegmentKind::VramInvisible)
            > 0
        {
            nv_win_core::gpu::vram_vaspace_model::PhysicalSegmentKind::VramInvisible
        } else {
            nv_win_core::gpu::vram_vaspace_model::PhysicalSegmentKind::VramVisible
        };
        let Ok(handle) = planner.alloc(
            kind,
            size,
            nv_win_core::gpu::vram_vaspace_model::AllocAlign::Page4k,
            true,
            false,
        ) else {
            return 2;
        };
        let Ok(alloc) =
            nv_win_core::gpu::vram_vaspace_model::ScanoutAlloc::bind(arch, &handle, geometry)
        else {
            let _ = planner.free(handle);
            return 2;
        };
        self.s2_slots[request.slot] = Some(S2SlotState {
            handle,
            alloc,
            steps: None,
            dxgk_handle: None,
            core_sync: None,
            core_record: None,
        });
        0
    }

    /// Session-detected scanout arch for `ScanoutAlloc::bind`:
    /// GA10x sessions bind Ampere, Blackwell1/2 sessions bind
    /// Blackwell; every other family is unsupported fail-closed.
    pub(crate) fn ampere_s2_scanout_arch(
        &self,
    ) -> Option<nv_win_core::gpu::vram_vaspace_model::ScanoutArch> {
        match self.arch_family {
            ArchFamily::Ampere => Some(nv_win_core::gpu::vram_vaspace_model::ScanoutArch::Ampere),
            ArchFamily::Blackwell1 | ArchFamily::Blackwell2 => {
                Some(nv_win_core::gpu::vram_vaspace_model::ScanoutArch::Blackwell)
            }
            _ => None,
        }
    }

    /// Create the session planner once (Orch A ruling (b)): FB
    /// geometry from reported values only (`static_info.fb_length`,
    /// runtime `bar1_size`), minus cited reserves:
    /// - InstVram `[0x0200_0000, +0x1_0000)`: display instance
    ///   memory carve as already programmed by
    ///   `ampere_display_instance_memory_setup`; origin per core
    ///   `ReserveKind::InstVram` (OGKM
    ///   `generated/g_disp_inst_mem_nvoc.h` allocation base/size
    ///   + setter).
    /// - Vga at FB end, per-arch size: Ampere envelope
    ///   `wm::PRAMIN_SIZE` covers both `compute_layout` branches
    ///   (offset fb-VBIOS_WORKSPACE_SIZE with a valid register
    ///   base, else fb-PRAMIN_SIZE; `ga10x_wpr_meta`); Blackwell
    ///   `gsp_boot::GH100_VGA_WORKSPACE_SIZE` (Hopper/Blackwell
    ///   WPR2 initializer, GB202).
    ///
    /// WPR/GFW/display-carve ranges are ACR-reported at runtime
    /// and not parsed by this session yet: they stay
    /// caller-supplied (documented seam), never guessed. Any
    /// failure leaves `s2_planner` None (refuse, retryable).
    fn ampere_s2_ensure_planner(&mut self, request: &S2RegisterRequest) -> bool {
        use nv_win_core::gpu::vram_vaspace_model::{PhysicalMemory, ReserveKind};
        if self.s2_planner.is_some() {
            return true;
        }
        let fb = self.static_info.fb_length;
        let bar1 = self.bar1_size;
        let vga_size = match self.arch_family {
            ArchFamily::Ampere => wm::PRAMIN_SIZE,
            ArchFamily::Blackwell1 | ArchFamily::Blackwell2 => {
                nv_win_core::gpu::gsp_boot::GH100_VGA_WORKSPACE_SIZE
            }
            _ => return false,
        };
        if fb == 0 || bar1 == 0 {
            return false;
        }
        let Some(inst_end) = S2_INST_VRAM_BASE.checked_add(S2_INST_VRAM_SIZE) else {
            return false;
        };
        if fb < inst_end || fb < vga_size {
            return false;
        }
        let Ok(mut planner) = PhysicalMemory::new(0, fb, bar1, 0, 0) else {
            return false;
        };
        let cited: [nv_win_core::gpu::vram_vaspace_model::ReserveSpec; 2] = [
            (ReserveKind::InstVram, S2_INST_VRAM_BASE, S2_INST_VRAM_SIZE),
            (ReserveKind::Vga, fb - vga_size, vga_size),
        ];
        if nv_win_core::gpu::vram_vaspace_model::apply_reserve_set(&mut planner, &cited).is_err() {
            return false;
        }
        // F-A10: caller set is session-global, applied once here
        // (planner lifetime); core rollback leaves no partial state.
        let caller_set = match nv_win_core::gpu::vram_vaspace_model::apply_reserve_set(
            &mut planner,
            &request.caller_reserves[..request.caller_reserve_count],
        ) {
            Ok(set) => set,
            Err(_) => return false,
        };
        self.s2_caller_set = caller_set;
        self.s2_caller_specs = request.caller_reserves;
        self.s2_caller_count = request.caller_reserve_count;
        self.s2_caller_live = true;
        self.s2_planner = Some(planner);
        true
    }

    /// Step-1 undo (ladder): free the failed slot through the M1
    /// execute-then-apply teardown seat (free ctxdma -> leaf-only
    /// unmap -> slot free) and count the unwind only when every
    /// hardware action succeeded. Never evicts; session caller
    /// reserves persist (F-A10) and other slots/planner/arena/
    /// window remain for the session.
    fn ampere_s2_step1_undo(
        &mut self,
        cap: &mut dyn nv_win_core::gpu::display::scanout_register_model::S2StepIo,
        state: &mut crate::vblank_chain::VblankChainState,
        slot: usize,
    ) {
        if super::ampere_s2_teardown::ampere_s2_teardown_slot(self, cap, state, slot) {
            crate::vblank_chain::note_unwind(state);
        }
    }

    /// Step 2 (GMMU map): delegate to ampere_s2_steps impl
    /// (core plan + capability; fail-closed today).
    fn ampere_s2_step2_gmmu_map(
        &mut self,
        cap: &mut dyn nv_win_core::gpu::display::scanout_register_model::S2StepIo,
        request: &S2RegisterRequest,
    ) -> u64 {
        self.ampere_s2_step2_impl(cap, request)
    }

    /// Step 3 (ctxdma bind): delegate to ampere_s2_steps impl
    /// (core plan + capability; fail-closed today).
    fn ampere_s2_step3_ctxdma_bind(
        &mut self,
        cap: &mut dyn nv_win_core::gpu::display::scanout_register_model::S2StepIo,
        request: &S2RegisterRequest,
    ) -> u64 {
        self.ampere_s2_step3_impl(cap, request)
    }

    /// Step 4 shell (non-mutating): core-side backing validation.
    fn ampere_s2_step4_plan_shell(&mut self, request: &S2RegisterRequest) -> u64 {
        // Authoritative alloc = the step-1 bound slot alloc (the
        // caller-carried alloc is never validated here).
        let Some(slot) = self.s2_slots.get(request.slot).and_then(|s| s.as_ref()) else {
            return 2;
        };
        match nv_win_core::gpu::display::scanout_presenter::ScanoutPresenter::plan_registration_backing(
            &slot.alloc,
            request.phys_base,
            request.backing_va,
            nv_win_core::gpu::display::present_model::PresentFormat::B8G8R8A8,
        ) {
            Ok(_) => 0,
            Err(_) => 2,
        }
    }

    /// Step 5 (register + resident, impl/s2-register-seat):
    /// build the presenter backing from the step-1 bound slot
    /// alloc (authoritative; never the caller-carried alloc),
    /// register it in the flip chain, then mark resident. Runs
    /// only after steps 2-3 succeeded — today those deny
    /// fail-closed (capability refused) and the executor's
    /// StaticScanout consult denies, so this step is unreachable
    /// until their per-stage approvals land. Backing identity:
    /// `backing.alloc_id` remains the presenter-issued planner id
    /// (`slot.alloc.id`) and the explicit per-adapter
    /// allocation-identity map binds the slot's validated DXGK
    /// allocation handle (`slot.dxgk_handle`, FLIP-2 plumbing setter
    /// seam; the runtime source is the FLIP-B3 DXGKCB_GETHANDLEDATA
    /// resolver before a caller binds it) to that planner
    /// `(slot, alloc_id)` at this registration point, so decode never
    /// compares values from the two domains. An unbound slot denies
    /// with core `UnboundDxgkHandle` (distinct deny label; there is
    /// no planner-id fallback). Resident failure unregisters (dropping
    /// the binding) before refusing; the executor's step-1 undo then
    /// frees the planner slot. IRQL: PASSIVE_LEVEL under the caller's
    /// `state_lock` (executor discipline).
    fn ampere_s2_step5_register(
        &mut self,
        state: &mut crate::vblank_chain::VblankChainState,
        request: &S2RegisterRequest,
    ) -> u64 {
        let Some(slot) = self.s2_slots.get(request.slot).and_then(|s| s.as_ref()) else {
            return 2;
        };
        let Ok(dxgk_handle) =
            nv_win_core::gpu::display::scanout_register_model::registration_alloc_id(
                slot.dxgk_handle,
            )
        else {
            return 2;
        };
        let backing = match nv_win_core::gpu::display::scanout_presenter::ScanoutPresenter::plan_registration_backing(
            &slot.alloc,
            request.phys_base,
            request.backing_va,
            nv_win_core::gpu::display::present_model::PresentFormat::B8G8R8A8,
        ) {
            Ok(backing) => backing,
            Err(_) => return 2,
        };
        if crate::vblank_chain::register_buffer(state, request.slot, dxgk_handle, backing) != 0 {
            return 2;
        }
        if crate::vblank_chain::note_buffer_resident(state, request.slot, true) != 0 {
            let _ = crate::vblank_chain::unregister_buffer(state, request.slot);
            return 2;
        }
        0
    }
}

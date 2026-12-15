//! Compatibility check: GLM multi-block EDID (`wt/glm-edid-cta`
//! `86164477`: `edid::validated_extent` + `mode_list::build_from_edid_blocks`)
//! feeding the modeset-matrix feasibility model.
//!
//! Evidence **[A]** (contracts restated): VESA E-EDID block layout
//! (128 B/block, extension count at base byte 126, per-block checksum
//! byte 127); CTA-861 data blocks (Video tag 2 = VIC list with
//! native bit 7, Vendor-Specific tag 3 = OUI `03 0c 00` for HDMI) and
//! CTA detailed timings after the data-block offset; DP1.x payload
//! oracle `pclk x bpp` vs capacity `raw x lanes x 4/5`
//! (`dp_link_model`, restated in docs/MODESET_MATRIX_MODEL.md:
//! 1080p60 = 3564 Mbps at 24 bpp; 4K60 = 14256 Mbps).
//! Evidence **[V]** (offline only): hand-built EDID blobs below,
//! asserted through `build_from_edid_blocks` into
//! `modeset_matrix_model::feasibility_matrix` / `plan_transition`,
//! plus the deny-by-default executor seam. No hardware, no VM.
//!
//! Question answered: does the multi-block mode list change the
//! first-modeset selection (displayId `0x800`, exact progressive
//! 1920x1080@60, the pick `first_modeset_model` makes from
//! `build_from_edid(base, None)`), and is anything mutating
//! reachable from the parse/feasibility path alone? **[A]** Answer:
//! no on both counts — see per-case asserts; the matrix consumes
//! DTDs (base + per-block CTA DTDs collected by the caller;
//! `modes_from_edid` itself takes at most one CTA block), VIC-only
//! modes carry no DTD totals and stay list-only, and `plan_transition`
//! only returns step *data* whose execution still passes `hw_gate`.

use nv_win_core::gpu::display::dp_link_model::{available_mbps, required_mbps, LinkRate};
use nv_win_core::gpu::display::edid::{
    parse_base_block, parse_extension, validated_extent, BaseBlock, CtaBlock, Descriptor,
    DetailedTiming, Extension, EDID_BLOCK_LEN, EDID_HEADER_MAGIC,
};
use nv_win_core::gpu::display::gate5_rm_sequence_model::{Step, TrainType};
use nv_win_core::gpu::display::gate5_rollback_model::RollbackJournal;
use nv_win_core::gpu::display::mode_list::{
    build_from_edid, build_from_edid_blocks, nearest_mode, Mode, ModeList, ModeSource,
};
use nv_win_core::gpu::display::modeset_matrix_model::{
    evaluate_mode_link, feasibility_matrix, modes_from_dtds, plan_transition, InfeasibleReason,
    MatrixError, MatrixMode, TrainedLink, TransitionKind, DEFAULT_BPP, MAX_MATRIX_MODES,
};
use nv_win_core::gpu::display::modeset_transition_executor::{
    execute_transition, ModesetOutcome, RmLink, StepReply, TrainReply,
};
use nv_win_core::hw_gate::{evaluate_gate, GateDecision, GateInputs};

const BPP: u32 = DEFAULT_BPP;

// ---------------------------------------------------------------------
// Hand-built EDID fixtures. [A] Byte layouts per VESA E-EDID / CTA-861
// as decoded by `edid::decode_dtd` (byte offsets cited there).
// ---------------------------------------------------------------------

fn fix_sum(block: &mut [u8; EDID_BLOCK_LEN]) {
    let mut sum: u32 = 0;
    let mut i = 0;
    while i < 127 {
        sum = sum.wrapping_add(block[i] as u32);
        i += 1;
    }
    block[127] = (256 - (sum & 0xff)) as u8;
}

/// Encode one 18-byte progressive DTD at `off` in `block`.
/// [A] E-EDID DTD: pclk/10kHz LE, active/blanking lo+hi nibbles,
/// sync offsets/widths, flags byte 17 = 0x06 (+hsync/+vsync, bit7=0
/// progressive per VESA DTD definition).
#[allow(clippy::too_many_arguments)]
fn put_dtd(
    block: &mut [u8; EDID_BLOCK_LEN],
    off: usize,
    pclk_khz: u32,
    w: u32,
    h: u32,
    hblank: u32,
    vblank: u32,
    hso: u32,
    hsw: u32,
    vso: u32,
    vsw: u32,
) {
    let raw = (pclk_khz / 10) as u16;
    block[off] = (raw & 0xff) as u8;
    block[off + 1] = (raw >> 8) as u8;
    block[off + 2] = (w & 0xff) as u8;
    block[off + 3] = (hblank & 0xff) as u8;
    block[off + 4] = (((w >> 8) & 0xf) << 4) as u8 | (((hblank >> 8) & 0xf) as u8);
    block[off + 5] = (h & 0xff) as u8;
    block[off + 6] = (vblank & 0xff) as u8;
    block[off + 7] = (((h >> 8) & 0xf) << 4) as u8 | (((vblank >> 8) & 0xf) as u8);
    block[off + 8] = (hso & 0xff) as u8;
    block[off + 9] = (hsw & 0xff) as u8;
    block[off + 10] = (((vso & 0xf) << 4) | (vsw & 0xf)) as u8;
    block[off + 11] = ((((hso >> 8) & 0x3) << 6)
        | (((hsw >> 8) & 0x3) << 4)
        | (((vso >> 4) & 0x3) << 2)
        | ((vsw >> 4) & 0x3)) as u8;
    block[off + 17] = 0x06;
}

/// 1080p60 DTD: 2200x1125 totals, 148500 kHz -> exactly 60 Hz.
/// [A] payload oracle: 148500 * 24 / 1000 = 3564 Mbps.
fn dtd_1080p60(block: &mut [u8; EDID_BLOCK_LEN], off: usize) {
    put_dtd(block, off, 148_500, 1920, 1080, 280, 45, 48, 32, 3, 5);
}

/// 4K60 DTD: 4400x2250 totals, 594000 kHz -> exactly 60 Hz.
/// [A] payload oracle: 594000 * 24 / 1000 = 14256 Mbps.
fn dtd_4k60(block: &mut [u8; EDID_BLOCK_LEN], off: usize) {
    put_dtd(block, off, 594_000, 3840, 2160, 560, 90, 88, 44, 4, 5);
}

fn base_block(ext_count: u8) -> [u8; EDID_BLOCK_LEN] {
    let mut b = [0u8; EDID_BLOCK_LEN];
    b[0..8].copy_from_slice(&EDID_HEADER_MAGIC);
    b[18] = 1;
    b[19] = 4;
    b[20] = 0xa5; // digital, 8-bit, DisplayPort
    b[21] = 70;
    b[22] = 39;
    b[23] = 120;
    b[24] = 0x06; // RGB444 + preferred timing
    dtd_1080p60(&mut b, 54);
    b[126] = ext_count;
    fix_sum(&mut b);
    b
}

/// CTA-861 extension: optional VIC list, optional HDMI VSDB
/// (tag 3, OUI 03 0c 00), optional DTDs after the data-block offset.
/// [A] CTA-861: byte0 tag 0x02, byte1 revision, byte2 DTD offset,
/// data blocks from byte 4 (header = tag<<5 | length).
fn cta_block(
    vics: &[u8],
    hdmi_vsdb: bool,
    dtds: &[(u32, u32, u32, u32, u32)],
) -> [u8; EDID_BLOCK_LEN] {
    let mut b = [0u8; EDID_BLOCK_LEN];
    b[0] = 0x02;
    b[1] = 3;
    let mut off = 4usize;
    if !vics.is_empty() {
        b[off] = (2 << 5) | (vics.len().min(31) as u8);
        off += 1;
        for &v in vics.iter().take(31) {
            b[off] = v;
            off += 1;
        }
    }
    if hdmi_vsdb {
        b[off] = (3 << 5) | 4;
        off += 1;
        b[off] = 0x03;
        b[off + 1] = 0x0c;
        b[off + 2] = 0x00;
        b[off + 3] = 0x01;
        off += 4;
    }
    b[2] = off as u8;
    for &(pclk, w, h, hb, vb) in dtds {
        put_dtd(&mut b, off, pclk, w, h, hb, vb, 48, 32, 3, 5);
        off += 18;
    }
    fix_sum(&mut b);
    b
}

/// DisplayID extension block (tag 0x70): validated, contributes no modes.
fn displayid_block() -> [u8; EDID_BLOCK_LEN] {
    let mut b = [0u8; EDID_BLOCK_LEN];
    b[0] = 0x70;
    b[1] = 0x12;
    fix_sum(&mut b);
    b
}

fn blob(blocks: &[&[u8; EDID_BLOCK_LEN]]) -> Vec<u8> {
    let mut out = Vec::new();
    for blk in blocks {
        out.extend_from_slice(&blk[..]);
    }
    out
}

/// The first-modeset pick, restated: first exact progressive
/// 1920x1080@60 entry (TARGET 1920x1080@60 in `first_modeset_model`,
/// which scans `build_from_edid` output the same way). [A]
fn first_modeset_pick(list: &ModeList) -> Option<Mode> {
    let mut i = 0;
    while i < list.len() {
        if let Some(m) = list.get(i) {
            if m.width == 1920 && m.height == 1080 && m.refresh_hz == 60 && !m.interlaced {
                return Some(m);
            }
        }
        i += 1;
    }
    None
}

fn count_mode(list: &ModeList, w: u32, h: u32, hz: u32) -> usize {
    let mut n = 0;
    let mut i = 0;
    while i < list.len() {
        if let Some(m) = list.get(i) {
            if m.width == w && m.height == h && m.refresh_hz == hz {
                n += 1;
            }
        }
        i += 1;
    }
    n
}

/// Collect DTDs across a whole blob the caller-side matrix feed
/// needs: base-block DTDs first, then each CTA block's DTDs in
/// block order. [A] `modes_from_edid` accepts only one CTA block,
/// so multi-block matrix use must collect per block like this;
/// DisplayID/unknown blocks contribute none.
fn blob_dtds(buf: &[u8]) -> Vec<DetailedTiming> {
    let base: BaseBlock = parse_base_block(buf).expect("base block valid");
    let mut out: Vec<DetailedTiming> = base
        .descriptors
        .iter()
        .filter_map(|d| match d {
            Descriptor::Detailed(dt) => Some(*dt),
            _ => None,
        })
        .collect();
    let mut idx = 1usize;
    while idx * EDID_BLOCK_LEN + EDID_BLOCK_LEN <= buf.len() {
        let off = idx * EDID_BLOCK_LEN;
        if let Ok(Extension::Cta(cta)) = parse_extension(&buf[off..off + EDID_BLOCK_LEN], idx) {
            out.extend(cta.dtds.iter().flatten().copied());
        }
        idx += 1;
    }
    out
}

fn matrix_for(buf: &[u8]) -> (Vec<DetailedTiming>, Vec<MatrixMode>) {
    let dtds = blob_dtds(buf);
    let modes = modes_from_dtds(&dtds);
    let owned: Vec<MatrixMode> = modes
        .iter()
        .flatten()
        .copied()
        .take(MAX_MATRIX_MODES)
        .collect();
    (dtds, owned)
}

// ---------------------------------------------------------------------
// Cases. [V] Each asserts: preferred + first-modeset pick unchanged
// vs the base-only list, new modes present/deduped as contracted,
// and matrix feasibility matching the restated payload oracle.
// ---------------------------------------------------------------------

#[test]
fn base_only_baseline_pick_and_matrix() {
    // [V] Baseline the multi-block cases compare against.
    let raw = blob(&[&base_block(0)]);
    let base = parse_base_block(&raw).expect("base parses");
    let legacy = build_from_edid(&base, None);
    let multi = build_from_edid_blocks(&raw).expect("single block validates");
    assert_eq!(multi.len(), legacy.len());
    let pick = first_modeset_pick(&multi).expect("1080p60 pick exists");
    assert_eq!(
        (
            pick.width,
            pick.height,
            pick.refresh_hz,
            pick.pixel_clock_khz
        ),
        (1920, 1080, 60, 148_500)
    );
    assert!(pick.preferred && pick.source == ModeSource::Dtd);
    assert_eq!(
        multi.preferred().map(|m| (m.width, m.height, m.refresh_hz)),
        Some((1920, 1080, 60))
    );
    assert_eq!(validated_extent(&raw), Ok(EDID_BLOCK_LEN));

    let (dtds, owned) = matrix_for(&raw);
    assert_eq!(owned.len(), 1);
    let m = feasibility_matrix(
        &{
            let mut a = [None; MAX_MATRIX_MODES];
            for (i, mm) in owned.iter().enumerate() {
                a[i] = Some(*mm);
            }
            a
        },
        &dtds,
        BPP,
    );
    // [A] 3564 Mbps fits HBR2x1 (4320); first_feasible = HBR2x1.
    let f = m.first_feasible(0).expect("1080p60 feasible");
    assert_eq!((f.rate, f.lanes), (LinkRate::Hbr2, 1));
    assert_eq!(f.required_mbps, 3564);
    assert!(f.stream.is_some() && f.raster.is_some());
}

#[test]
fn cta_vic_4k60_hbr3_list_only_preferred_unchanged() {
    // [V] CTA block advertising VIC 97 (3840x2160p60, pclk 594000 per
    // the CTA-861 VIC table in `mode_list::vic_timing`) + VIC 16
    // (1080p60 native-bit set: dedupes against the base DTD).
    let raw = blob(&[&base_block(1), &cta_block(&[0x80 | 97, 16], false, &[])]);
    let list = build_from_edid_blocks(&raw).expect("validates");
    assert_eq!(
        list.preferred().map(|m| (m.width, m.height, m.refresh_hz)),
        Some((1920, 1080, 60)),
        "preferred stays the base DTD, not the CTA VIC"
    );
    let pick = first_modeset_pick(&list).expect("pick exists");
    assert_eq!(pick.pixel_clock_khz, 148_500);
    assert_eq!(pick.source, ModeSource::Dtd);
    assert_eq!(count_mode(&list, 3840, 2160, 60), 1);
    assert_eq!(count_mode(&list, 1920, 1080, 60), 1, "VIC16 dedupes");
    let near = nearest_mode(&list, 1920, 1080, 60).expect("nearest exists");
    assert_eq!(near.source, ModeSource::Dtd);

    // [A] VIC modes carry no DTD blanking/sync totals, so the matrix
    // (which needs h_total/v_total for stream + raster) cannot and
    // must not evaluate them: the DTD-collected matrix has only the
    // base mode. VIC-only availability is a list-level fact.
    let (_dtds, owned) = matrix_for(&raw);
    assert_eq!(owned.len(), 1);
    assert_eq!((owned[0].width, owned[0].height), (1920, 1080));

    // [V] The restated payload oracle for the VIC-advertised mode at
    // its table pixel clock: 14256 Mbps — feasible on HBR3x4
    // (25920) and HBR2x4 (17280), not on HBR3x2 (12960).
    let mut blk = [0u8; EDID_BLOCK_LEN];
    dtd_4k60(&mut blk, 54);
    let mut base4k = base_block(0);
    base4k[54..72].copy_from_slice(&blk[54..72]);
    fix_sum(&mut base4k);
    let dt = parse_base_block(&base4k)
        .expect("synthetic base parses")
        .descriptors
        .iter()
        .find_map(|d| match d {
            Descriptor::Detailed(x) => Some(*x),
            _ => None,
        })
        .expect("4K60 DTD present");
    let mm: MatrixMode = modes_from_dtds(&[dt])
        .iter()
        .flatten()
        .copied()
        .next()
        .expect("matrix mode");
    let hi = evaluate_mode_link(0, &mm, Some(&dt), LinkRate::Hbr3, 4, BPP);
    assert!(hi.feasible(), "4K60 on HBR3x4: {hi:?}");
    assert_eq!(hi.required_mbps, 14_256);
    let lo = evaluate_mode_link(0, &mm, Some(&dt), LinkRate::Hbr3, 2, BPP);
    assert_eq!(lo.reason, Some(InfeasibleReason::InsufficientBandwidth));
}

#[test]
fn cta_dtd_1440p144_enters_matrix_preferred_unchanged() {
    // [V] CTA block carrying a real 2560x1440@144 DTD: it joins both
    // the mode list (source Dtd, not preferred) and the matrix.
    let raw = blob(&[
        &base_block(1),
        &cta_block(&[], false, &[(587_520, 2560, 1440, 160, 60)]),
    ]);
    let list = build_from_edid_blocks(&raw).expect("validates");
    assert_eq!(
        list.preferred().map(|m| (m.width, m.height, m.refresh_hz)),
        Some((1920, 1080, 60))
    );
    assert_eq!(count_mode(&list, 2560, 1440, 144), 1);
    let m1440 = nearest_mode(&list, 2560, 1440, 144).expect("1440p144 listed");
    assert_eq!(m1440.source, ModeSource::Dtd);
    assert!(!m1440.preferred);
    assert_eq!(
        first_modeset_pick(&list).map(|m| m.pixel_clock_khz),
        Some(148_500)
    );

    let (dtds, owned) = matrix_for(&raw);
    assert_eq!(owned.len(), 2);
    assert_eq!((owned[1].width, owned[1].height), (2560, 1440));
    let mut arr = [None; MAX_MATRIX_MODES];
    for (i, mm) in owned.iter().enumerate() {
        arr[i] = Some(*mm);
    }
    let m = feasibility_matrix(&arr, &dtds, BPP);
    // [A] 587520 kHz * 24 bpp / 1000 = 14100 Mbps: HBR3x2 (12960) no,
    // HBR2x4 (17280) yes.
    let e32 = m.entry(1, LinkRate::Hbr3, 2).expect("entry computed");
    assert_eq!(e32.reason, Some(InfeasibleReason::InsufficientBandwidth));
    assert_eq!(e32.required_mbps, 14_100);
    let e24 = m.entry(1, LinkRate::Hbr2, 4).expect("entry computed");
    assert!(e24.feasible(), "1440p144 on HBR2x4: {e24:?}");
    assert!(e24.stream.is_some() && e24.raster.is_some());
    // Mode 0 (1080p60) feasibility untouched by the extra block.
    assert!(m.first_feasible(0).is_some());
}

#[test]
fn hdmi_only_block_adds_no_modes() {
    // [V] CTA block with only an HDMI VSDB (OUI 03 0c 00, [A] CTA-861
    // tag 3): parsed (hdmi_vsdb set) but contributes zero modes;
    // list identical in length to base-only, pick unchanged.
    let raw = blob(&[&base_block(1), &cta_block(&[], true, &[])]);
    let cta: CtaBlock = match parse_extension(&raw[EDID_BLOCK_LEN..], 1).expect("ext parses") {
        Extension::Cta(c) => c,
        other => panic!("expected CTA, got {other:?}"),
    };
    assert!(cta.hdmi_vsdb);
    let base = parse_base_block(&raw).expect("base parses");
    let list = build_from_edid_blocks(&raw).expect("validates");
    assert_eq!(list.len(), build_from_edid(&base, None).len());
    assert_eq!(
        first_modeset_pick(&list).map(|m| m.pixel_clock_khz),
        Some(148_500)
    );
    let (_d, owned) = matrix_for(&raw);
    assert_eq!(owned.len(), 1);
}

#[test]
fn displayid_and_second_cta_merge_deduped() {
    // [V] Three-block blob: DisplayID (skipped, no modes) + CTA with
    // VIC97/VIC4 — VIC97 appears once, preferred/pick unchanged.
    let raw = blob(&[
        &base_block(2),
        &displayid_block(),
        &cta_block(&[97, 4, 97, 31], false, &[]),
    ]);
    let list = build_from_edid_blocks(&raw).expect("validates");
    assert_eq!(count_mode(&list, 3840, 2160, 60), 1);
    assert_eq!(count_mode(&list, 1280, 720, 60), 1);
    // [A] VIC 31 is 1920x1080@50: same size as the preferred 1080p60
    // but a different refresh — dedup keys on (w,h,hz,interlaced),
    // so both entries must survive.
    assert_eq!(count_mode(&list, 1920, 1080, 50), 1);
    assert_eq!(count_mode(&list, 1920, 1080, 60), 1);
    assert_eq!(
        list.preferred().map(|m| (m.width, m.height)),
        Some((1920, 1080))
    );
    assert_eq!(
        first_modeset_pick(&list).map(|m| m.pixel_clock_khz),
        Some(148_500)
    );
    assert_eq!(validated_extent(&raw), Ok(3 * EDID_BLOCK_LEN));
}

#[test]
fn invalid_multiblock_fails_closed_no_partial_list() {
    // [V] Any bad block poisons the whole build/extent (GLM contract):
    // corrupt second-block checksum, truncated blob, and a blob
    // claiming 2 extensions but carrying 1 all fail closed.
    let mut raw = blob(&[
        &base_block(2),
        &cta_block(&[97], false, &[]),
        &cta_block(&[4], false, &[]),
    ]);
    raw[300] = raw[300].wrapping_add(1);
    assert!(build_from_edid_blocks(&raw).is_err());
    assert!(validated_extent(&raw).is_err());

    let short = blob(&[&base_block(2), &cta_block(&[97], false, &[])]);
    assert!(build_from_edid_blocks(&short).is_err());
    assert!(validated_extent(&short).is_err());

    let trunc_full = blob(&[&base_block(1), &cta_block(&[97], false, &[])]);
    assert!(build_from_edid_blocks(&trunc_full[..200]).is_err());
}

/// Counting RM stub for the executor seam: records every call so a
/// deny can be proven to issue zero RM steps. [V]
#[derive(Default)]
struct CountingRm {
    issues: usize,
    trains: usize,
}

impl RmLink for CountingRm {
    fn issue(&mut self, _step: &Step) -> StepReply {
        self.issues += 1;
        StepReply {
            ok: true,
            elapsed_ms: 1,
        }
    }
    fn train_attempt(&mut self, _cmd: u32, _data: u32) -> TrainReply {
        self.trains += 1;
        TrainReply {
            status_ok: true,
            retry_ms: 0,
            err: 0,
        }
    }
}

fn allow_gate() -> GateInputs {
    GateInputs {
        opt_in_present: true,
        boot_kicks: 0,
        prev_boot_abrupt: false,
        ack_crash: false,
        requested_gate: 0,
    }
}

#[test]
fn parse_and_plan_are_inert_until_gate_allows() {
    // [V] Nothing mutating is reachable from the compatibility path:
    // building the list + matrix + transition plan only produces
    // data. Executing that plan under the default-deny gate issues
    // zero RM calls (outcome Denied); only an Allow gate proceeds.
    let raw = blob(&[
        &base_block(1),
        &cta_block(&[], false, &[(587_520, 2560, 1440, 160, 60)]),
    ]);
    let list = build_from_edid_blocks(&raw).expect("validates");
    let (dtds, owned) = matrix_for(&raw);
    assert_eq!(owned.len(), 2);
    let current = TrainedLink {
        rate: LinkRate::Hbr3,
        lanes: 4,
    };
    let plan = plan_transition(&current, &owned[0], &owned[0], Some(&dtds[0]), 0x800, 0, 0)
        .expect("1080p60 -> 1080p60 on HBR3x4 reuses link");
    assert_eq!(plan.kind, TransitionKind::ReuseLink);
    assert!(
        !plan
            .steps
            .steps
            .iter()
            .take(plan.steps.len)
            .any(|s| s.kind
                == nv_win_core::gpu::display::gate5_rm_sequence_model::StepKind::DpCtrlTrain),
        "reuse plan carries no training step"
    );
    let _ = list.len();

    // Deny-by-default: no opt-in => Denied, zero RM calls.
    let deny = GateInputs {
        opt_in_present: false,
        ..allow_gate()
    };
    assert_eq!(
        evaluate_gate(&deny).decision,
        GateDecision::Deny(nv_win_core::hw_gate::DenyReason::NoOptIn)
    );
    let mut rm = CountingRm::default();
    let mut journal = RollbackJournal::new();
    let report = execute_transition(
        &mut rm,
        &plan,
        &deny,
        &mut journal,
        TrainType::Normal,
        false,
        None,
    );
    assert_eq!(report.outcome, ModesetOutcome::Denied);
    assert_eq!((rm.issues, rm.trains), (0, 0));

    // Positive control: the same plan under an Allow gate executes.
    let mut journal = RollbackJournal::new();
    let report = execute_transition(
        &mut rm,
        &plan,
        &allow_gate(),
        &mut journal,
        TrainType::Normal,
        false,
        None,
    );
    assert_eq!(report.outcome, ModesetOutcome::Applied);
    assert!(rm.issues > 0);
}

// ---------------------------------------------------------------------
// Helper-5 survivor coverage (not prod defects): (1) the interlaced
// rejection in `evaluate_mode_link`, (2) the strict `>` in
// `required > available` (exact fit must be feasible).
// ---------------------------------------------------------------------

/// Blob whose CTA block carries one interlaced 1080i60 DTD
/// (74250 kHz over 2200x1125 totals; field rate 60 Hz).
/// [A] VESA DTD byte 17 bit 7 set = interlaced.
fn blob_interlaced_1080i() -> Vec<u8> {
    let mut cta = cta_block(&[], false, &[(74_250, 1920, 1080, 280, 45)]);
    // Data-block offset is 4 (no data blocks); DTD flags at 4+17.
    cta[4 + 17] = 0x86; // interlaced + +hsync/+vsync
    fix_sum(&mut cta);
    blob(&[&base_block(1), &cta])
}

#[test]
fn interlaced_dtd_rejected_by_matrix() {
    // [V] An interlaced EDID mode reaches `evaluate_mode_link` and
    // is rejected with reason Interlaced — even on HBR3x4, where
    // bandwidth is ample, so the rejection is the interlace rule
    // itself (kills the drop-the-interlaced-check mutant).
    let raw = blob_interlaced_1080i();
    let list = build_from_edid_blocks(&raw).expect("validates");
    let mut found_interlaced = false;
    let mut i = 0;
    while i < list.len() {
        if let Some(m) = list.get(i) {
            if m.interlaced && m.width == 1920 && m.height == 1080 {
                found_interlaced = true;
            }
        }
        i += 1;
    }
    assert!(found_interlaced, "1080i mode listed as interlaced");
    // Preferred/pick stay on the progressive base DTD. [V]
    assert_eq!(
        list.preferred().map(|m| (m.width, m.height, m.interlaced)),
        Some((1920, 1080, false))
    );

    let (dtds, owned) = matrix_for(&raw);
    assert_eq!(owned.len(), 2);
    assert!(owned[1].interlaced, "matrix mode carries interlaced flag");
    let e = evaluate_mode_link(1, &owned[1], Some(&dtds[1]), LinkRate::Hbr3, 4, BPP);
    assert_eq!(e.reason, Some(InfeasibleReason::Interlaced));
    assert!(!e.feasible());
    assert!(e.required_mbps <= e.available_mbps, "bandwidth was ample");

    // Transition planning refuses an interlaced target outright. [V]
    let current = TrainedLink {
        rate: LinkRate::Hbr3,
        lanes: 4,
    };
    let err = plan_transition(&current, &owned[0], &owned[1], Some(&dtds[1]), 0x800, 0, 0)
        .expect_err("interlaced target refused");
    assert_eq!(err, MatrixError::SourceOrTargetInterlaced);
}

/// Blob whose CTA block carries one 1920x1080 DTD at `pclk_khz`
/// over 2000x1250 totals (hb=80, vb=170).
fn blob_exact_fit(pclk_khz: u32) -> Vec<u8> {
    blob(&[
        &base_block(1),
        &cta_block(&[], false, &[(pclk_khz, 1920, 1080, 80, 170)]),
    ])
}

#[test]
fn exact_fit_feasible_and_one_over_infeasible() {
    // [A] Payload oracle: required = pclk*bpp/1000; HBR2x1 capacity
    // = 5400*1*4/5 = 4320 Mbps. pclk 180000 kHz -> required 4320,
    // an exact fit. The matrix bandwidth gate is strict (`>`), so
    // the exact fit PASSES that gate (kills the `>=` mutant, which
    // would report InsufficientBandwidth here). It then fails the
    // downstream stream calculator, whose own condition is
    // `pclk*depth >= 8*minRate*lanes` (nouveau watermark port,
    // `dp_stream_params`): at payload equality that is also an
    // equality, so no payload-exact mode can be stream-feasible
    // in this model. [V] Asserted outcome: StreamCalcFailed /
    // BandwidthTooSmall, explicitly NOT InsufficientBandwidth.
    // pclk 180050 kHz -> required 4321, one over -> infeasible.
    assert_eq!(available_mbps(LinkRate::Hbr2, 1), 4320);
    assert_eq!(required_mbps(180_000, BPP), 4320);
    assert_eq!(required_mbps(180_050, BPP), 4321);

    let raw_fit = blob_exact_fit(180_000);
    let (dtds, owned) = matrix_for(&raw_fit);
    assert_eq!(owned.len(), 2);
    let fit = evaluate_mode_link(1, &owned[1], Some(&dtds[1]), LinkRate::Hbr2, 1, BPP);
    assert_eq!(fit.required_mbps, fit.available_mbps);
    assert_eq!(
        fit.reason,
        Some(InfeasibleReason::StreamCalcFailed),
        "exact fit passes the bandwidth gate, fails stream calc: {fit:?}"
    );
    assert!(!fit.feasible());

    let raw_over = blob_exact_fit(180_050);
    let (dtds2, owned2) = matrix_for(&raw_over);
    let over = evaluate_mode_link(1, &owned2[1], Some(&dtds2[1]), LinkRate::Hbr2, 1, BPP);
    assert_eq!(over.required_mbps, over.available_mbps + 1);
    assert_eq!(over.reason, Some(InfeasibleReason::InsufficientBandwidth));
    assert!(!over.feasible());
}

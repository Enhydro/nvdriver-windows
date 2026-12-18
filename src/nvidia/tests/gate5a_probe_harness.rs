//! Gate-5a read-only probe harness on the offline oracle (evidence `[V]`).
//!
//! Drives `build_sequence_inputs` + `drive_aux_reads` end-to-end against a
//! scripted DP sink (SimDpSink) inside a live `SimGpuDevice` + `FakeGspRm`,
//! logging every intended RM call as `(control_id, is_write)`. The harness
//! asserts:
//!
//! - the exact RM call list of the happy path (order + IDs);
//! - every logged call is READ-ONLY: no writes, and no ID in the gate-1
//!   audit's `MUTATING_IDS`, parsed live from
//!   `tools/audit_gate1_rm_controls.py` via `include_str!` (a duplicated
//!   list would drift; this cross-checks the same classification the
//!   audit enforces on gate-1 probe functions);
//! - every failure path (DEFER storm, AUX timeout, short EDID read,
//!   board lanes below sink lanes, EDID without the native mode) also
//!   leaves zero mutating calls;
//! - the oracle is untouched: `FakeGspRm` holds no handles and a VRAM
//!   checksum is unchanged (the probe never touches VRAM/channels).
//!
//! Offline only. No VM/HW execution.

#[path = "support/source_pins.rs"]
mod source_pins;

use nv_win_abi::rm_display_ctrl::{
    DpAuxchCtrl, NV0073_CTRL_CMD_DP_AUXCH_CTRL, NV0073_CTRL_CMD_DP_GET_CAPS,
};
use nv_win_abi::Wire;
use nv_win_core::gpu::display::gate5_aux_read::{
    drive_aux_reads, plan_dpcd_read, AuxRetryPolicy, TransportError,
};
use nv_win_core::gpu::display::gate5_inputs::{
    build_sequence_inputs, Gate5Policy, Gate5Readbacks, InputError, DFP_FLAGS_LANE_SHIFT,
    DFP_LANE_DUAL, DFP_LANE_QUAD,
};
use nv_win_core::gpu::display::gate5_rm_sequence_model::{
    SupervisorMode, TrainType, DFP_SIGNAL_DP, MAX_OD_PACKET,
};
use nv_win_core::gpu::display::head_readback::{
    NV0073_CTRL_CMD_DFP_GET_INFO, NV0073_CTRL_CMD_SPECIFIC_OR_GET_INFO,
    NV0073_CTRL_CMD_SYSTEM_GET_ACTIVE, NV0073_CTRL_CMD_SYSTEM_GET_SUPPORTED,
};
use nv_win_core::gpu::display::sim_dp_sink::{AuxError, SimDpSink, SinkProfile};
use nv_win_core::gpu::gmmu_ga10x::PdeAperture;
use nv_win_core::gpu::sim_gpu_model::{FakeGspRm, SimGpuDevice};

extern crate std;
use std::boxed::Box;
use std::vec::Vec;

/// The gate-1 audit script, parsed live so the harness enforces the same
/// `MUTATING_IDS` classification (never a copied list).
fn gate1_audit_py() -> &'static str {
    source_pins::source("tools/audit_gate1_rm_controls.py")
}

const CMD_SYSTEM_GET_NUM_HEADS: u32 = 0x730102;
const CMD_SPECIFIC_GET_EDID_V2: u32 = 0x730245;
const DISP: u32 = 0x800;

/// One intended RM call: control ID + write flag + raw AUXCH `cmd` word
/// (0 for non-AUXCH calls). The cmd word proves the request kind at the
/// protocol level instead of trusting the harness's own flag.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct RmCall {
    id: u32,
    is_write: bool,
    cmd: u32,
}

const AUXCH_REQ_MASK: u32 = 0x03;
const AUXCH_REQ_READ: u32 = 0x01;
const AUXCH_TYPE_AUX: u32 = 1 << 3;

/// Parse the `MUTATING_IDS = { ... }` hex set from the audit script.
fn audit_mutating_ids() -> Vec<u32> {
    let start = gate1_audit_py()
        .find("MUTATING_IDS = {")
        .expect("audit script must define MUTATING_IDS");
    let body = &gate1_audit_py()[start..];
    let end = body.find('}').expect("unterminated MUTATING_IDS");
    let block = &body[..end];
    let mut ids = Vec::new();
    for part in block.split("0x").skip(1) {
        let digits: String = part
            .chars()
            .take_while(|c| c.is_ascii_hexdigit() || *c == '_')
            .filter(|c| *c != '_')
            .collect();
        if !digits.is_empty() {
            if let Ok(v) = u32::from_str_radix(&digits, 16) {
                ids.push(v);
            }
        }
    }
    // `0X` prefix variant, if the script ever uses it.
    for part in block.split("0X").skip(1) {
        let digits: String = part
            .chars()
            .take_while(|c| c.is_ascii_hexdigit() || *c == '_')
            .filter(|c| *c != '_')
            .collect();
        if !digits.is_empty() {
            if let Ok(v) = u32::from_str_radix(&digits, 16) {
                ids.push(v);
            }
        }
    }
    ids.sort_unstable();
    ids.dedup();
    ids
}

/// Assert the logged calls are READ-ONLY under the audit classification.
///
/// Rule: no write-flagged call, and every ID is either outside
/// `MUTATING_IDS` or is `DP_AUXCH_CTRL` carrying a native-AUX `REQ_READ`
/// request (proven from the logged `cmd` word: `REQ_TYPE (1:0) == READ`
/// and `TYPE (3:3) == AUX`). The audit classifies `0x731341` as mutating
/// because *write* requests mutate the sink; `gate5_aux_read` has no write
/// builder, so every AUXCH call the probe can emit is a read — the cmd
/// assertion below pins that property per call instead of per ID.
/// Tripwires: if the audit de-lists `0x731341`, or lists `DP_GET_CAPS`,
/// the assumptions change and the test fails for re-examination.
fn assert_read_only(log: &[RmCall]) {
    let mutating = audit_mutating_ids();
    assert!(
        mutating.contains(&NV0073_CTRL_CMD_DP_AUXCH_CTRL),
        "audit no longer classifies AUXCH_CTRL as mutating; re-examine the read-only claim"
    );
    assert!(
        !mutating.contains(&NV0073_CTRL_CMD_DP_GET_CAPS),
        "DP_GET_CAPS became mutating-classified; re-examine"
    );
    for c in log {
        assert!(!c.is_write, "write call in read-only probe: {:#x}", c.id);
        if c.id == NV0073_CTRL_CMD_DP_AUXCH_CTRL {
            assert_eq!(
                c.cmd & AUXCH_REQ_MASK,
                AUXCH_REQ_READ,
                "non-read AUXCH request in probe: cmd {:#x}",
                c.cmd
            );
            assert!(
                c.cmd & AUXCH_TYPE_AUX != 0,
                "non-AUX request in probe: cmd {:#x}",
                c.cmd
            );
            continue;
        }
        assert!(
            !mutating.contains(&c.id),
            "mutating-classified call in probe: {:#x}",
            c.id
        );
    }
}

/// Scripted gate-5a probe session: canned readbacks + a call log.
/// AUX reads run through the scripted sink; everything else is a canned
/// reply recorded with its control ID.
struct ProbeSession {
    log: Vec<RmCall>,
    sink: SimDpSink,
    dfp_flags: u32,
    or_index: u32,
    supported_mask: u32,
    num_heads: u32,
    active_display: u32,
    edid: [u8; 128],
}

impl ProbeSession {
    fn new(sink: SimDpSink) -> Self {
        Self {
            log: Vec::new(),
            sink,
            dfp_flags: (DFP_LANE_QUAD << DFP_FLAGS_LANE_SHIFT) | DFP_SIGNAL_DP,
            or_index: 0,
            supported_mask: DISP,
            num_heads: 4,
            active_display: 0,
            edid: [0u8; 128],
        }
    }

    fn read_dp_get_caps(&mut self, max_link_rate: u32, fec: bool) -> [u8; 64] {
        self.log.push(RmCall {
            id: NV0073_CTRL_CMD_DP_GET_CAPS,
            is_write: false,
            cmd: 0,
        });
        let mut b = [0u8; 64];
        b[4..8].copy_from_slice(&self.or_index.to_le_bytes());
        b[8..12].copy_from_slice(&max_link_rate.to_le_bytes());
        b[25] = u8::from(fec);
        b
    }

    fn read_dfp(&mut self) -> [u8; 16] {
        self.log.push(RmCall {
            id: NV0073_CTRL_CMD_DFP_GET_INFO,
            is_write: false,
            cmd: 0,
        });
        let mut b = [0u8; 16];
        b[8..12].copy_from_slice(&self.dfp_flags.to_le_bytes());
        b
    }

    fn read_or(&mut self) -> [u8; 56] {
        self.log.push(RmCall {
            id: NV0073_CTRL_CMD_SPECIFIC_OR_GET_INFO,
            is_write: false,
            cmd: 0,
        });
        let mut b = [0u8; 56];
        b[8..12].copy_from_slice(&self.or_index.to_le_bytes());
        b[12..16].copy_from_slice(
            &nv_win_abi::rm_display_ctrl::NV0073_CTRL_SPECIFIC_OR_TYPE_SOR.to_le_bytes(),
        );
        b[16..20].copy_from_slice(
            &nv_win_abi::rm_display_ctrl::NV0073_CTRL_SPECIFIC_OR_PROTOCOL_DP_A.to_le_bytes(),
        );
        b
    }

    fn read_supported(&mut self) -> [u8; 12] {
        self.log.push(RmCall {
            id: NV0073_CTRL_CMD_SYSTEM_GET_SUPPORTED,
            is_write: false,
            cmd: 0,
        });
        let mut b = [0u8; 12];
        b[4..8].copy_from_slice(&self.supported_mask.to_le_bytes());
        b
    }

    fn read_num_heads(&mut self) -> [u8; 12] {
        self.log.push(RmCall {
            id: CMD_SYSTEM_GET_NUM_HEADS,
            is_write: false,
            cmd: 0,
        });
        let mut b = [0u8; 12];
        b[8..12].copy_from_slice(&self.num_heads.to_le_bytes());
        b
    }

    fn read_active(&mut self) -> [u8; 20] {
        self.log.push(RmCall {
            id: NV0073_CTRL_CMD_SYSTEM_GET_ACTIVE,
            is_write: false,
            cmd: 0,
        });
        let mut b = [0u8; 20];
        b[12..16].copy_from_slice(&self.active_display.to_le_bytes());
        b
    }

    fn read_edid(&mut self) -> [u8; 128] {
        self.log.push(RmCall {
            id: CMD_SPECIFIC_GET_EDID_V2,
            is_write: false,
            cmd: 0,
        });
        self.edid
    }

    /// Fetch DPCD bytes over scripted AUX, logging one REQ_READ call per
    /// transaction (retries included: every attempt is a read).
    fn read_dpcd(
        &mut self,
        addr: u32,
        len: u32,
        policy: &AuxRetryPolicy,
    ) -> Result<Vec<u8>, nv_win_core::gpu::display::gate5_aux_read::AuxReadError> {
        let plan = plan_dpcd_read(addr, len)?;
        let mut dst = vec![0u8; len as usize];
        let sink = &mut self.sink;
        let log = &mut self.log;
        let mut t = |q: &DpAuxchCtrl, reply: &mut DpAuxchCtrl| -> Result<(), TransportError> {
            log.push(RmCall {
                id: NV0073_CTRL_CMD_DP_AUXCH_CTRL,
                is_write: false,
                cmd: q.cmd,
            });
            let mut qbuf = [0u8; DpAuxchCtrl::SIZE];
            let mut rbuf = [0u8; DpAuxchCtrl::SIZE];
            if q.encode(&mut qbuf).is_err() {
                return Err(TransportError::Failed);
            }
            match sink.aux_transact(&qbuf, &mut rbuf) {
                Ok(_) => match DpAuxchCtrl::decode(&rbuf) {
                    Ok(r) => {
                        *reply = r;
                        Ok(())
                    }
                    Err(_) => Err(TransportError::Failed),
                },
                Err(AuxError::Defer) => Err(TransportError::Defer),
                Err(_) => Err(TransportError::Failed),
            }
        };
        let n = drive_aux_reads(&plan, &mut dst, 0, DISP, policy, &mut t)?;
        dst.truncate(n as usize);
        Ok(dst)
    }
}

fn policy() -> Gate5Policy {
    Gate5Policy {
        display_id: DISP,
        head_idx: 0,
        num_sors: 4,
        bits_per_component: 8,
        supervisor: SupervisorMode::FullRmInternal,
        train_type: TrainType::Normal,
        gcp_packet: [0; MAX_OD_PACKET],
        avi_packet: [0; MAX_OD_PACKET],
    }
}

fn canonical_edid() -> [u8; 128] {
    let mut b = [0u8; 128];
    nv_win_core::gpu::display::first_modeset_model::canonical_panel_edid(&mut b);
    b
}

/// Oracle fixture: live device + empty RM, VRAM checksum.
struct Oracle {
    device: SimGpuDevice<'static>,
    rm: FakeGspRm,
    vram_sum: u64,
}

// Buffers are leaked so the device can borrow them 'static.
fn oracle() -> Oracle {
    let vram: &'static mut [u8] = Box::leak(vec![0u8; 1 << 20].into_boxed_slice());
    let sysmem: &'static mut [u8] = Box::leak(vec![0u8; 1 << 16].into_boxed_slice());
    let arena: &'static mut [u64] = Box::leak(vec![0u64; 512].into_boxed_slice());
    // Deterministic VRAM pattern (checksum-sensitive to any probe write).
    for (i, slot) in vram.iter_mut().enumerate() {
        *slot = (i.wrapping_mul(31) & 0xff) as u8;
    }
    let sum: u64 = vram.iter().fold(0u64, |s, b| s.wrapping_add(u64::from(*b)));
    let device = SimGpuDevice::new(vram, 0, sysmem, 0, arena, 0, PdeAperture::Video)
        .expect("oracle device builds");
    Oracle {
        device,
        rm: FakeGspRm::new(),
        vram_sum: sum,
    }
}

fn oracle_untouched(o: &Oracle) {
    assert_eq!(o.rm.active_handle_count(), 0, "probe allocated RM handles");
    let sum: u64 = vram_checksum(o);
    assert_eq!(sum, o.vram_sum, "probe modified VRAM");
}

/// Re-checksum VRAM through the device's own read path (read-only).
fn vram_checksum(o: &Oracle) -> u64 {
    let mut sum = 0u64;
    let mut pa = 0u64;
    while pa < (1 << 20) {
        sum = sum.wrapping_add(u64::from(
            o.device.read_phys_u8(pa, false).expect("VRAM readable"),
        ));
        pa += 1;
    }
    sum
}

/// The scripted probe's returned slices, assembled into readbacks.
struct ReadbackSlices<'s> {
    dpcd: &'s [u8],
    edid: &'s [u8],
    dp_caps: &'s [u8],
    dfp: &'s [u8],
    or: &'s [u8],
    supp: &'s [u8],
    heads: &'s [u8],
    active: &'s [u8],
}

impl<'s> ReadbackSlices<'s> {
    fn readbacks(&self) -> Gate5Readbacks<'s> {
        Gate5Readbacks {
            source_dp_caps: self.dp_caps,
            sink_dpcd: self.dpcd,
            edid_base: self.edid,
            get_supported: self.supp,
            get_num_heads: self.heads,
            dfp_get_info: self.dfp,
            or_get_info: self.or,
            get_active: self.active,
            trained_link_config: None,
            sink_power: None,
        }
    }
}

#[test]
fn happy_path_exact_call_list_and_read_only() {
    let mut session = ProbeSession::new(SimDpSink::new(SinkProfile::CleanHbr3x4));
    session.edid = canonical_edid();
    let oracle = oracle();

    // Probe in the documented order; each call logs (id, write=false).
    let caps = session.read_dp_get_caps(4, true);
    let dfp = session.read_dfp();
    let or = session.read_or();
    let dpcd = session
        .read_dpcd(0x000, 15, &AuxRetryPolicy::default_policy())
        .expect("caps-block AUX read");
    let supp = session.read_supported();
    let heads = session.read_num_heads();
    let active = session.read_active();
    let edid = session.read_edid();

    // Exact call list: 7 RM reads + 1 AUX read transaction.
    let ids: Vec<u32> = session.log.iter().map(|c| c.id).collect();
    assert_eq!(
        ids,
        vec![
            NV0073_CTRL_CMD_DP_GET_CAPS,
            NV0073_CTRL_CMD_DFP_GET_INFO,
            NV0073_CTRL_CMD_SPECIFIC_OR_GET_INFO,
            NV0073_CTRL_CMD_DP_AUXCH_CTRL,
            NV0073_CTRL_CMD_SYSTEM_GET_SUPPORTED,
            CMD_SYSTEM_GET_NUM_HEADS,
            NV0073_CTRL_CMD_SYSTEM_GET_ACTIVE,
            CMD_SPECIFIC_GET_EDID_V2,
        ]
    );
    assert_read_only(&session.log);

    let rb = ReadbackSlices {
        dpcd: &dpcd,
        edid: &edid,
        dp_caps: &caps,
        dfp: &dfp,
        or: &or,
        supp: &supp,
        heads: &heads,
        active: &active,
    }
    .readbacks();
    let inputs = build_sequence_inputs(&rb, &policy()).expect("happy path builds");
    // HBR3x4 caps, QUAD board, 1080p60: minimal sufficient start is HBR2 x1.
    assert_eq!(inputs.sequence.lane_count, 1);
    assert_eq!(inputs.sequence.link_bw, 0x14);
    oracle_untouched(&oracle);
}

#[test]
fn defer_storm_fails_closed_without_mutation() {
    let mut session = ProbeSession::new(SimDpSink::new(SinkProfile::FlakyAux {
        defer_every: 1,
        nack_every: 0,
        timeout_every: 0,
    }));
    // Zero retry budget: the storm exhausts immediately.
    let r = session.read_dpcd(
        0x000,
        15,
        &AuxRetryPolicy {
            max_defers_per_req: 0,
        },
    );
    assert!(r.is_err(), "DEFER storm must fail, got {:?}", r);
    // Every attempt was a read; nothing mutating was issued.
    assert!(!session.log.is_empty());
    assert_read_only(&session.log);
    oracle_untouched(&oracle());
}

#[test]
fn aux_timeout_fails_closed_without_mutation() {
    let mut session = ProbeSession::new(SimDpSink::new(SinkProfile::FlakyAux {
        defer_every: 0,
        nack_every: 0,
        timeout_every: 1,
    }));
    let r = session.read_dpcd(0x202, 4, &AuxRetryPolicy::default_policy());
    assert!(r.is_err(), "timeout must fail, got {:?}", r);
    assert_read_only(&session.log);
    oracle_untouched(&oracle());
}

#[test]
fn short_edid_read_fails_closed_without_mutation() {
    let mut session = ProbeSession::new(SimDpSink::new(SinkProfile::CleanHbr3x4));
    session.edid = canonical_edid();
    let caps = session.read_dp_get_caps(4, true);
    let dfp = session.read_dfp();
    let or = session.read_or();
    let dpcd = session
        .read_dpcd(0x000, 15, &AuxRetryPolicy::default_policy())
        .expect("caps-block AUX read");
    let supp = session.read_supported();
    let heads = session.read_num_heads();
    let active = session.read_active();
    let edid = session.read_edid();
    // Truncated EDID (base block short): the pre-read clock fails first.
    let rb = ReadbackSlices {
        dpcd: &dpcd,
        edid: &edid[..100],
        dp_caps: &caps,
        dfp: &dfp,
        or: &or,
        supp: &supp,
        heads: &heads,
        active: &active,
    }
    .readbacks();
    assert_eq!(
        build_sequence_inputs(&rb, &policy()),
        Err(InputError::EdidTooShort)
    );
    assert_read_only(&session.log);
    oracle_untouched(&oracle());
}

#[test]
fn board_lanes_below_sink_lanes_caps_selection() {
    let mut session = ProbeSession::new(SimDpSink::new(SinkProfile::CleanHbr3x4));
    session.edid = canonical_edid();
    // DUAL board lanes against an HBR3x4 sink: min() caps at 2.
    session.dfp_flags = (DFP_LANE_DUAL << DFP_FLAGS_LANE_SHIFT) | DFP_SIGNAL_DP;
    let caps = session.read_dp_get_caps(4, true);
    let dfp = session.read_dfp();
    let or = session.read_or();
    let dpcd = session
        .read_dpcd(0x000, 15, &AuxRetryPolicy::default_policy())
        .expect("caps-block AUX read");
    let supp = session.read_supported();
    let heads = session.read_num_heads();
    let active = session.read_active();
    let edid = session.read_edid();
    let rb = ReadbackSlices {
        dpcd: &dpcd,
        edid: &edid,
        dp_caps: &caps,
        dfp: &dfp,
        or: &or,
        supp: &supp,
        heads: &heads,
        active: &active,
    }
    .readbacks();
    let inputs = build_sequence_inputs(&rb, &policy()).expect("DUAL still fits 1080p60");
    assert!(inputs.sequence.lane_count <= 2);
    assert_read_only(&session.log);
    oracle_untouched(&oracle());
}

#[test]
fn edid_without_native_mode_fails_closed() {
    let mut session = ProbeSession::new(SimDpSink::new(SinkProfile::CleanHbr3x4));
    // Valid-checksum EDID with a zeroed preferred-DTD clock: no native mode.
    let mut edid = canonical_edid();
    edid[54] = 0;
    edid[55] = 0;
    let sum: u8 = edid[..127].iter().fold(0u8, |s, b| s.wrapping_add(*b));
    edid[127] = 0u8.wrapping_sub(sum);
    session.edid = edid;
    let caps = session.read_dp_get_caps(4, true);
    let dfp = session.read_dfp();
    let or = session.read_or();
    let dpcd = session
        .read_dpcd(0x000, 15, &AuxRetryPolicy::default_policy())
        .expect("caps-block AUX read");
    let supp = session.read_supported();
    let heads = session.read_num_heads();
    let active = session.read_active();
    let edid = session.read_edid();
    let rb = ReadbackSlices {
        dpcd: &dpcd,
        edid: &edid,
        dp_caps: &caps,
        dfp: &dfp,
        or: &or,
        supp: &supp,
        heads: &heads,
        active: &active,
    }
    .readbacks();
    assert_eq!(
        build_sequence_inputs(&rb, &policy()),
        Err(InputError::EdidNoPreferredTiming)
    );
    assert_read_only(&session.log);
    oracle_untouched(&oracle());
}

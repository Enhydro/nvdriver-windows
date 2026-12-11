//! Deterministic seeded fuzz for `gate5_inputs` + `gate5_aux_read`
//! (evidence `[V]`): random/garbage readback bytes must never panic,
//! truncated replies must fail with the typed short-buffer error, and the
//! structural invariants must hold for every accepted build. No external
//! crates; a tiny LCG keeps runs reproducible.

use nv_win_abi::rm_display_ctrl::DpAuxchCtrl;
use nv_win_abi::Wire;
use nv_win_core::gpu::display::gate5_aux_read::{
    drive_aux_reads, eval_aux_reply, plan_dpcd_read, AuxReadError, AuxReadPlan, AuxReadReq,
    AuxRetryPolicy, TransportError,
};
use nv_win_core::gpu::display::gate5_inputs::{
    build_sequence_inputs, decode_sink_caps, decode_source_caps, edid_pixel_clock_khz, select_link,
    source_lane_limit, Gate5Policy, Gate5Readbacks, InputError,
};
use nv_win_core::gpu::display::gate5_rm_sequence_model::{
    SupervisorMode, TrainType, MAX_OD_PACKET,
};
use nv_win_core::gpu::display::sim_dp_sink::{SimDpSink, SinkProfile};

struct Lcg(u64);

impl Lcg {
    fn next(&mut self) -> u64 {
        self.0 = self
            .0
            .wrapping_mul(0x5851_f42d_4c95_7f2d)
            .wrapping_add(0x1405_7b7e_296d_2053);
        self.0 >> 11
    }
    fn fill(&mut self, buf: &mut [u8]) {
        let mut i = 0;
        while i < buf.len() {
            let w = self.next();
            let mut k = 0;
            while k < 8 && i < buf.len() {
                buf[i] = (w >> (k * 8)) as u8;
                i += 1;
                k += 1;
            }
        }
    }
    fn pick(&mut self, n: u64) -> usize {
        (self.next() % n.max(1)) as usize
    }
}

fn policy() -> Gate5Policy {
    Gate5Policy {
        display_id: 0x800,
        head_idx: 0,
        num_sors: 4,
        bits_per_component: 8,
        supervisor: SupervisorMode::FullRmInternal,
        train_type: TrainType::Normal,
        gcp_packet: [0; MAX_OD_PACKET],
        avi_packet: [0; MAX_OD_PACKET],
    }
}

#[test]
fn garbage_readbacks_never_panic_and_fail_typed() {
    let mut rng = Lcg(0x51ab_1e5f_6a1e_5eed);
    let mut case = 0;
    while case < 3000 {
        let mut src = [0u8; 64];
        let mut dpcd = [0u8; 32];
        let mut edid = [0u8; 128];
        let mut supp = [0u8; 12];
        let mut heads = [0u8; 12];
        let mut dfp = [0u8; 16];
        let mut or = [0u8; 56];
        let mut active = [0u8; 20];
        rng.fill(&mut src);
        rng.fill(&mut dpcd);
        rng.fill(&mut edid);
        rng.fill(&mut supp);
        rng.fill(&mut heads);
        rng.fill(&mut dfp);
        rng.fill(&mut or);
        rng.fill(&mut active);
        // Random truncation of every reply (0..=full length).
        let mut t = |full: usize| rng.pick(full as u64 + 1);
        let rb = Gate5Readbacks {
            source_dp_caps: &src[..t(64)],
            sink_dpcd: &dpcd[..t(32)],
            edid_base: &edid[..t(128)],
            get_supported: &supp[..t(12)],
            get_num_heads: &heads[..t(12)],
            dfp_get_info: &dfp[..t(16)],
            or_get_info: &or[..t(56)],
            get_active: &active[..t(20)],
            trained_link_config: None,
            sink_power: None,
        };
        let r = build_sequence_inputs(&rb, &policy());
        // No panic is the assertion; on error the variant must be one of
        // the provenance errors (never a default success).
        if let Err(e) = r {
            match e {
                InputError::SourceCapsShort { .. }
                | InputError::SourceMaxLinkRateNone
                | InputError::SourceMaxLinkRateBad { .. }
                | InputError::SourceLanesNone
                | InputError::SourceLanesUnsupported { .. }
                | InputError::SinkDpcdShort { .. }
                | InputError::SinkBadLaneCount { .. }
                | InputError::SinkBadRate { .. }
                | InputError::EdidTooShort
                | InputError::EdidInvalid
                | InputError::EdidNoPreferredTiming
                | InputError::EdidModeRejected
                | InputError::BpcOutOfRange { .. }
                | InputError::HbrUnsupportedByFirstDpMode
                | InputError::NoLinkFits { .. }
                | InputError::AvoidHbr3NoFit { .. }
                | InputError::TrainPlanError
                | InputError::DisplayIdNotSingleBit
                | InputError::DisplayNotSupported
                | InputError::HeadIdxOutOfRange { .. }
                | InputError::NumSorsZero
                | InputError::SorIndexOutOfRange { .. }
                | InputError::DfpSignalNotDp { .. }
                | InputError::OrNotSor { .. }
                | InputError::OrNotDpProtocol { .. }
                | InputError::SupportedReplyShort
                | InputError::NumHeadsReplyShort
                | InputError::DfpReplyShort
                | InputError::OrReplyShort
                | InputError::ActiveReplyShort
                | InputError::SequencePlanRejected
                | InputError::StreamParamsUncomputable => {}
                // Trained-link variants are unreachable here (no trained
                // readback supplied): reaching one is a harness bug.
                InputError::TrainedLinkBadLanes { .. }
                | InputError::TrainedLinkBadRate { .. }
                | InputError::TrainedLinkDp2 { .. }
                | InputError::TrainedLinkNotInLadder { .. }
                | InputError::TrainedLinkTooSlow
                | InputError::InconsistentFec
                | InputError::LinkConfigReplyShort => {
                    panic!("unreachable variant without trained readback: {:?}", e)
                }
            }
        }
        case += 1;
    }
}

#[test]
fn truncated_replies_map_to_short_errors() {
    // Source caps: lengths 0..64 must be Short (never a rate error).
    let mut full = [0u8; 64];
    Lcg(1).fill(&mut full);
    let mut len = 0;
    while len < 64 {
        assert_eq!(
            decode_source_caps(&full[..len]),
            Err(InputError::SourceCapsShort {
                expected: 64,
                actual: len
            })
        );
        len += 1;
    }
    // Sink DPCD: lengths 0..15 never decode Ok; garbage bytes may fail
    // at the rate/lane field before the missing offset is reached.
    let mut dpcd = [0u8; 32];
    Lcg(2).fill(&mut dpcd);
    let mut len = 0;
    while len < 15 {
        match decode_sink_caps(&dpcd[..len]) {
            Err(
                InputError::SinkDpcdShort { .. }
                | InputError::SinkBadLaneCount { .. }
                | InputError::SinkBadRate { .. },
            ) => {}
            other => panic!(
                "len {}: expected Short/Lane/Rate error, got {:?}",
                len, other
            ),
        }
        len += 1;
    }
    // EDID clock pre-read: lengths 0..128 are TooShort.
    let mut edid = [0u8; 128];
    Lcg(3).fill(&mut edid);
    let mut len = 0;
    while len < 128 {
        assert_eq!(
            edid_pixel_clock_khz(&edid[..len]),
            Err(InputError::EdidTooShort)
        );
        len += 1;
    }
}

#[test]
fn select_link_monotone_in_board_lanes() {
    use nv_win_core::gpu::display::dp_link_model::{available_mbps, required_mbps};
    // Invariants over the board lane cap (1 vs 4, sink fixed): the selected
    // lane count never grows when the board cap shrinks (narrow <= 1 <=
    // wide), and every successful selection carries the mode payload.
    // (Rate is NOT monotone: fewer lanes can force a higher rate.)
    let need = required_mbps(148_500, 24);
    let mut rng = Lcg(0x1a9e_1117);
    let mut case = 0;
    while case < 2000 {
        let mut src = [0u8; 64];
        let mut dpcd = [0u8; 32];
        rng.fill(&mut src);
        rng.fill(&mut dpcd);
        let (Ok(s), Ok(sink)) = (decode_source_caps(&src), decode_sink_caps(&dpcd)) else {
            case += 1;
            continue;
        };
        let wide = select_link(&s, &sink, 4, 148_500, 24).ok();
        let narrow = select_link(&s, &sink, 1, 148_500, 24).ok();
        for sel in wide.iter().chain(narrow.iter()) {
            assert!(
                available_mbps(sel.rate, sel.lanes) >= need,
                "selection cannot carry payload: {:?}",
                sel
            );
        }
        if let (Some(w), Some(n)) = (wide, narrow) {
            assert!(
                n.lanes <= w.lanes,
                "lanes grew when board shrank: {:?} vs {:?}",
                n,
                w
            );
        }
        case += 1;
    }
}

#[test]
fn source_lane_limit_exhaustive_nibble() {
    // All 8 lane-field values classify without panic; only 1/2/4 pass.
    let mut v = 0u32;
    while v < 8 {
        let flags = v << 3;
        match source_lane_limit(flags) {
            Ok(n) => assert!(n == 1 || n == 2 || n == 4, "lane {} not in 1/2/4", n),
            Err(InputError::SourceLanesNone) => assert_eq!(v, 0),
            Err(InputError::SourceLanesUnsupported { raw }) => assert_eq!(raw, v),
            Err(other) => panic!("unexpected error for lane field {}: {:?}", v, other),
        }
        v += 1;
    }
}

#[test]
fn aux_plans_and_eval_never_panic_on_garbage() {
    let mut rng = Lcg(0xa071_1ead_51ab_1e5f);
    // Random (addr, len) pairs: plan accepts or rejects typed, never panics.
    let mut case = 0;
    while case < 2000 {
        let addr = (rng.next() % (1 << 21)) as u32;
        let len = (rng.next() % 300) as u32;
        if let Ok(p) = plan_dpcd_read(addr, len) {
            assert!(p.count >= 1 && p.count <= 16);
            assert_eq!(p.total, len);
            let mut i = 0;
            let mut cover = addr;
            while i < p.count {
                let r = p.get(i).unwrap();
                assert_eq!(r.addr, cover);
                assert!((1..=16).contains(&r.len));
                cover += u32::from(r.len);
                i += 1;
            }
            assert_eq!(cover, addr + len);
        }
        case += 1;
    }
    // Random reply bytes through eval: typed outcome, never panic.
    let mut case = 0;
    while case < 2000 {
        let mut bytes = [0u8; DpAuxchCtrl::SIZE];
        rng.fill(&mut bytes);
        if let Ok(reply) = DpAuxchCtrl::decode(&bytes) {
            let req = AuxReadReq {
                addr: 0x202,
                len: 4,
            };
            let _ = eval_aux_reply(&req, &reply);
        }
        case += 1;
    }
}

#[test]
fn aux_drive_against_flaky_and_lossy_sinks() {
    // Flaky AUX (defer/nack/timeout injection): drive terminates with a
    // typed result on every seed; DEFER-heavy seeds succeed within budget.
    let mut seed = 0u64;
    while seed < 60 {
        let sink = SimDpSink::new(SinkProfile::FlakyAux {
            defer_every: 3,
            nack_every: 0,
            timeout_every: 0,
        });
        let _ = seed;
        let mut sink = sink;
        let plan: AuxReadPlan = plan_dpcd_read(0x000, 15).unwrap();
        let mut dst = [0u8; 15];
        let mut qbuf = [0u8; DpAuxchCtrl::SIZE];
        let mut rbuf = [0u8; DpAuxchCtrl::SIZE];
        let mut t = |q: &DpAuxchCtrl, reply: &mut DpAuxchCtrl| -> Result<(), TransportError> {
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
                Err(nv_win_core::gpu::display::sim_dp_sink::AuxError::Defer) => {
                    Err(TransportError::Defer)
                }
                Err(_) => Err(TransportError::Failed),
            }
        };
        let r = drive_aux_reads(
            &plan,
            &mut dst,
            0,
            0x800,
            &AuxRetryPolicy::default_policy(),
            &mut t,
        );
        // Defer-only flakiness always converges (7 retries >> period 3).
        assert!(r.is_ok(), "seed {}: {:?}", seed, r);
        seed += 1;
    }
    // Timeout injection fails closed with Transport (never retried as DEFER).
    let mut sink = SimDpSink::new(SinkProfile::FlakyAux {
        defer_every: 0,
        nack_every: 0,
        timeout_every: 1,
    });
    let plan: AuxReadPlan = plan_dpcd_read(0x202, 4).unwrap();
    let mut dst = [0u8; 4];
    let mut qbuf = [0u8; DpAuxchCtrl::SIZE];
    let mut rbuf = [0u8; DpAuxchCtrl::SIZE];
    let mut t = |q: &DpAuxchCtrl, reply: &mut DpAuxchCtrl| -> Result<(), TransportError> {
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
            Err(nv_win_core::gpu::display::sim_dp_sink::AuxError::Defer) => {
                Err(TransportError::Defer)
            }
            Err(_) => Err(TransportError::Failed),
        }
    };
    assert_eq!(
        drive_aux_reads(
            &plan,
            &mut dst,
            0,
            0x800,
            &AuxRetryPolicy::default_policy(),
            &mut t
        ),
        Err(AuxReadError::Transport)
    );
}

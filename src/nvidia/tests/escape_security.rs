//! Regression tests for `docs/ESCAPE_SECURITY_REVIEW.md` (F2-F4, F6, F9/F12).
//!
//! Each test encodes the secure contract and is `#[ignore]`d with its
//! finding ID until the corresponding fix lands. They fail today when
//! run with `--ignored` (verified at `53cb4966` + review branch).

use nv_win_abi::wddm::{
    esc_id, NvlEscapeHeader, RmAllocInlineHeader, NVL_ESC_CLIENT_SIGNATURE, NVL_ESC_SIGNATURE,
    NVL_ESC_VERSION_1_2, UMDRIVERPRIVATE_SIZE_582,
};
use nv_win_abi::{NvStatus, Wire};
use nv_win_core::gpu::gsp_pointer_controls::forwards_flat;
use nv_win_core::gpu::gsp_rpc::GspAbiVersion;
use nv_win_core::gpu::umd_submit_valid::SubmitValidator;
use nv_win_core::rmapi::{
    fill_gpu_mmu_caps, fill_query_segment4_header, fill_umdriver_private, RmServer,
};
use nv_win_core::wddm_state::{
    page_round_up_checked, validate_create_allocation_count, WddmAllocationDesc, WddmState,
    MAX_WDDM_ALLOCATIONS, MAX_WDDM_ALLOCATION_SIZE, MAX_WDDM_CREATE_ALLOCATION_COUNT,
};

/// F2: mutating and unknown commands must not be forwarded flat to
/// GSP-RM. Forwarding must be an allowlist, not the current denylist.
#[test]
fn f2_mutating_and_unknown_controls_never_forward_flat() {
    // NV2080_CTRL_CMD_PERF_LIMITS_SET_STATUS (mutating).
    assert!(!forwards_flat(GspAbiVersion::R620, 0x2080_e0af));
    // NV2080_CTRL_CMD_GR_SET_CTXSW_ZCULL_MODE (mutating).
    assert!(!forwards_flat(GspAbiVersion::R620, 0x2080_1208));
    // Unknown command in the 2080 family.
    assert!(!forwards_flat(GspAbiVersion::R620, 0x2080_ffff));
}

/// F3a: `h_client == 0` must not bypass ownership validation.
#[test]
fn f3_dispatch_control_params_rejects_zero_client() {
    let srv = RmServer::new();
    let st = srv.dispatch_control_params(None, 0, 0xDEAD_BEEF, 0x2080_e0af, &mut [0u8; 4]);
    assert_eq!(st, NvStatus::INVALID_CLIENT);
}

fn alloc_inline_escape(
    srv: &mut RmServer,
    h_root: u32,
    h_parent: u32,
    h_new: u32,
    class: u32,
) -> (u32, u32) {
    let mut buf = [0u8; 0x48];
    NvlEscapeHeader {
        signature: NVL_ESC_SIGNATURE,
        version: NVL_ESC_VERSION_1_2,
        size: 0x48,
        client_signature: NVL_ESC_CLIENT_SIGNATURE,
        escape_id: esc_id::RM_ALLOC_INLINE,
        reserved0: [0; 3],
        context_id: 0,
        reserved1: [0; 3],
    }
    .encode(&mut buf[..0x30])
    .unwrap();
    RmAllocInlineHeader {
        h_root,
        h_parent,
        h_new,
        class,
        params_size: 0,
        status: 0,
    }
    .encode(&mut buf[0x30..0x48])
    .unwrap();
    srv.dispatch_nvl_escape(None, &mut buf).unwrap();
    let resp = RmAllocInlineHeader::decode(&buf[0x30..0x48]).unwrap();
    (resp.h_root, resp.status)
}

/// F3b: a second root allocation reusing an existing client handle
/// value must be rejected, not installed as a duplicate.
#[test]
fn f3_duplicate_root_client_handle_is_rejected() {
    let mut srv = RmServer::new();
    let requested = 0xC1D0_0001;
    let (_, st1) = alloc_inline_escape(&mut srv, 0, 0, requested, 0x0000_0041);
    assert_eq!(st1, NvStatus::OK.0);
    let (_, st2) = alloc_inline_escape(&mut srv, 0, 0, requested, 0x0000_0041);
    assert_ne!(
        st2,
        NvStatus::OK.0,
        "duplicate client handle must be rejected"
    );
}

/// F3c: filling the shared object table as one client must not evict
/// another client's root allocation.
#[test]
fn f3_object_table_fill_does_not_evict_other_client() {
    let mut srv = RmServer::new();
    let (victim, st) = alloc_inline_escape(&mut srv, 0, 0, 0, 0x0000_0041);
    assert_eq!(st, NvStatus::OK.0);
    assert_ne!(victim, 0);
    let (_, st) = alloc_inline_escape(&mut srv, victim, victim, 0x9000, 0x0000_00de);
    assert_eq!(st, NvStatus::OK.0);
    let (attacker, st) = alloc_inline_escape(&mut srv, 0, 0, 0, 0x0000_0041);
    assert_eq!(st, NvStatus::OK.0);
    // Fill (and overflow) the shared 1024-entry object table as the
    // attacker. Individual late allocations may legitimately fail;
    // what must not happen is eviction of the victim client.
    for i in 0..1024u32 {
        let _ = alloc_inline_escape(&mut srv, attacker, attacker, 0x5000 + i, 0x0000_00de);
    }
    // Victim client must still be valid after the attacker filled (and
    // overflowed) the shared object table.
    let st = srv.dispatch_control_params(None, victim, victim, 0x2080_e0af, &mut [0u8; 4]);
    assert_eq!(st, NvStatus::OK);
}

/// Recording fake GSP-RM forwarder for the F2 forwarding-gate test.
struct RecFwd {
    calls: u32,
    last_fn: u32,
}

impl nv_win_core::rmapi::GspRpcForwarder for RecFwd {
    fn forward_rpc(&mut self, function: u32, _payload: &mut [u8]) -> Result<NvStatus, NvStatus> {
        self.calls += 1;
        self.last_fn = function;
        Ok(NvStatus::OK)
    }
}

fn control_inline_escape(h_client: u32, h_object: u32, cmd: u32) -> Vec<u8> {
    use nv_win_abi::wddm::RmControlInlineHeader;
    let mut buf = vec![0u8; 0x30 + RmControlInlineHeader::SIZE];
    NvlEscapeHeader {
        signature: NVL_ESC_SIGNATURE,
        version: NVL_ESC_VERSION_1_2,
        size: buf.len() as u32,
        client_signature: NVL_ESC_CLIENT_SIGNATURE,
        escape_id: esc_id::RM_CONTROL_INLINE,
        reserved0: [0; 3],
        context_id: 0,
        reserved1: [0; 3],
    }
    .encode(&mut buf[..0x30])
    .unwrap();
    RmControlInlineHeader {
        h_client,
        h_object,
        cmd,
        params_size: 0,
        status: 0,
    }
    .encode(&mut buf[0x30..])
    .unwrap();
    buf
}

/// F2 forwarding path: an allowlisted control forwards only with a
/// validated caller **and** an allowing hw_gate; mutating cmds, rejected
/// callers, and alloc escapes never forward.
#[test]
fn f2_forwarding_requires_allowlist_gate_and_validated_caller() {
    use nv_win_core::gpu::gsp_rpc::func as gsp_func;
    use nv_win_core::hw_gate::{Gate5Inputs, Gate5Stage};
    use nv_win_core::rmapi::dispatch_nvl_escape_with_gsp;

    let mut srv = RmServer::new();
    let (client, st) = alloc_inline_escape(&mut srv, 0, 0, 0, 0x0000_0041);
    assert_eq!(st, NvStatus::OK.0);
    assert_ne!(client, 0);
    let mut fwd = RecFwd {
        calls: 0,
        last_fn: 0,
    };
    // Allowlisted cmd (GPU_GET_NAME_STRING), gate deny-by-default: no forward.
    let mut buf = control_inline_escape(client, client, 0x2080_0110);
    dispatch_nvl_escape_with_gsp(&mut srv, None, Some(&mut fwd), &mut buf).unwrap();
    assert_eq!(fwd.calls, 0, "gate deny must block forwarding");
    // Open the gate: the same escape forwards exactly once as RM_CONTROL.
    srv.set_gsp_forward_gate_inputs(Gate5Inputs {
        opt_in_present: true,
        lock_clear: true,
        previous_boot_abrupt: false,
        crash_acknowledged: false,
        completed_stage: 0,
        attempted_this_load: false,
        requested_stage: Gate5Stage::RmOnly,
    });
    let mut buf = control_inline_escape(client, client, 0x2080_0110);
    dispatch_nvl_escape_with_gsp(&mut srv, None, Some(&mut fwd), &mut buf).unwrap();
    assert_eq!(fwd.calls, 1);
    assert_eq!(fwd.last_fn, gsp_func::GSP_RM_CONTROL);
    // Mutating cmd with the gate open: still never forwards.
    let mut buf = control_inline_escape(client, client, 0x2080_e0af);
    dispatch_nvl_escape_with_gsp(&mut srv, None, Some(&mut fwd), &mut buf).unwrap();
    assert_eq!(fwd.calls, 1, "non-allowlisted cmd must not forward");
    // Ownership-rejected caller (h_client=0): never forwards.
    let mut buf = control_inline_escape(0, client, 0x2080_0110);
    dispatch_nvl_escape_with_gsp(&mut srv, None, Some(&mut fwd), &mut buf).unwrap();
    assert_eq!(fwd.calls, 1, "ownership rejection must not forward");
    // Alloc escapes are never forwarded verbatim (handles unprovable).
    let mut srv2 = RmServer::new();
    let mut buf = vec![0u8; 0x48];
    NvlEscapeHeader {
        signature: NVL_ESC_SIGNATURE,
        version: NVL_ESC_VERSION_1_2,
        size: 0x48,
        client_signature: NVL_ESC_CLIENT_SIGNATURE,
        escape_id: esc_id::RM_ALLOC_INLINE,
        reserved0: [0; 3],
        context_id: 0,
        reserved1: [0; 3],
    }
    .encode(&mut buf[..0x30])
    .unwrap();
    RmAllocInlineHeader {
        h_root: 0,
        h_parent: 0,
        h_new: 0xC1D0_0001,
        class: 0x0000_0041,
        params_size: 0,
        status: 0,
    }
    .encode(&mut buf[0x30..0x48])
    .unwrap();
    dispatch_nvl_escape_with_gsp(&mut srv2, None, Some(&mut fwd), &mut buf).unwrap();
    assert_eq!(fwd.calls, 1, "alloc escapes must never forward");
}

/// F2 residual (dxgk.rs `0x2080_1802` -> live `0x2080_1823` forward):
/// the kernel consult composes allowlist + ownership + hw_gate, all
/// deny-by-default. Host-testable predicate half lives here; the kernel
/// site consults exactly these three public predicates.
///
/// Behaviour note (B ruling section 30): with the gate unset (today's
/// KMD state) the live forward is denied and nvml/nvidia-smi
/// BUS_GET_INFO queries receive `NOT_SUPPORTED` (ownership failure:
/// `INVALID_CLIENT`) in the escape status field with **no copy-back**
/// to the caller buffer (transport still SUCCESS) instead of live
/// GSP-RM values. The pre-ruling null-session OK + patched copy-back
/// behaviour is superseded by section 30 rules 1-3.
#[test]
fn f2_bus_get_info_v2_live_forward_requires_allowlist_gate_and_ownership() {
    use nv_win_core::gpu::gsp_pointer_controls::forwards_flat;
    use nv_win_core::gpu::gsp_rpc::GspAbiVersion;
    use nv_win_core::hw_gate::{Gate5Inputs, Gate5Stage};

    fn consult(srv: &RmServer, h_client: u32, h_object: u32) -> bool {
        forwards_flat(GspAbiVersion::R620, 0x2080_1823)
            && srv.client_object_valid(h_client, h_object)
            && srv.gsp_forward_gate_allows()
    }

    let mut srv = RmServer::new();
    let (client, st) = alloc_inline_escape(&mut srv, 0, 0, 0, 0x0000_0041);
    assert_eq!(st, NvStatus::OK.0);
    assert_ne!(client, 0);
    // Ownership predicate.
    assert!(srv.client_object_valid(client, client));
    assert!(!srv.client_object_valid(0, client));
    assert!(!srv.client_object_valid(client, 0xDEAD_BEEF));
    // Allowlist includes BUS_GET_INFO_V2; gate denies by default.
    assert!(forwards_flat(GspAbiVersion::R620, 0x2080_1823));
    assert!(!srv.gsp_forward_gate_allows());
    assert!(!consult(&srv, client, client), "gate deny must block");
    // Gate open: validated caller forwards; rejected caller never does.
    srv.set_gsp_forward_gate_inputs(Gate5Inputs {
        opt_in_present: true,
        lock_clear: true,
        previous_boot_abrupt: false,
        crash_acknowledged: false,
        completed_stage: 0,
        attempted_this_load: false,
        requested_stage: Gate5Stage::RmOnly,
    });
    assert!(consult(&srv, client, client));
    assert!(!consult(&srv, 0, client));
    assert!(!consult(&srv, client, 0xDEAD_BEEF));
}

/// F2 residual (admin.rs live forwards): the NvAdminDevice paths have
/// no client/object ownership to consult, so the discipline is
/// allowlist + hw_gate only, deny-by-default. Host-testable predicate:
/// `RmServer::admin_forward_allowed` (used by both admin.rs sites).
///
/// Behaviour note: until the KMD wires real Gate5Inputs, admin-device
/// BUS_GET_INFO_V2 and other previously-live admin controls resolve
/// locally (`dispatch_control_params`) instead of live GSP-RM values;
/// nvidia-smi/admin tooling sees model-local data or NOT_SUPPORTED /
/// INVALID_CLIENT, never an ungated live forward.
#[test]
fn f2_admin_forward_requires_allowlist_and_gate() {
    use nv_win_core::gpu::gsp_rpc::GspAbiVersion;
    use nv_win_core::hw_gate::{Gate5Inputs, Gate5Stage};

    let mut srv = RmServer::new();
    // Gate deny-by-default: even the allowlisted BUS_GET_INFO_V2 is denied.
    assert!(!srv.admin_forward_allowed(GspAbiVersion::R620, 0x2080_1823));
    assert!(!srv.admin_forward_allowed(GspAbiVersion::R620, 0x2080_0110));
    // Gate open: allowlisted cmds forward, mutating/unknown never do.
    srv.set_gsp_forward_gate_inputs(Gate5Inputs {
        opt_in_present: true,
        lock_clear: true,
        previous_boot_abrupt: false,
        crash_acknowledged: false,
        completed_stage: 0,
        attempted_this_load: false,
        requested_stage: Gate5Stage::RmOnly,
    });
    assert!(srv.admin_forward_allowed(GspAbiVersion::R620, 0x2080_1823));
    assert!(srv.admin_forward_allowed(GspAbiVersion::R620, 0x2080_0110));
    assert!(!srv.admin_forward_allowed(GspAbiVersion::R620, 0x2080_e0af));
    assert!(!srv.admin_forward_allowed(GspAbiVersion::R620, 0x2080_ffff));
    assert!(!srv.admin_forward_allowed(GspAbiVersion::R580, 0x2080_1208));
}

/// F4 (model layer): absurd allocation sizes must be rejected, not
/// accepted with a saturating-aligned size.
#[test]
fn f4_create_allocation_rejects_absurd_size() {
    let mut st = WddmState::new();
    let r = st.create_allocation(&WddmAllocationDesc {
        device_handle: 0,
        size: 1 << 62,
        alignment: 0x1000,
        prefer_vram: true,
        width: 0,
        height: 0,
        pitch: 0,
        format: 0,
    });
    assert_eq!(r, Err(NvStatus::INVALID_ARGUMENT));
}

/// F4 (kernel-seat arithmetic, pure helper): the page-round must
/// checked-add, never wrap, and must deny sizes above the largest
/// reported segment.
#[test]
fn f4_page_round_up_checked_rejects_overflow_and_oversize() {
    assert_eq!(page_round_up_checked(0), Ok(0x1000));
    assert_eq!(page_round_up_checked(1), Ok(0x1000));
    assert_eq!(page_round_up_checked(0x1000), Ok(0x1000));
    assert_eq!(page_round_up_checked(0x1001), Ok(0x2000));
    assert_eq!(
        page_round_up_checked(MAX_WDDM_ALLOCATION_SIZE),
        Ok(MAX_WDDM_ALLOCATION_SIZE)
    );
    assert_eq!(
        page_round_up_checked(MAX_WDDM_ALLOCATION_SIZE + 1),
        Err(NvStatus::INVALID_ARGUMENT)
    );
    // The review counterexample: `raw + 0xfff` overflows u64 here.
    assert_eq!(
        page_round_up_checked(0xFFFF_FFFF_FFFF_F001),
        Err(NvStatus::INVALID_ARGUMENT)
    );
    assert_eq!(
        page_round_up_checked(u64::MAX),
        Err(NvStatus::INVALID_ARGUMENT)
    );
}

/// F4 (model align-up): a size whose checked align-up overflows
/// must be rejected, not saturated.
#[test]
fn f4_create_allocation_rejects_overflowing_align_up() {
    let mut st = WddmState::new();
    let r = st.create_allocation(&WddmAllocationDesc {
        device_handle: 0,
        size: u64::MAX,
        alignment: 0x1000,
        prefer_vram: true,
        width: 0,
        height: 0,
        pitch: 0,
        format: 0,
    });
    assert_eq!(r, Err(NvStatus::INVALID_ARGUMENT));
}

/// F6: QueryAdapterInfo fills must zero the whole output buffer
/// (except fields documented as preserved).
#[test]
#[ignore = "F6"]
fn f6_query_adapter_fills_zero_the_output_buffer() {
    // fill_gpu_mmu_caps writes only the 0x18-byte struct.
    let mut mmu = [0xAAu8; 64];
    fill_gpu_mmu_caps(None, &mut mmu).unwrap();
    assert!(
        mmu[0x18..].iter().all(|&b| b == 0),
        "gpu mmu caps tail must be zeroed"
    );

    // fill_query_segment4_header leaves holes at +0x04 and +0x1c.
    let mut seg = [0xAAu8; 0x28];
    seg[0x20..0x28].copy_from_slice(&0x58u64.to_le_bytes());
    fill_query_segment4_header(&mut seg).unwrap();
    assert!(
        seg[0x04..0x08].iter().all(|&b| b == 0),
        "segment header +0x04 must be zeroed"
    );
    assert!(
        seg[0x1c..0x20].iter().all(|&b| b == 0),
        "segment header +0x1c must be zeroed"
    );

    // fill_umdriver_private_vram (non-compact) must zero holes.
    let mut out = vec![0xAAu8; UMDRIVERPRIVATE_SIZE_582];
    out[0x00..0x04].fill(0);
    out[0x0c..0x10].fill(0);
    fill_umdriver_private(None, 1, 0x0100, &mut out).unwrap();
    assert_eq!(
        out[0x9000], 0,
        "umdriverprivate hole at +0x9000 must be zeroed"
    );
}

/// F9/F12 (model layer): a full allocation table must produce an
/// error, not a phantom unstored handle.
#[test]
fn f9_wddm_state_rejects_allocation_when_table_full() {
    let mut st = WddmState::new();
    let desc = WddmAllocationDesc {
        device_handle: 0,
        size: 0x1000,
        alignment: 0x1000,
        prefer_vram: true,
        width: 0,
        height: 0,
        pitch: 0,
        format: 0,
    };
    for _ in 0..MAX_WDDM_ALLOCATIONS {
        assert!(st.create_allocation(&desc).is_ok());
    }
    assert_eq!(
        st.create_allocation(&desc),
        Err(NvStatus::INSUFFICIENT_RESOURCES)
    );
}

/// F9 (count bound): one `CreateAllocation` call must be capped at
/// the model table capacity before any allocation-info slice is formed.
#[test]
fn f9_validate_create_allocation_count_bounds() {
    assert_eq!(
        validate_create_allocation_count(0),
        Err(NvStatus::INVALID_ARGUMENT)
    );
    assert_eq!(validate_create_allocation_count(1), Ok(1));
    assert_eq!(
        validate_create_allocation_count(MAX_WDDM_CREATE_ALLOCATION_COUNT),
        Ok(MAX_WDDM_CREATE_ALLOCATION_COUNT as usize)
    );
    assert_eq!(
        validate_create_allocation_count(MAX_WDDM_CREATE_ALLOCATION_COUNT + 1),
        Err(NvStatus::INSUFFICIENT_RESOURCES)
    );
    assert_eq!(
        validate_create_allocation_count(u32::MAX),
        Err(NvStatus::INSUFFICIENT_RESOURCES)
    );
}

/// F9 (unwind primitive): destroying the created-set of a partially
/// failed multi-allocation create removes every entry it created,
/// skips unknown handles, and frees slots for reuse.
#[test]
fn f9_destroy_allocations_unwinds_created_set() {
    let mut st = WddmState::new();
    let desc = WddmAllocationDesc {
        device_handle: 0,
        size: 0x1000,
        alignment: 0x1000,
        prefer_vram: true,
        width: 0,
        height: 0,
        pitch: 0,
        format: 0,
    };
    let mut handles = [0u32; 3];
    for slot in &mut handles {
        *slot = st.create_allocation(&desc).unwrap().handle;
    }
    // Include an unknown handle: unwind must skip it, not fail.
    let mut created = [0u32; 4];
    created[..3].copy_from_slice(&handles);
    created[3] = 0xDEAD_BEEF;
    assert_eq!(st.destroy_allocations(&created), 3);
    for h in handles {
        assert!(st.describe_allocation(h).is_none());
    }
    assert!(st.create_allocation(&desc).is_ok());
}

/// F9 (unwind primitive): unregistering a validator allocation frees
/// its slot so a failed create leaves no stale ownership behind.
#[test]
fn f9_unregister_alloc_releases_validator_slot() {
    let mut v = SubmitValidator::with_reference_caps();
    for i in 0..64u32 {
        assert_eq!(v.register_alloc(1000 + i), Ok(()));
    }
    // Table full: a 65th distinct handle fails closed.
    assert!(v.register_alloc(9999).is_err());
    assert!(v.unregister_alloc(1000));
    assert!(!v.unregister_alloc(1000));
    assert!(!v.unregister_alloc(0));
    assert_eq!(v.register_alloc(9999), Ok(()));
}

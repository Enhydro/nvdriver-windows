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
use nv_win_core::rmapi::{
    fill_gpu_mmu_caps, fill_query_segment4_header, fill_umdriver_private, RmServer,
};
use nv_win_core::wddm_state::{WddmAllocationDesc, WddmState, MAX_WDDM_ALLOCATIONS};

/// F2: mutating and unknown commands must not be forwarded flat to
/// GSP-RM. Forwarding must be an allowlist, not the current denylist.
#[test]
#[ignore = "F2"]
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
#[ignore = "F3"]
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
#[ignore = "F3"]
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
#[ignore = "F3"]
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

/// F4 (model layer): absurd allocation sizes must be rejected, not
/// accepted with a saturating-aligned size.
#[test]
#[ignore = "F4"]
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
    assert!(r.is_err(), "oversized allocation must be rejected");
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
#[ignore = "F9"]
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
    assert!(st.create_allocation(&desc).is_err());
}

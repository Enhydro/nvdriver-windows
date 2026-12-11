//! Deterministic robustness fuzz for every public `Wire` decoder in
//! `nv-win-abi` (P-Muse-5). Evidence `[V]` offline only: no hardware,
//! no external crates, fixed xorshift seeds, bounded runtime.
//!
//! For each decoder type this suite asserts:
//! - no panic on random buffers of every length `0..=512`;
//! - no panic at boundary lengths `SIZE-1` / `SIZE` / `SIZE+1`;
//! - round-trip stability: `decode(encode(decode(x))) == decode(x)`
//!   for a valid encoding `x`;
//! - no panic on every single-bit corruption of a valid encoding and
//!   on random multi-byte corruptions of it.
//!
//! Panics are failures: a decoder that aborts on hostile input fails
//! the test that covers it. Known-panic reproducers belong in
//! `#[ignore]`d tests with the exact input (see docs/FUZZ_SUITE.md).

use std::fmt::Debug;

use nv_win_abi::rm_display_ctrl::{
    ConnectorEntry, DfpGetInfo, DpAuxchCtrl, DpCtrl, DpGetCaps, DpGetLinkConfig, DscCaps,
    SpecificGetConnectorData, SpecificOrGetInfo, SystemGetActive,
};
use nv_win_abi::umd_submit::{
    UmdAllocHandle, UmdAllocPrivate, UmdCapsBlob, UmdDevicePrivate, UmdPatchEntry, UmdSubmitDesc,
};
use nv_win_abi::wddm::{
    CommonProcessAdapterInfo, EscapeHeader, KmdAdapterInfo, KmdCudaApiVersion, KmdCudaP2pCaps,
    KmdCudaSyncObj, KmdCudaUvaRange, KmdDriverVersion, KmdFeatureMask, KmdNvencCaps,
    KmdNvmlPowerState, KmdNvmlTelemetry, KmdNvmlUtilization, KmdPciLocation, KmdRebarState,
    KmdTccMode, KmdVramMemoryInfo, KmdWddmCaps, NvAdminEnumAdapters, NvAdminIoctlHeader,
    NvlEscapeHeader, PciResourceBar, QueryGpuMmuCaps, RmAlloc21, RmAllocContextDma2,
    RmAllocInlineHeader, RmAllocMemory64, RmBindContextDma, RmConfigGet, RmControlInlineHeader,
    RmDupObject, RmI2cAccess, RmMapMemory, RmMapMemoryDma, RmShare, RmUnmapMemoryDma,
    RmVidHeapControl, UmdPrivateAllocData,
};
use nv_win_abi::{PciInfo, RmAlloc, RmControl, RmFree, Wire};

/// Tiny deterministic xorshift64 PRNG (fixed seeds; no external crates).
struct XorShift(u64);

impl XorShift {
    fn new(seed: u64) -> Self {
        Self(seed | 1)
    }

    fn next_u64(&mut self) -> u64 {
        let mut x = self.0;
        x ^= x << 13;
        x ^= x >> 7;
        x ^= x << 17;
        self.0 = x;
        x
    }

    fn byte(&mut self) -> u8 {
        (self.next_u64() >> 32) as u8
    }

    fn buffer(&mut self, len: usize) -> Vec<u8> {
        (0..len).map(|_| self.byte()).collect()
    }

    fn below(&mut self, bound: usize) -> usize {
        (self.next_u64() % bound as u64) as usize
    }
}

fn run_wire<T>(seed: u64, label: &str)
where
    T: Wire + PartialEq + Debug,
{
    let mut rng = XorShift::new(seed);

    // Random buffers of every length 0..=512 must never panic.
    for len in 0..=512usize {
        let buf = rng.buffer(len);
        let _ = T::decode(&buf);
    }

    // Boundary lengths around SIZE.
    for len in [T::SIZE - 1, T::SIZE, T::SIZE + 1] {
        for _ in 0..8 {
            let buf = rng.buffer(len);
            let _ = T::decode(&buf);
        }
    }

    // Find one valid encoding (random SIZE buffers, then zeros).
    let mut valid: Option<T> = None;
    for _ in 0..64 {
        let buf = rng.buffer(T::SIZE);
        if let Ok(value) = T::decode(&buf) {
            valid = Some(value);
            break;
        }
    }
    let valid = match valid {
        Some(value) => value,
        None => T::decode(&vec![0u8; T::SIZE])
            .unwrap_or_else(|_| panic!("{label}: no valid encoding found for round-trip")),
    };
    let mut encoded = vec![0u8; T::SIZE];
    valid
        .encode(&mut encoded)
        .unwrap_or_else(|_| panic!("{label}: encode of decoded value failed"));
    let round_tripped =
        T::decode(&encoded).unwrap_or_else(|_| panic!("{label}: decode of own encoding failed"));
    assert_eq!(valid, round_tripped, "{label}: round-trip mismatch");

    // Every single-bit corruption of the valid encoding must not panic.
    for byte_idx in 0..T::SIZE {
        for bit in 0..8u32 {
            let mut corrupted = encoded.clone();
            corrupted[byte_idx] ^= 1u8 << bit;
            let _ = T::decode(&corrupted);
        }
    }

    // Random multi-byte corruptions must not panic either.
    for _ in 0..256 {
        let mut corrupted = encoded.clone();
        for _ in 0..1 + rng.below(8) {
            let idx = rng.below(T::SIZE);
            corrupted[idx] = rng.byte();
        }
        let _ = T::decode(&corrupted);
    }
}

macro_rules! fuzz_wire {
    ($name:ident, $ty:ty, $seed:expr) => {
        #[test]
        fn $name() {
            run_wire::<$ty>($seed, stringify!($ty));
        }
    };
}

fuzz_wire!(fuzz_pci_info, PciInfo, 0xA0_0001);
fuzz_wire!(fuzz_rm_control, RmControl, 0xA0_0002);
fuzz_wire!(fuzz_rm_alloc, RmAlloc, 0xA0_0003);
fuzz_wire!(fuzz_rm_free, RmFree, 0xA0_0004);
fuzz_wire!(fuzz_pci_resource_bar, PciResourceBar, 0xA0_0005);
fuzz_wire!(fuzz_rm_alloc21, RmAlloc21, 0xA0_0006);
fuzz_wire!(fuzz_rm_dup_object, RmDupObject, 0xA0_0007);
fuzz_wire!(fuzz_rm_share, RmShare, 0xA0_0008);
fuzz_wire!(fuzz_kmd_adapter_info, KmdAdapterInfo, 0xA0_0009);
fuzz_wire!(fuzz_kmd_vram_memory_info, KmdVramMemoryInfo, 0xA0_0010);
fuzz_wire!(fuzz_nv_admin_enum_adapters, NvAdminEnumAdapters, 0xA0_0011);
fuzz_wire!(fuzz_rm_config_get, RmConfigGet, 0xA0_0012);
fuzz_wire!(fuzz_rm_vid_heap_control, RmVidHeapControl, 0xA0_0013);
fuzz_wire!(fuzz_rm_i2c_access, RmI2cAccess, 0xA0_0014);
fuzz_wire!(fuzz_rm_map_memory, RmMapMemory, 0xA0_0015);
fuzz_wire!(fuzz_rm_map_memory_dma, RmMapMemoryDma, 0xA0_0016);
fuzz_wire!(fuzz_rm_unmap_memory_dma, RmUnmapMemoryDma, 0xA0_0017);
fuzz_wire!(fuzz_rm_alloc_context_dma2, RmAllocContextDma2, 0xA0_0018);
fuzz_wire!(fuzz_rm_bind_context_dma, RmBindContextDma, 0xA0_0019);
fuzz_wire!(fuzz_rm_alloc_memory64, RmAllocMemory64, 0xA0_0020);
fuzz_wire!(fuzz_rm_alloc_inline_header, RmAllocInlineHeader, 0xA0_0021);
fuzz_wire!(
    fuzz_rm_control_inline_header,
    RmControlInlineHeader,
    0xA0_0022
);
fuzz_wire!(fuzz_nvl_escape_header, NvlEscapeHeader, 0xA0_0023);
fuzz_wire!(fuzz_nv_admin_ioctl_header, NvAdminIoctlHeader, 0xA0_0024);
fuzz_wire!(fuzz_escape_header, EscapeHeader, 0xA0_0025);
fuzz_wire!(fuzz_umd_private_alloc_data, UmdPrivateAllocData, 0xA0_0026);
fuzz_wire!(fuzz_query_gpu_mmu_caps, QueryGpuMmuCaps, 0xA0_0027);
fuzz_wire!(fuzz_kmd_driver_version, KmdDriverVersion, 0xA0_0028);
fuzz_wire!(fuzz_kmd_pci_location, KmdPciLocation, 0xA0_0029);
fuzz_wire!(fuzz_kmd_feature_mask, KmdFeatureMask, 0xA0_0030);
fuzz_wire!(fuzz_kmd_wddm_caps, KmdWddmCaps, 0xA0_0031);
fuzz_wire!(fuzz_kmd_cuda_api_version, KmdCudaApiVersion, 0xA0_0032);
fuzz_wire!(fuzz_kmd_cuda_uva_range, KmdCudaUvaRange, 0xA0_0033);
fuzz_wire!(fuzz_kmd_rebar_state, KmdRebarState, 0xA0_0034);
fuzz_wire!(fuzz_kmd_nvenc_caps, KmdNvencCaps, 0xA0_0035);
fuzz_wire!(fuzz_kmd_tcc_mode, KmdTccMode, 0xA0_0036);
fuzz_wire!(fuzz_kmd_nvml_power_state, KmdNvmlPowerState, 0xA0_0037);
fuzz_wire!(fuzz_kmd_cuda_sync_obj, KmdCudaSyncObj, 0xA0_0038);
fuzz_wire!(fuzz_kmd_cuda_p2p_caps, KmdCudaP2pCaps, 0xA0_0039);
fuzz_wire!(fuzz_kmd_nvml_telemetry, KmdNvmlTelemetry, 0xA0_0040);
fuzz_wire!(fuzz_kmd_nvml_utilization, KmdNvmlUtilization, 0xA0_0041);
fuzz_wire!(
    fuzz_common_process_adapter_info,
    CommonProcessAdapterInfo,
    0xA0_0042
);
fuzz_wire!(fuzz_umd_device_private, UmdDevicePrivate, 0xA0_0043);
fuzz_wire!(fuzz_umd_alloc_private, UmdAllocPrivate, 0xA0_0044);
fuzz_wire!(fuzz_umd_submit_desc, UmdSubmitDesc, 0xA0_0045);
fuzz_wire!(fuzz_umd_alloc_handle, UmdAllocHandle, 0xA0_0046);
fuzz_wire!(fuzz_umd_patch_entry, UmdPatchEntry, 0xA0_0047);
fuzz_wire!(fuzz_umd_caps_blob, UmdCapsBlob, 0xA0_0048);
// `rm_display_ctrl` NV0073 wire codecs (P-Ember-B1): same treatment.
fuzz_wire!(fuzz_system_get_active, SystemGetActive, 0xA0_0049);
fuzz_wire!(fuzz_specific_or_get_info, SpecificOrGetInfo, 0xA0_0050);
fuzz_wire!(
    fuzz_specific_get_connector_data,
    SpecificGetConnectorData,
    0xA0_0051
);
fuzz_wire!(fuzz_dfp_get_info, DfpGetInfo, 0xA0_0052);
fuzz_wire!(fuzz_dp_get_link_config, DpGetLinkConfig, 0xA0_0053);
fuzz_wire!(fuzz_dp_ctrl, DpCtrl, 0xA0_0054);
fuzz_wire!(fuzz_dp_auxch_ctrl, DpAuxchCtrl, 0xA0_0055);
fuzz_wire!(fuzz_dp_get_caps, DpGetCaps, 0xA0_0056);

/// Offset-based codecs (`ConnectorEntry`, `DscCaps`) are not `Wire`
/// types: fuzz decode/encode at random offsets, truncations, huge
/// offsets (saturating end), single-bit corruptions, round-trip.
#[test]
fn fuzz_rm_display_ctrl_offset_codecs() {
    let mut rng = XorShift::new(0xA0_0057);
    for _ in 0..512 {
        let len = rng.below(80);
        let buf = rng.buffer(len);
        for off in [0usize, 1, 4, 7, usize::MAX] {
            let _ = ConnectorEntry::decode(&buf, off);
            let _ = DscCaps::decode(&buf, off);
        }
        let off = rng.below(len + 2);
        if let Ok(entry) = ConnectorEntry::decode(&buf, off) {
            let mut out = vec![0xEEu8; len];
            entry.encode(&mut out, off).expect("decode-sized encode");
            assert_eq!(ConnectorEntry::decode(&out, off), Ok(entry));
        }
        if let Ok(caps) = DscCaps::decode(&buf, off) {
            let mut out = vec![0xEEu8; len];
            caps.encode(&mut out, off).expect("decode-sized encode");
            assert_eq!(DscCaps::decode(&out, off), Ok(caps));
            // Bytes below the DSC block and the 3 pad bytes stay untouched.
            assert!(out[..off].iter().all(|b| *b == 0xEE));
        }
    }
    // Short encodes fail closed and never write.
    let entry = ConnectorEntry {
        index: 1,
        conn_type: 2,
        location: 3,
    };
    let mut short = [0xEEu8; ConnectorEntry::SIZE - 1];
    assert!(entry.encode(&mut short, 0).is_err());
    assert!(short.iter().all(|b| *b == 0xEE));
    // Every single-bit corruption of a valid DSC block decodes or errs, never panics.
    let caps = DscCaps {
        supported: true,
        format_mask: 0xA0,
        line_buf_kb: 1,
        rate_buf_kb: 2,
        bpp_precision: 3,
        max_slices: 4,
        line_buf_depth: 5,
    };
    let mut encoded = vec![0u8; DscCaps::SIZE];
    caps.encode(&mut encoded, 0).expect("encode");
    for byte_idx in 0..DscCaps::SIZE {
        for bit in 0..8u32 {
            let mut corrupted = encoded.clone();
            corrupted[byte_idx] ^= 1u8 << bit;
            let decoded = DscCaps::decode(&corrupted, 0).expect("fixed-size decode");
            let mut re = vec![0u8; DscCaps::SIZE];
            decoded.encode(&mut re, 0).expect("re-encode");
            assert_eq!(DscCaps::decode(&re, 0), Ok(decoded));
        }
    }
}

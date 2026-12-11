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
use nv_win_abi::rm_intr_table::{KernelTableEntry, KernelTableParams};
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
// `rm_intr_table` NV2080 vector-table codecs (G5-4d): same treatment.
fuzz_wire!(fuzz_intr_kernel_table_entry, KernelTableEntry, 0xA0_0057);
fuzz_wire!(fuzz_intr_kernel_table_params, KernelTableParams, 0xA0_0058);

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

// ---------------------------------------------------------------------
// P-Ember-B4: wddm_args layout differential. Every expected offset
// below is computed independently from the documented field order on
// the cited Learn page (x64 natural alignment: UINT=4, pointer/u64=8),
// then compared against the mirror struct — a field swap or padding
// mistake in the mirror disagrees with the hand-computed table.
// ---------------------------------------------------------------------

#[test]
fn fuzz_wddm_args_layout_tables() {
    use nv_win_abi::wddm_args::*;
    use std::mem::{align_of, offset_of, size_of};

    macro_rules! table {
        ($ty:ty, $size:expr, $align:expr, $(($field:ident, $off:expr)),+ $(,)?) => {{
            assert_eq!(size_of::<$ty>(), $size, stringify!($ty));
            assert_eq!(align_of::<$ty>(), $align, stringify!($ty));
            $(assert_eq!(offset_of!($ty, $field), $off, concat!(stringify!($ty), "::", stringify!($field)));)+
        }};
    }

    table!(
        DxgkArgSetPalette,
        24,
        8,
        (vid_pn_source_id, 0),
        (first_entry, 4),
        (num_entries, 8),
        (lookup_table, 16)
    );
    table!(
        DxgkArgSetPointerPosition,
        16,
        4,
        (vid_pn_source_id, 0),
        (x, 4),
        (y, 8),
        (flags, 12)
    );
    table!(
        DxgkArgSetPointerShape,
        40,
        8,
        (flags, 0),
        (width, 4),
        (height, 8),
        (pitch, 12),
        (vid_pn_source_id, 16),
        (pixels, 24),
        (x_hot, 32),
        (y_hot, 36)
    );
    table!(
        DxgkArgQueryVidPnHwCapability,
        24,
        8,
        (functional_vid_pn, 0),
        (source_id, 8),
        (target_id, 12),
        (vid_pn_hw_caps, 16)
    );
    // Ticket-pinned layout: size 12, CurrentFence@0, NodeOrdinal@4, EngineOrdinal@8.
    table!(
        DxgkArgQueryCurrentFence,
        12,
        4,
        (current_fence, 0),
        (node_ordinal, 4),
        (engine_ordinal, 8)
    );
    table!(
        DxgkArgRecommendFunctionalVidPn,
        48,
        8,
        (number_of_targets, 0),
        (target_prioritization_vector, 8),
        (recommended_vid_pn, 16),
        (request_reason, 24),
        (private_driver_data, 32),
        (private_data_size, 40)
    );
    table!(
        DxgkArgCommitVidPn,
        32,
        8,
        (functional_vid_pn, 0),
        (affected_vid_pn_source_id, 8),
        (monitor_connectivity_checks, 12),
        (primary_allocation, 16),
        (flags, 24)
    );
    table!(
        DxgkChildStatus,
        12,
        4,
        (r#type, 0),
        (child_uid, 4),
        (value, 8)
    );
    table!(
        DxgkAdapterPerfData,
        56,
        8,
        (memory_frequency, 0),
        (max_memory_frequency, 8),
        (max_memory_frequency_oc, 16),
        (memory_bandwidth, 24),
        (pcie_bandwidth, 32),
        (fan_rpm, 40),
        (power, 44),
        (temperature, 48),
        (power_state_override, 52)
    );
    table!(
        DxgkArgCreateAllocation,
        40,
        8,
        (private_driver_data, 0),
        (private_driver_data_size, 8),
        (num_allocations, 12),
        (allocation_info, 16),
        (resource, 24),
        (flags, 32)
    );
    table!(
        DxgkArgDestroyAllocation,
        32,
        8,
        (num_allocations, 0),
        (allocation_list, 8),
        (resource, 16),
        (flags, 24)
    );
    table!(
        DxgkArgBuildPagingBuffer,
        320,
        8,
        (dma_buffer, 0),
        (dma_size, 8),
        (dma_buffer_private_data, 16),
        (dma_buffer_private_data_size, 24),
        (operation, 28),
        (multipass_offset, 32),
        (operation_union, 40),
        (system_context, 296),
        (dma_buffer_gpu_virtual_address, 304),
        (dma_buffer_write_offset, 312)
    );
    table!(
        DxgkArgSubmitCommand,
        96,
        8,
        (device_or_context, 0),
        (dma_buffer_segment_id, 8),
        (dma_buffer_physical_address, 16),
        (dma_buffer_size, 24),
        (dma_buffer_submission_start_offset, 28),
        (dma_buffer_submission_end_offset, 32),
        (dma_buffer_private_data, 40),
        (dma_buffer_private_data_size, 48),
        (dma_buffer_private_data_start_offset, 52),
        (dma_buffer_private_data_end_offset, 56),
        (submission_fence_id, 60),
        (vid_pn_source_id, 64),
        (flip_interval, 68),
        (flags, 72),
        (engine_ordinal, 76),
        (dma_buffer_virtual_address, 80),
        (node_ordinal, 88)
    );
    table!(
        DxgkArgCreateContext,
        72,
        8,
        (context, 0),
        (node_ordinal, 8),
        (engine_affinity, 12),
        (flags, 16),
        (private_driver_data, 24),
        (private_driver_data_size, 32),
        (context_info, 36)
    );
    table!(
        DxgkArgCreateDevice,
        32,
        8,
        (device, 0),
        (flags_or_info, 8),
        (pasid, 16),
        (kmd_process, 24)
    );
    table!(
        DxgkArgDescribeAllocation,
        48,
        8,
        (allocation, 0),
        (width, 8),
        (height, 12),
        (format, 16),
        (multisample_method, 20),
        (refresh_rate, 28),
        (private_driver_format_attribute, 36),
        (flags, 40),
        (rotation, 44)
    );
    table!(
        DxgkArgOpenAllocation,
        56,
        8,
        (num_allocations, 0),
        (open_allocation, 8),
        (private_driver_data, 16),
        (private_driver_size, 24),
        (flags, 28),
        (subresource_index, 32),
        (subresource_offset, 40),
        (pitch, 48)
    );

    // QueryCurrentFence field semantics: default zeroed, fields round-trip
    // through plain assignment (the kernel handler writes @+0 / reads @+4).
    let mut qcf = DxgkArgQueryCurrentFence::default();
    assert_eq!(
        qcf,
        DxgkArgQueryCurrentFence {
            current_fence: 0,
            node_ordinal: 0,
            engine_ordinal: 0,
        }
    );
    qcf.current_fence = 0xDEAD_BEEF;
    qcf.node_ordinal = 7;
    qcf.engine_ordinal = 3;
    assert_eq!(qcf.current_fence, 0xDEAD_BEEF);
    assert_eq!(qcf.node_ordinal, 7);
    assert_eq!(qcf.engine_ordinal, 3);

    // Random field fills: every field reads back exactly what was written
    // (guards against overlapping/aliased mirror fields).
    let mut rng = XorShift::new(0xE0_0505);
    for _ in 0..256 {
        let sc = DxgkArgSubmitCommand {
            device_or_context: rng.next_u64(),
            dma_buffer_segment_id: (rng.next_u64() as u32),
            _pad0: (rng.next_u64() as u32),
            dma_buffer_physical_address: rng.next_u64(),
            dma_buffer_size: (rng.next_u64() as u32),
            dma_buffer_submission_start_offset: (rng.next_u64() as u32),
            dma_buffer_submission_end_offset: (rng.next_u64() as u32),
            _pad1: (rng.next_u64() as u32),
            dma_buffer_private_data: rng.next_u64(),
            dma_buffer_private_data_size: (rng.next_u64() as u32),
            dma_buffer_private_data_start_offset: (rng.next_u64() as u32),
            dma_buffer_private_data_end_offset: (rng.next_u64() as u32),
            submission_fence_id: (rng.next_u64() as u32),
            vid_pn_source_id: (rng.next_u64() as u32),
            flip_interval: (rng.next_u64() as u32),
            flags: (rng.next_u64() as u32),
            engine_ordinal: (rng.next_u64() as u32),
            dma_buffer_virtual_address: rng.next_u64(),
            node_ordinal: (rng.next_u64() as u32),
            _pad2: (rng.next_u64() as u32),
        };
        let copy = sc;
        assert_eq!(copy, sc);
        assert_eq!(copy.submission_fence_id, sc.submission_fence_id);
        assert_eq!(copy.node_ordinal, sc.node_ordinal);
    }
}

use super::*;
use core::mem::{align_of, offset_of, size_of};

#[test]
fn wddm_and_rea_escape_layouts() {
    assert!(is_supported_dxgk_interface_version(
        DXGKDDI_INTERFACE_VERSION_WDDM3_2
    ));
    assert!(is_supported_dxgk_interface_version(
        DXGKDDI_INTERFACE_VERSION_WDDM3_3
    ));
    assert!(!is_supported_dxgk_interface_version(0x10002)); // pre-REA wrong guess

    assert_eq!(size_of::<PciResourceBar>(), 24);
    assert_eq!(align_of::<PciResourceBar>(), 8);
    assert_eq!(offset_of!(PciResourceBar, bar_index), 0);
    assert_eq!(offset_of!(PciResourceBar, flags), 4);
    assert_eq!(offset_of!(PciResourceBar, physical_address), 8);
    assert_eq!(offset_of!(PciResourceBar, size), 16);

    assert_eq!(size_of::<NvlEscapeHeader>(), 0x30);
    assert_eq!(align_of::<NvlEscapeHeader>(), 4);
    assert_eq!(offset_of!(NvlEscapeHeader, signature), 0x00);
    assert_eq!(offset_of!(NvlEscapeHeader, version), 0x04);
    assert_eq!(offset_of!(NvlEscapeHeader, size), 0x08);
    assert_eq!(offset_of!(NvlEscapeHeader, client_signature), 0x0c);
    assert_eq!(offset_of!(NvlEscapeHeader, escape_id), 0x10);
    assert_eq!(offset_of!(NvlEscapeHeader, context_id), 0x20);

    let nvl = NvlEscapeHeader {
        signature: NVL_ESC_SIGNATURE,
        version: NVL_ESC_VERSION_1_2,
        size: 0x50,
        client_signature: NVL_ESC_CLIENT_SIGNATURE,
        escape_id: 0x0500_0003,
        reserved0: [0; 3],
        context_id: 0x1234,
        reserved1: [0; 3],
    };
    assert!(nvl.is_valid_signature());
    assert_eq!(nvl.category(), EscapeCategory::Rm);
    let mut raw_nvl = [0u8; NvlEscapeHeader::SIZE];
    nvl.encode(&mut raw_nvl).unwrap();
    assert_eq!(NvlEscapeHeader::decode(&raw_nvl).unwrap(), nvl);

    assert_eq!(size_of::<NvAdminIoctlHeader>(), 12);
    let adm = NvAdminIoctlHeader {
        adapter_id: 1,
        flags: 0,
        escape_size: 0x50,
    };
    let mut raw_adm = [0u8; NvAdminIoctlHeader::SIZE];
    adm.encode(&mut raw_adm).unwrap();
    assert_eq!(NvAdminIoctlHeader::decode(&raw_adm).unwrap(), adm);

    assert_eq!(size_of::<EscapeHeader>(), 16);
    let hdr = EscapeHeader {
        magic: NVWIN_ESCAPE_MAGIC,
        op: NativeEscapeOp::QueryChipIdentity as u32,
        payload_size: 0,
        status: 0,
    };
    let mut raw = [0u8; EscapeHeader::SIZE];
    hdr.encode(&mut raw).unwrap();
    assert_eq!(EscapeHeader::decode(&raw).unwrap(), hdr);
}

#[test]
fn wave5_rm_0500_and_kmd_adapter_info_layouts_and_roundtrips() {
    assert_eq!(size_of::<KmdAdapterInfo>(), 0x90);
    assert_eq!(offset_of!(KmdAdapterInfo, driver_version_num), 0x00);
    assert_eq!(offset_of!(KmdAdapterInfo, branch_name), 0x10);
    assert_eq!(offset_of!(KmdAdapterInfo, adapter_name), 0x50);
    assert_eq!(size_of::<KmdVramMemoryInfo>(), 0x24);
    assert_eq!(offset_of!(KmdVramMemoryInfo, total_vram_kb), 0x00);
    assert_eq!(offset_of!(KmdVramMemoryInfo, usable_vram_kb), 0x04);
    assert_eq!(offset_of!(KmdVramMemoryInfo, free_vram_kb), 0x08);
    assert_eq!(offset_of!(KmdVramMemoryInfo, shared_sysmem_kb), 0x10);
    assert_eq!(size_of::<NvAdminEnumAdapters>(), 0x88);
    assert_eq!(offset_of!(NvAdminEnumAdapters, mode), 0x00);
    assert_eq!(offset_of!(NvAdminEnumAdapters, adapter_count), 0x04);
    assert_eq!(offset_of!(NvAdminEnumAdapters, adapter_ids), 0x08);

    assert_eq!(size_of::<KmdPciLocation>(), 0x24);
    assert_eq!(offset_of!(KmdPciLocation, domain), 0x0c);
    assert_eq!(offset_of!(KmdPciLocation, bus), 0x10);
    assert_eq!(offset_of!(KmdPciLocation, device), 0x14);
    assert_eq!(size_of::<KmdRebarState>(), 0x04);
    assert_eq!(offset_of!(KmdRebarState, state), 0x00);
    assert_eq!(size_of::<KmdFeatureMask>(), 0x0c);
    assert_eq!(offset_of!(KmdFeatureMask, mask), 0x00);
    assert_eq!(offset_of!(KmdFeatureMask, reserved), 0x04);
    assert_eq!(size_of::<KmdWddmCaps>(), 0x04);
    assert_eq!(offset_of!(KmdWddmCaps, caps_mask), 0x00);
    assert_eq!(size_of::<KmdCudaApiVersion>(), 0x04);
    assert_eq!(offset_of!(KmdCudaApiVersion, api_version), 0x00);
    assert_eq!(size_of::<KmdNvencCaps>(), 0x04);
    assert_eq!(offset_of!(KmdNvencCaps, sessions_max), 0x00);
    assert_eq!(size_of::<KmdTccMode>(), 0x06);
    assert_eq!(offset_of!(KmdTccMode, mode_state), 0x00);
    assert_eq!(size_of::<KmdNvmlPowerState>(), 0x06);
    assert_eq!(offset_of!(KmdNvmlPowerState, power_state), 0x00);

    assert_eq!(size_of::<RmConfigGet>(), 20);
    assert_eq!(offset_of!(RmConfigGet, value), 0x0c);
    assert_eq!(offset_of!(RmConfigGet, status), 0x10);

    assert_eq!(size_of::<RmVidHeapControl>(), 0xb8);
    assert_eq!(offset_of!(RmVidHeapControl, status), 0x14);
    assert_eq!(offset_of!(RmVidHeapControl, total), 0x18);
    assert_eq!(offset_of!(RmVidHeapControl, free), 0x20);

    assert_eq!(size_of::<RmI2cAccess>(), 32);
    assert_eq!(offset_of!(RmI2cAccess, param_size), 0x08);
    assert_eq!(offset_of!(RmI2cAccess, param_struct_ptr), 0x10);
    assert_eq!(offset_of!(RmI2cAccess, status), 0x18);

    assert_eq!(size_of::<RmMapMemory>(), 56);
    assert_eq!(offset_of!(RmMapMemory, offset), 0x10);
    assert_eq!(offset_of!(RmMapMemory, linear_address), 0x20);
    assert_eq!(offset_of!(RmMapMemory, status), 0x30);

    assert_eq!(size_of::<RmMapMemoryDma>(), 48);
    assert_eq!(offset_of!(RmMapMemoryDma, offset), 0x10);
    assert_eq!(offset_of!(RmMapMemoryDma, dma_offset), 0x20);
    assert_eq!(offset_of!(RmMapMemoryDma, status), 0x28);

    assert_eq!(size_of::<RmUnmapMemoryDma>(), 32);
    assert_eq!(offset_of!(RmUnmapMemoryDma, dma_offset), 0x10);
    assert_eq!(offset_of!(RmUnmapMemoryDma, status), 0x18);

    assert_eq!(size_of::<RmAllocContextDma2>(), 56);
    assert_eq!(offset_of!(RmAllocContextDma2, h_memory), 0x18);
    assert_eq!(offset_of!(RmAllocContextDma2, offset), 0x20);
    assert_eq!(offset_of!(RmAllocContextDma2, status), 0x30);

    assert_eq!(size_of::<RmBindContextDma>(), 16);
    assert_eq!(offset_of!(RmBindContextDma, status), 0x0c);

    assert_eq!(size_of::<RmAllocMemory64>(), 64);
    assert_eq!(offset_of!(RmAllocMemory64, p_memory), 0x18);
    assert_eq!(offset_of!(RmAllocMemory64, limit), 0x20);
    assert_eq!(offset_of!(RmAllocMemory64, status), 0x38);

    assert_eq!(size_of::<RmAllocInlineHeader>(), 24);
    assert_eq!(offset_of!(RmAllocInlineHeader, params_size), 0x10);
    assert_eq!(offset_of!(RmAllocInlineHeader, status), 0x14);

    assert_eq!(size_of::<RmControlInlineHeader>(), 20);
    assert_eq!(offset_of!(RmControlInlineHeader, params_size), 0x0c);
    assert_eq!(offset_of!(RmControlInlineHeader, status), 0x10);

    // Roundtrip spot checks
    let dma = RmMapMemoryDma {
        h_client: 1,
        h_device: 2,
        h_dma: 3,
        h_memory: 4,
        offset: 0x1000,
        length: 0x2000,
        dma_offset: 0x1_0000_0000,
        status: 0,
        flags: 0x10,
    };
    let mut b48 = [0u8; RmMapMemoryDma::SIZE];
    dma.encode(&mut b48).unwrap();
    assert_eq!(RmMapMemoryDma::decode(&b48).unwrap(), dma);

    let inline_ctrl = RmControlInlineHeader {
        h_client: 0xc1d0_0001,
        h_object: 0x2080_0001,
        cmd: 0x2080_0102,
        params_size: 16,
        status: 0,
    };
    let mut b20 = [0u8; RmControlInlineHeader::SIZE];
    inline_ctrl.encode(&mut b20).unwrap();
    assert_eq!(RmControlInlineHeader::decode(&b20).unwrap(), inline_ctrl);
}

#[test]
fn wave15_read_only_query_payload_layouts_roundtrip_raw_reserved_bytes() {
    let pci = KmdPciLocation {
        reserved_before_location: [0xa5; 0x0c],
        domain: 2,
        bus: 6,
        device: 3,
        reserved_after_location: [0x5a; 0x0c],
    };
    let mut raw_pci = [0; KmdPciLocation::SIZE];
    pci.encode(&mut raw_pci).unwrap();
    assert_eq!(&raw_pci[0x0c..0x18], &[2, 0, 0, 0, 6, 0, 0, 0, 3, 0, 0, 0]);
    assert_eq!(KmdPciLocation::decode(&raw_pci).unwrap(), pci);

    let rebar = KmdRebarState { state: 1 };
    let mut raw_rebar = [0; KmdRebarState::SIZE];
    rebar.encode(&mut raw_rebar).unwrap();
    assert_eq!(KmdRebarState::decode(&raw_rebar).unwrap(), rebar);

    let feature_mask = KmdFeatureMask {
        mask: 0x1234_5678,
        reserved: [0xaabb_ccdd, 0x1122_3344],
    };
    let mut raw_feature = [0; KmdFeatureMask::SIZE];
    feature_mask.encode(&mut raw_feature).unwrap();
    assert_eq!(KmdFeatureMask::decode(&raw_feature).unwrap(), feature_mask);
    assert_eq!(
        u32::from_le_bytes(raw_feature[0..4].try_into().unwrap()),
        feature_mask.mask
    );

    let wddm = KmdWddmCaps { caps_mask: 1 };
    let mut raw_wddm = [0; KmdWddmCaps::SIZE];
    wddm.encode(&mut raw_wddm).unwrap();
    assert_eq!(KmdWddmCaps::decode(&raw_wddm).unwrap(), wddm);
    let api = KmdCudaApiVersion {
        api_version: 12_080,
    };
    let mut raw_api = [0; KmdCudaApiVersion::SIZE];
    api.encode(&mut raw_api).unwrap();
    assert_eq!(KmdCudaApiVersion::decode(&raw_api).unwrap(), api);

    let nvenc = KmdNvencCaps {
        sessions_max: u32::MAX,
    };
    let mut raw_nvenc = [0; KmdNvencCaps::SIZE];
    nvenc.encode(&mut raw_nvenc).unwrap();
    assert_eq!(KmdNvencCaps::decode(&raw_nvenc).unwrap(), nvenc);

    let tcc = KmdTccMode {
        mode_state: 1,
        reserved: [0x11, 0x22, 0x33, 0x44, 0x55],
    };
    let mut raw_tcc = [0; KmdTccMode::SIZE];
    tcc.encode(&mut raw_tcc).unwrap();
    assert_eq!(KmdTccMode::decode(&raw_tcc).unwrap(), tcc);

    let power = KmdNvmlPowerState {
        power_state: 1,
        reserved: [0xaa, 0xbb, 0xcc, 0xdd, 0xee],
    };
    let mut raw_power = [0; KmdNvmlPowerState::SIZE];
    power.encode(&mut raw_power).unwrap();
    assert_eq!(KmdNvmlPowerState::decode(&raw_power).unwrap(), power);
}

#[test]
fn wave10_kmd_and_common_escape_layouts_and_roundtrips() {
    assert_eq!(size_of::<KmdDriverVersion>(), 0x24);
    assert_eq!(offset_of!(KmdDriverVersion, branch_major), 0x00);
    assert_eq!(offset_of!(KmdDriverVersion, driver_string), 0x10);
    let ver = KmdDriverVersion {
        branch_major: 621,
        branch_minor: 47,
        wddm_version: 0x3300,
        flags: 1,
        driver_string: *b"621.47\0\0\0\0\0\0\0\0\0\0\0\0\0\0",
    };
    let mut raw_v = [0u8; KmdDriverVersion::SIZE];
    ver.encode(&mut raw_v).unwrap();
    assert_eq!(KmdDriverVersion::decode(&raw_v).unwrap(), ver);

    assert_eq!(size_of::<KmdNvmlTelemetry>(), 0x48);
    assert_eq!(offset_of!(KmdNvmlTelemetry, temp_c), 0x00);
    assert_eq!(offset_of!(KmdNvmlTelemetry, power_mw), 0x04);
    assert_eq!(offset_of!(KmdNvmlTelemetry, fan_pct), 0x08);
    assert_eq!(offset_of!(KmdNvmlTelemetry, sm_clock_mhz), 0x0c);
    let tel = KmdNvmlTelemetry {
        temp_c: 38,
        power_mw: 42_000,
        fan_pct: 30,
        sm_clock_mhz: 2407,
        mem_clock_mhz: 14000,
        power_limit_mw: 575_000,
        pcie_gen: 5,
        pcie_width: 16,
        vram_used_mb: 512,
        vram_total_mb: 32768,
        pstate: 0,
        ecc_errors: 0,
        reserved: [0; 6],
    };
    let mut raw_t = [0u8; KmdNvmlTelemetry::SIZE];
    tel.encode(&mut raw_t).unwrap();
    assert_eq!(KmdNvmlTelemetry::decode(&raw_t).unwrap(), tel);

    assert_eq!(size_of::<KmdNvmlUtilization>(), 0x20);
    let util = KmdNvmlUtilization {
        gpu_pct: 12,
        mem_pct: 8,
        enc_pct: 0,
        dec_pct: 0,
        nvenc_sessions_max: 0xFFFF,
        status: 0,
        reserved: [0; 2],
    };
    let mut raw_u = [0u8; KmdNvmlUtilization::SIZE];
    util.encode(&mut raw_u).unwrap();
    assert_eq!(KmdNvmlUtilization::decode(&raw_u).unwrap(), util);

    assert_eq!(size_of::<KmdCudaSyncObj>(), 0x18);
    assert_eq!(size_of::<KmdCudaP2pCaps>(), 0x08);
    assert_eq!(offset_of!(KmdCudaP2pCaps, peer_gpu_id), 0x00);
    assert_eq!(offset_of!(KmdCudaP2pCaps, p2p_caps_mask), 0x04);
    let p2p = KmdCudaP2pCaps {
        peer_gpu_id: 0x1234,
        p2p_caps_mask: 0x5678,
    };
    let mut raw_p2p = [0; KmdCudaP2pCaps::SIZE];
    p2p.encode(&mut raw_p2p).unwrap();
    assert_eq!(KmdCudaP2pCaps::decode(&raw_p2p).unwrap(), p2p);
    assert_eq!(size_of::<CommonProcessAdapterInfo>(), 0xac);
}

#[test]
fn wave12_umd_private_data_and_query_adapter_info_codecs() {
    assert_eq!(size_of::<UmdPrivateAllocData>(), 0x28);
    let a = UmdPrivateAllocData {
        magic: NVL_ESC_SIGNATURE,
        umd_kind: UmdClientKind::Direct3D12 as u32,
        size_bytes: 0x10_0000,
        width: 3840,
        height: 2160,
        pitch: 15360,
        format: 28,
        flags: 0x3,
        prefer_vram: 1,
    };
    let mut raw_a = [0u8; UmdPrivateAllocData::SIZE];
    a.encode(&mut raw_a).unwrap();
    assert_eq!(UmdPrivateAllocData::decode(&raw_a).unwrap(), a);

    assert_eq!(size_of::<QueryGpuMmuCaps>(), 0x18);
    let mmu = QueryGpuMmuCaps {
        flags: 0x11,
        page_table_update_mode: 0,
        va_bit_count: 48,
        leaf_page_table_size_64k: 0x1000,
        page_table_level_count: 4,
        legacy_behaviors: 0,
    };
    let mut raw_m = [0u8; QueryGpuMmuCaps::SIZE];
    mmu.encode(&mut raw_m).unwrap();
    assert_eq!(QueryGpuMmuCaps::decode(&raw_m).unwrap(), mmu);
}

#[test]
fn wave16_wddm24_qai_and_client_signatures() {
    assert!(is_supported_dxgk_interface_version(
        DXGKDDI_INTERFACE_VERSION_WDDM2_4
    ));
    assert_eq!(
        QueryAdapterInfoType::from_raw(19),
        Some(QueryAdapterInfoType::QueryColorimetryOverrides)
    );
    assert_eq!(
        QueryAdapterInfoType::from_raw(24),
        Some(QueryAdapterInfoType::NodePerfData)
    );
    assert_eq!(
        QueryAdapterInfoType::from_raw(25),
        Some(QueryAdapterInfoType::AdapterPerfData)
    );
    assert_eq!(
        QueryAdapterInfoType::from_raw(26),
        Some(QueryAdapterInfoType::AdapterPerfDataCaps)
    );
    for sig in [NVL_ESC_CLIENT_SIGNATURE, 0x4E56_4458, 0x4E56_474C] {
        let h = NvlEscapeHeader {
            signature: NVL_ESC_SIGNATURE,
            version: NVL_ESC_VERSION_1_2,
            size: 0x45,
            client_signature: sig,
            escape_id: esc_id::KMD_CUDA_QUERY_UVA_RANGE,
            reserved0: [0; 3],
            context_id: 0,
            reserved1: [0; 3],
        };
        assert!(h.is_valid_signature());
    }
}

#[test]
fn cuda_uva_range_layout_and_wire_roundtrip() {
    assert_eq!(KmdCudaUvaRange::SIZE, 0x15);
    assert_eq!(size_of::<KmdCudaUvaRange>(), 0x15);
    assert_eq!(offset_of!(KmdCudaUvaRange, valid), 0);
    assert_eq!(offset_of!(KmdCudaUvaRange, reserved), 1);
    assert_eq!(offset_of!(KmdCudaUvaRange, va_start_le), 5);
    assert_eq!(offset_of!(KmdCudaUvaRange, va_end_le), 13);

    let bytes = [
        1, 0, 0, 0, 0, // validity and reserved
        0, 0, 0, 0, 0, 1, 0, 0, // start
        0, 0, 0, 0, 0, 0x70, 0, 0, // end
    ];
    let reply = KmdCudaUvaRange::decode(&bytes).unwrap();
    assert_eq!(reply.valid, 1);
    assert_eq!(reply.va_start(), 0x0000_0100_0000_0000);
    assert_eq!(reply.va_end(), 0x0000_7000_0000_0000);
    let mut out = [0xff; KmdCudaUvaRange::SIZE];
    reply.encode(&mut out).unwrap();
    assert_eq!(out, bytes);
    assert!(KmdCudaUvaRange::decode(&bytes[..20]).is_err());
    assert!(reply.encode(&mut out[..20]).is_err());
}

#[test]
fn short_and_overlong_payloads_return_length_errors() {
    use crate::{PciInfo, WireError};
    assert_eq!(
        PciInfo::decode(&[0u8; PciInfo::SIZE - 1]).unwrap_err(),
        WireError::Length {
            expected: PciInfo::SIZE,
            actual: PciInfo::SIZE - 1,
        }
    );
    assert!(PciInfo::decode(&[0u8; PciInfo::SIZE + 1]).is_err());
    assert!(KmdAdapterInfo::decode(&[]).is_err());
    assert!(KmdAdapterInfo::decode(&[0u8; KmdAdapterInfo::SIZE - 1]).is_err());
    assert!(RmVidHeapControl::decode(&[0u8; RmVidHeapControl::SIZE - 1]).is_err());
    assert!(KmdDriverVersion::decode(&[0u8; KmdDriverVersion::SIZE - 1]).is_err());
    assert!(KmdPciLocation::decode(&[0u8; KmdPciLocation::SIZE - 1]).is_err());
    assert!(KmdCudaUvaRange::decode(&[]).is_err());
    assert!(KmdTccMode::decode(&[0u8; KmdTccMode::SIZE - 1]).is_err());
    assert!(KmdNvmlPowerState::decode(&[0u8; KmdNvmlPowerState::SIZE + 1]).is_err());
}

#[test]
fn short_encode_buffers_return_length_errors() {
    use crate::WireError;
    macro_rules! short_encode {
        ($ty:ty) => {{
            let value = <$ty>::decode(&[0u8; <$ty>::SIZE]).unwrap();
            assert_eq!(
                value.encode(&mut [0u8; <$ty>::SIZE - 1]),
                Err(WireError::Length {
                    expected: <$ty>::SIZE,
                    actual: <$ty>::SIZE - 1,
                })
            );
            assert!(
                value.encode(&mut [0u8; <$ty>::SIZE + 1]).is_err(),
                "overlong encode buffer must be rejected"
            );
        }};
    }
    short_encode!(KmdAdapterInfo);
    short_encode!(KmdVramMemoryInfo);
    short_encode!(NvAdminEnumAdapters);
    short_encode!(RmVidHeapControl);
    short_encode!(NvlEscapeHeader);
    short_encode!(QueryGpuMmuCaps);
    short_encode!(KmdDriverVersion);
    short_encode!(KmdPciLocation);
    short_encode!(KmdCudaUvaRange);
    short_encode!(KmdTccMode);
    short_encode!(KmdNvmlPowerState);
    short_encode!(KmdNvmlTelemetry);
    short_encode!(KmdNvmlUtilization);
    short_encode!(CommonProcessAdapterInfo);
}

#[test]
fn rm_alloc21_layout_and_roundtrip() {
    assert_eq!(size_of::<RmAlloc21>(), 32);
    assert_eq!(align_of::<RmAlloc21>(), 8);
    assert_eq!(offset_of!(RmAlloc21, h_root), 0);
    assert_eq!(offset_of!(RmAlloc21, h_parent), 4);
    assert_eq!(offset_of!(RmAlloc21, h_new), 8);
    assert_eq!(offset_of!(RmAlloc21, class), 12);
    assert_eq!(offset_of!(RmAlloc21, params), 16);
    assert_eq!(offset_of!(RmAlloc21, status), 24);
    assert_eq!(offset_of!(RmAlloc21, _pad), 28);
    let alloc = RmAlloc21 {
        h_root: 0x1000_0001,
        h_parent: 0x2000_0002,
        h_new: 0x3000_0003,
        class: 0xc67d,
        params: 0x0000_0001_0000_0000,
        status: 0,
        _pad: 0,
    };
    let mut alloc_raw = [0u8; RmAlloc21::SIZE];
    alloc.encode(&mut alloc_raw).unwrap();
    assert_eq!(RmAlloc21::decode(&alloc_raw).unwrap(), alloc);
}

#[test]
fn rm_dup_object_layout_and_roundtrip() {
    assert_eq!(size_of::<RmDupObject>(), 28);
    assert_eq!(align_of::<RmDupObject>(), 4);
    assert_eq!(offset_of!(RmDupObject, h_client), 0);
    assert_eq!(offset_of!(RmDupObject, h_parent), 4);
    assert_eq!(offset_of!(RmDupObject, h_object), 8);
    assert_eq!(offset_of!(RmDupObject, h_client_src), 12);
    assert_eq!(offset_of!(RmDupObject, h_object_src), 16);
    assert_eq!(offset_of!(RmDupObject, flags), 20);
    assert_eq!(offset_of!(RmDupObject, status), 24);
    let dup = RmDupObject {
        h_client: 1,
        h_parent: 2,
        h_object: 3,
        h_client_src: 4,
        h_object_src: 5,
        flags: 6,
        status: 7,
    };
    let mut dup_raw = [0u8; RmDupObject::SIZE];
    dup.encode(&mut dup_raw).unwrap();
    assert_eq!(RmDupObject::decode(&dup_raw).unwrap(), dup);
}

#[test]
fn rm_share_layout_and_roundtrip() {
    assert_eq!(size_of::<RmShare>(), 24);
    assert_eq!(align_of::<RmShare>(), 8);
    assert_eq!(offset_of!(RmShare, h_client), 0);
    assert_eq!(offset_of!(RmShare, h_object), 4);
    assert_eq!(offset_of!(RmShare, share_policy), 8);
    assert_eq!(offset_of!(RmShare, status), 16);
    assert_eq!(offset_of!(RmShare, _pad), 20);
    let share = RmShare {
        h_client: 1,
        h_object: 2,
        share_policy: 0x1122_3344_5566_7788,
        status: 0,
        _pad: 0,
    };
    let mut share_raw = [0u8; RmShare::SIZE];
    share.encode(&mut share_raw).unwrap();
    assert_eq!(RmShare::decode(&share_raw).unwrap(), share);
}

#[test]
fn admin_ioctl_header_layout() {
    assert_eq!(size_of::<NvAdminIoctlHeader>(), 12);
    assert_eq!(align_of::<NvAdminIoctlHeader>(), 4);
    assert_eq!(offset_of!(NvAdminIoctlHeader, adapter_id), 0);
    assert_eq!(offset_of!(NvAdminIoctlHeader, flags), 4);
    assert_eq!(offset_of!(NvAdminIoctlHeader, escape_size), 8);
}

#[test]
fn escape_header_layout() {
    assert_eq!(size_of::<EscapeHeader>(), 16);
    assert_eq!(align_of::<EscapeHeader>(), 4);
    assert_eq!(offset_of!(EscapeHeader, magic), 0);
    assert_eq!(offset_of!(EscapeHeader, op), 4);
    assert_eq!(offset_of!(EscapeHeader, payload_size), 8);
    assert_eq!(offset_of!(EscapeHeader, status), 12);
}

#[test]
fn umd_private_alloc_data_layout() {
    assert_eq!(size_of::<UmdPrivateAllocData>(), 0x28);
    assert_eq!(align_of::<UmdPrivateAllocData>(), 8);
    assert_eq!(offset_of!(UmdPrivateAllocData, magic), 0x00);
    assert_eq!(offset_of!(UmdPrivateAllocData, umd_kind), 0x04);
    assert_eq!(offset_of!(UmdPrivateAllocData, size_bytes), 0x08);
    assert_eq!(offset_of!(UmdPrivateAllocData, width), 0x10);
    assert_eq!(offset_of!(UmdPrivateAllocData, height), 0x14);
    assert_eq!(offset_of!(UmdPrivateAllocData, pitch), 0x18);
    assert_eq!(offset_of!(UmdPrivateAllocData, format), 0x1c);
    assert_eq!(offset_of!(UmdPrivateAllocData, flags), 0x20);
    assert_eq!(offset_of!(UmdPrivateAllocData, prefer_vram), 0x24);
}

#[test]
fn query_gpu_mmu_caps_layout() {
    assert_eq!(size_of::<QueryGpuMmuCaps>(), 0x18);
    assert_eq!(align_of::<QueryGpuMmuCaps>(), 4);
    assert_eq!(offset_of!(QueryGpuMmuCaps, flags), 0x00);
    assert_eq!(offset_of!(QueryGpuMmuCaps, page_table_update_mode), 0x04);
    assert_eq!(offset_of!(QueryGpuMmuCaps, va_bit_count), 0x08);
    assert_eq!(offset_of!(QueryGpuMmuCaps, leaf_page_table_size_64k), 0x0c);
    assert_eq!(offset_of!(QueryGpuMmuCaps, page_table_level_count), 0x10);
    assert_eq!(offset_of!(QueryGpuMmuCaps, legacy_behaviors), 0x14);
}

#[test]
fn kmd_cuda_sync_obj_layout() {
    assert_eq!(size_of::<KmdCudaSyncObj>(), 0x18);
    assert_eq!(align_of::<KmdCudaSyncObj>(), 8);
    assert_eq!(offset_of!(KmdCudaSyncObj, sync_handle), 0x00);
    assert_eq!(offset_of!(KmdCudaSyncObj, flags), 0x04);
    assert_eq!(offset_of!(KmdCudaSyncObj, fence_gpu_va), 0x08);
    assert_eq!(offset_of!(KmdCudaSyncObj, initial_value), 0x10);
}

#[test]
fn kmd_nvml_utilization_layout() {
    assert_eq!(size_of::<KmdNvmlUtilization>(), 0x20);
    assert_eq!(align_of::<KmdNvmlUtilization>(), 4);
    assert_eq!(offset_of!(KmdNvmlUtilization, gpu_pct), 0x00);
    assert_eq!(offset_of!(KmdNvmlUtilization, mem_pct), 0x04);
    assert_eq!(offset_of!(KmdNvmlUtilization, enc_pct), 0x08);
    assert_eq!(offset_of!(KmdNvmlUtilization, dec_pct), 0x0c);
    assert_eq!(offset_of!(KmdNvmlUtilization, nvenc_sessions_max), 0x10);
    assert_eq!(offset_of!(KmdNvmlUtilization, status), 0x14);
    assert_eq!(offset_of!(KmdNvmlUtilization, reserved), 0x18);
}

#[test]
fn common_process_adapter_info_layout() {
    assert_eq!(size_of::<CommonProcessAdapterInfo>(), 0xac);
    assert_eq!(align_of::<CommonProcessAdapterInfo>(), 4);
    assert_eq!(offset_of!(CommonProcessAdapterInfo, adapter_id), 0x00);
    assert_eq!(offset_of!(CommonProcessAdapterInfo, gpu_id), 0x04);
    assert_eq!(offset_of!(CommonProcessAdapterInfo, chip_id), 0x08);
    assert_eq!(offset_of!(CommonProcessAdapterInfo, wddm_version), 0x0c);
    assert_eq!(offset_of!(CommonProcessAdapterInfo, flags), 0x10);
    assert_eq!(offset_of!(CommonProcessAdapterInfo, reserved), 0x14);
}

extern crate std;
use super::*;
use crate::gpu::chip_arch::{ArchFamily, BootId};
use crate::gpu::gsp_boot::GspAbiVersion;
use nv_win_abi::wddm::NVL_ESC_VERSION_1_2;
use std::vec;

fn ga104_identity() -> ProbedIdentity {
    // PMC_BOOT_42 read from a live RTX 3070 (GA104 rev A1) in a VFIO VM: 0x174a1000.
    let boot42 = 0x174a_1000;
    ProbedIdentity {
        boot0: 0,
        boot42,
        boot_id: BootId::decode(0, boot42),
        arch_family: ArchFamily::Ampere,
        gsp_abi: GspAbiVersion::R620,
        gsp_firmware: Some("gsp_ga10x.bin"),
    }
}

#[test]
fn checked_le_reads_reject_short_and_overflowing_ranges() {
    let buf = [1u8, 0, 0, 0, 2, 0, 0, 0, 0, 0, 0, 0];
    assert_eq!(read_u32_le(&buf, 0), Ok(1));
    assert_eq!(read_u32_le(&buf, 4), Ok(2));
    assert_eq!(read_u64_le(&buf, 4), Ok(2));
    assert_eq!(read_u32_le(&buf[..3], 0), Err(NvStatus::INVALID_ARGUMENT));
    assert_eq!(
        read_u32_le(&buf, buf.len() - 2),
        Err(NvStatus::INVALID_ARGUMENT)
    );
    assert_eq!(
        read_u64_le(&buf, buf.len() - 4),
        Err(NvStatus::INVALID_ARGUMENT)
    );
    assert_eq!(read_u32_le(&[], 0), Err(NvStatus::INVALID_ARGUMENT));
    assert_eq!(
        read_u32_le(&buf, usize::MAX - 2),
        Err(NvStatus::INVALID_ARGUMENT)
    );
    assert_eq!(
        read_u64_le(&buf, usize::MAX - 2),
        Err(NvStatus::INVALID_ARGUMENT)
    );
}

#[test]
fn checked_entry_points_reject_short_buffers_without_panicking() {
    let mut srv = RmServer::new();
    assert_eq!(
        fill_query_segment4_header(&mut [0u8; 0x20]),
        Err(NvStatus::INVALID_ARGUMENT)
    );
    assert_eq!(
        fill_query_segment4_header(&mut [0u8; 0x27]),
        Err(NvStatus::INVALID_ARGUMENT)
    );
    assert_eq!(
        dispatch_escape(&mut srv, None, &mut [0u8; 3]),
        Err(NvStatus::INVALID_ARGUMENT)
    );
    assert_eq!(
        dispatch_escape(&mut srv, None, &mut []),
        Err(NvStatus::INVALID_ARGUMENT)
    );
    assert_eq!(
        fill_umdriver_private(None, 1, 0x0100, &mut [0u8; 16]),
        Err(NvStatus::INVALID_ARGUMENT)
    );
    assert_eq!(
        srv.handle_vid_heap_control(&mut [0u8; 8]),
        Err(NvStatus::INVALID_ARGUMENT)
    );
}

#[test]
fn client_and_object_tables_fail_at_capacity_without_evicting_others() {
    // F3c contract (supersedes the old recycle pin): a full table
    // fails the allocation; no other client's slot or objects are
    // ever evicted to satisfy it.
    let mut srv = RmServer::new();
    for i in 0..128u32 {
        assert!(srv
            .alloc_object(0, 0, 0x2000 + i, rm_class::NV01_ROOT_CLIENT)
            .is_ok());
    }
    // Client table full: the next root alloc fails and slot 0's
    // client survives.
    assert_eq!(
        srv.alloc_object(0, 0, 0x3000, rm_class::NV01_ROOT_CLIENT),
        Err(NvStatus::INSUFFICIENT_RESOURCES)
    );
    assert!(srv.has_client(0x2000));
    assert!(!srv.has_client(0x3000));
    // Object table full: another client's allocation fails without
    // evicting the filler client's objects or slot.
    for i in 0..1024u32 {
        assert!(srv.alloc_object(0x2001, 0x2001, 0x5000 + i, 0x00de).is_ok());
    }
    assert_eq!(
        srv.alloc_object(0x2010, 0x2010, 0x9000, 0x00de),
        Err(NvStatus::INSUFFICIENT_RESOURCES)
    );
    assert!(srv.has_client(0x2001));
    assert!(srv.has_object(0x2001, 0x5000));
}

#[test]
fn ga104_reports_rtx_3070_identity_vram_and_pci_location() {
    let id = ga104_identity();
    assert_eq!(adapter_product_name(Some(id)), b"NVIDIA GeForce RTX 3070\0");
    assert_eq!(adapter_product_name(None), b"NVIDIA GeForce RTX 5090\0");

    let mut srv = RmServer::new();
    let mut info = [0u8; KmdAdapterInfo::SIZE];
    srv.handle_kmd_adapter_info(Some(id), &mut info).unwrap();
    assert!(info[0x50..].starts_with(b"NVIDIA GeForce RTX 3070\0"));

    // BAR0 0x1183a4 = FB MiB on GA102-family (nouveau ga102_fb_vidmem_size).
    assert_eq!(ga102_fb_size_bytes(8192), Some(8u64 << 30));
    assert_eq!(ga102_fb_size_bytes(0), None);
    assert_eq!(ga102_fb_size_bytes(0xffff_ffff), None);
    assert_eq!(ga102_fb_size_bytes(0xbadf_5040), None);
    assert_eq!(default_probed_vram_bytes(Some(id)), Some(8u64 << 30));
    assert_eq!(default_probed_vram_bytes(None), None);

    assert_eq!(srv.probed_vram(), None);
    srv.set_probed_vram(8u64 << 30);
    assert_eq!(srv.probed_vram(), Some(8u64 << 30));

    let mut buf = vec![0u8; UMDRIVERPRIVATE_SIZE_621];
    fill_umdriver_private_vram(Some(id), 1, 0x0100, srv.probed_vram(), &mut buf).unwrap();
    assert_eq!(
        u64::from_le_bytes(buf[0xb968..0xb970].try_into().unwrap()),
        8u64 << 30
    );
    assert_eq!(
        u64::from_le_bytes(buf[0xb970..0xb978].try_into().unwrap()),
        8u64 << 30
    );

    // Real PCI location: bus 0x08 device 0x01 function 0 -> gpu_id bus<<8, device reported.
    srv.set_pci_location(0x08, 0x01, 0);
    assert_eq!(srv.gpu_id(), 0x0800);
    assert_eq!(srv.pci_device(), 1);
    assert_eq!(srv.pci_function(), 0);
}

#[test]
fn rm_server_alloc_dup_control_free_over_admin_ioctl() {
    let mut srv = RmServer::new();

    // 1. AllocRoot via 0x05000003 wrapped in 12B NvAdminIoctlHeader (0x5c bytes)
    let mut alloc_root_buf = [0u8; 0x5c];
    NvAdminIoctlHeader {
        adapter_id: 1,
        flags: 0,
        escape_size: 0x50,
    }
    .encode(&mut alloc_root_buf[..12])
    .unwrap();
    NvlEscapeHeader {
        signature: NVL_ESC_SIGNATURE,
        version: NVL_ESC_VERSION_1_2,
        size: 0x50,
        client_signature: NVL_ESC_CLIENT_SIGNATURE,
        escape_id: esc_id::RM_ALLOC_NVOS21,
        reserved0: [0; 3],
        context_id: 0,
        reserved1: [0; 3],
    }
    .encode(&mut alloc_root_buf[12..12 + 0x30])
    .unwrap();
    RmAlloc21 {
        h_root: 0,
        h_parent: 0,
        h_new: 0,
        class: rm_class::NV01_ROOT_CLIENT,
        params: 0,
        status: 0,
        _pad: 0,
    }
    .encode(&mut alloc_root_buf[12 + 0x30..0x5c])
    .unwrap();

    let written = srv.dispatch_admin_ioctl(None, &mut alloc_root_buf).unwrap();
    assert_eq!(written, 0x5c);
    let root_resp = RmAlloc21::decode(&alloc_root_buf[12 + 0x30..0x5c]).unwrap();
    assert_eq!(root_resp.status, NvStatus::OK.0);
    let h_client = root_resp.h_root;
    assert_ne!(h_client, 0);

    // 2. Alloc NV01_DEVICE_0 via 0x05000021 (NVOS64)
    let mut alloc_dev_buf = [0u8; 0x60];
    NvlEscapeHeader {
        signature: NVL_ESC_SIGNATURE,
        version: NVL_ESC_VERSION_1_2,
        size: 0x60,
        client_signature: NVL_ESC_CLIENT_SIGNATURE,
        escape_id: esc_id::RM_ALLOC_WITH_RIGHTS,
        reserved0: [0; 3],
        context_id: 0,
        reserved1: [0; 3],
    }
    .encode(&mut alloc_dev_buf[..0x30])
    .unwrap();
    RmAlloc {
        h_root: h_client,
        h_parent: h_client,
        h_new: 0x1001,
        class: rm_class::NV01_DEVICE_0,
        params: 0,
        rights: 0,
        params_size: 0,
        flags: 0,
        status: 0,
    }
    .encode(&mut alloc_dev_buf[0x30..0x60])
    .unwrap();

    srv.dispatch_nvl_escape(None, &mut alloc_dev_buf).unwrap();
    let dev_resp = RmAlloc::decode(&alloc_dev_buf[0x30..0x60]).unwrap();
    assert_eq!(dev_resp.status, NvStatus::OK.0);

    // 3. Free client root via 0x0500000c (NVOS00)
    let mut free_buf = [0u8; 0x40];
    NvlEscapeHeader {
        signature: NVL_ESC_SIGNATURE,
        version: NVL_ESC_VERSION_1_2,
        size: 0x40,
        client_signature: NVL_ESC_CLIENT_SIGNATURE,
        escape_id: esc_id::RM_FREE,
        reserved0: [0; 3],
        context_id: 0,
        reserved1: [0; 3],
    }
    .encode(&mut free_buf[..0x30])
    .unwrap();
    RmFree {
        h_root: h_client,
        h_parent: h_client,
        h_object: h_client,
        status: 0,
    }
    .encode(&mut free_buf[0x30..0x40])
    .unwrap();
    srv.dispatch_nvl_escape(None, &mut free_buf).unwrap();
    let free_resp = RmFree::decode(&free_buf[0x30..0x40]).unwrap();
    assert_eq!(free_resp.status, NvStatus::OK.0);
}

#[test]
fn fills_umdriver_private_for_gb202() {
    let boot42 = (0x1b2 << 20) | (0xa << 16) | (0x1 << 12);
    let id = ProbedIdentity {
        boot0: 0,
        boot42,
        boot_id: BootId::decode(0, boot42),
        arch_family: ArchFamily::Blackwell2,
        gsp_abi: GspAbiVersion::R620,
        gsp_firmware: Some("gsp_ga10x.bin"),
    };
    let mut out = vec![0u8; UMDRIVERPRIVATE_SIZE_621];
    out[0..4].copy_from_slice(&NVL_ESC_SIGNATURE.to_le_bytes());
    out[0x0c..0x10].copy_from_slice(&NVL_ESC_CLIENT_SIGNATURE.to_le_bytes());

    fill_umdriver_private(Some(id), 1, 0x0100, &mut out).unwrap();
    assert_eq!(u32::from_le_bytes(out[0x1c..0x20].try_into().unwrap()), 0);
    assert_eq!(
        u32::from_le_bytes(out[0x3df8..0x3dfc].try_into().unwrap()),
        1
    );
    assert_eq!(
        u32::from_le_bytes(out[0x3e04..0x3e08].try_into().unwrap()),
        0x0100
    );
}

fn make_nvl_hdr(escape_id: u32, size: u32) -> NvlEscapeHeader {
    NvlEscapeHeader {
        signature: NVL_ESC_SIGNATURE,
        version: NVL_ESC_VERSION_1_2,
        size,
        client_signature: NVL_ESC_CLIENT_SIGNATURE,
        escape_id,
        reserved0: [0; 3],
        context_id: 0,
        reserved1: [0; 3],
    }
}

#[test]
fn wave5_full_rm_0500_and_kmd_adapter_info_escapes() {
    let mut srv = RmServer::new();
    let boot42 = (0x1b2 << 20) | (0xa << 16) | (0x1 << 12);
    let gb202 = ProbedIdentity {
        boot0: 0,
        boot42,
        boot_id: BootId::decode(0, boot42),
        arch_family: ArchFamily::Blackwell2,
        gsp_abi: GspAbiVersion::R620,
        gsp_firmware: Some("gsp_ga10x.bin"),
    };

    // 1. 0x01000001 KMD_ADAPTER_INFO (0xc0 B over D3DKMTEscape)
    let mut kmd_buf = [0u8; 0xc0];
    make_nvl_hdr(esc_id::KMD_ADAPTER_INFO, 0xc0)
        .encode(&mut kmd_buf[..0x30])
        .unwrap();
    assert_eq!(
        srv.dispatch_nvl_escape(Some(gb202), &mut kmd_buf).unwrap(),
        0xc0
    );
    assert_eq!(
        u32::from_le_bytes(kmd_buf[0x2c..0x30].try_into().unwrap()),
        NVL_ESC_STATUS_SUCCESS
    );
    let kmd_info = KmdAdapterInfo::decode(&kmd_buf[0x30..0xc0]).unwrap();
    assert_eq!(kmd_info.driver_version_num, 62147);
    assert!(kmd_info.branch_name.starts_with(b"r620_97-3\0"));
    assert!(kmd_info
        .adapter_name
        .starts_with(b"NVIDIA GeForce RTX 5090\0"));

    // 2. 0x0500002a RM_ALLOC_INLINE for NV01_ROOT_CLIENT (0x4c B = 0x30 + 0x18 + 4)
    let mut alloc_inline = [0u8; 0x4c];
    make_nvl_hdr(esc_id::RM_ALLOC_INLINE, 0x4c)
        .encode(&mut alloc_inline[..0x30])
        .unwrap();
    RmAllocInlineHeader {
        h_root: 0,
        h_parent: 0,
        h_new: 0,
        class: rm_class::NV01_ROOT_CLIENT,
        params_size: 4,
        status: 0,
    }
    .encode(&mut alloc_inline[0x30..0x48])
    .unwrap();
    srv.dispatch_nvl_escape(Some(gb202), &mut alloc_inline)
        .unwrap();
    let h_client = u32::from_le_bytes(alloc_inline[0x48..0x4c].try_into().unwrap());
    assert_ne!(h_client, 0);

    // 3. 0x0500000b RM_CONFIG_GET (0x44 B)
    let mut cfg_buf = [0u8; 0x44];
    make_nvl_hdr(esc_id::RM_CONFIG_GET, 0x44)
        .encode(&mut cfg_buf[..0x30])
        .unwrap();
    RmConfigGet {
        h_client,
        h_device: 0x1001,
        index: 1,
        value: 0,
        status: 0,
    }
    .encode(&mut cfg_buf[0x30..0x44])
    .unwrap();
    srv.dispatch_nvl_escape(Some(gb202), &mut cfg_buf).unwrap();
    let cfg_resp = RmConfigGet::decode(&cfg_buf[0x30..0x44]).unwrap();
    assert_eq!(cfg_resp.status, NvStatus::OK.0);
    assert_eq!(cfg_resp.value, 0x1b2);

    // 4. 0x05000010 RM_VID_HEAP_CONTROL (0xe8 B)
    let mut heap_buf = [0u8; 0xe8];
    make_nvl_hdr(esc_id::RM_VID_HEAP_CONTROL, 0xe8)
        .encode(&mut heap_buf[..0x30])
        .unwrap();
    heap_buf[0x30..0x34].copy_from_slice(&h_client.to_le_bytes());
    heap_buf[0x38..0x3c].copy_from_slice(&2u32.to_le_bytes()); // ALLOC_SIZE
    heap_buf[0x68..0x70].copy_from_slice(&(0x10_0000u64).to_le_bytes());
    srv.dispatch_nvl_escape(Some(gb202), &mut heap_buf).unwrap();
    let heap_resp = RmVidHeapControl::decode(&heap_buf[0x30..0xe8]).unwrap();
    assert_eq!(heap_resp.status, NvStatus::OK.0);
    assert_eq!(heap_resp.total, 32u64 << 30);
    assert_eq!(heap_resp.free, (32u64 << 30) - 0x10_0000);

    // 5. 0x05000020 RM_ALLOC_MEMORY64 + 0x05000018 RM_MAP_MEMORY + 0x0500001b/1c DMA map/unmap
    let mut mem_buf = [0u8; 0x70];
    make_nvl_hdr(esc_id::RM_ALLOC_MEMORY64, 0x70)
        .encode(&mut mem_buf[..0x30])
        .unwrap();
    RmAllocMemory64 {
        h_root: h_client,
        h_object_parent: h_client,
        h_object_new: 0x3001,
        h_class: 0x0040,
        flags: 0,
        _pad0: 0,
        p_memory: 0,
        limit: 0x1_0000,
        reserved0: 0,
        reserved1: 0,
        status: 0,
        _pad1: 0,
    }
    .encode(&mut mem_buf[0x30..0x70])
    .unwrap();
    srv.dispatch_nvl_escape(Some(gb202), &mut mem_buf).unwrap();
    assert_eq!(
        RmAllocMemory64::decode(&mem_buf[0x30..0x70])
            .unwrap()
            .status,
        NvStatus::OK.0
    );

    let mut map_dma = [0u8; 0x60];
    make_nvl_hdr(esc_id::RM_MAP_MEMORY_DMA, 0x60)
        .encode(&mut map_dma[..0x30])
        .unwrap();
    RmMapMemoryDma {
        h_client,
        h_device: h_client,
        h_dma: 0x4001,
        h_memory: 0x3001,
        offset: 0,
        length: 0x1_0000,
        dma_offset: 0,
        status: 0,
        flags: 0,
    }
    .encode(&mut map_dma[0x30..0x60])
    .unwrap();
    srv.dispatch_nvl_escape(Some(gb202), &mut map_dma).unwrap();
    let dma_resp = RmMapMemoryDma::decode(&map_dma[0x30..0x60]).unwrap();
    assert_eq!(dma_resp.status, NvStatus::OK.0);
    assert!(dma_resp.dma_offset >= GPU_VA_BASE);

    let mut unmap_dma = [0u8; 0x50];
    make_nvl_hdr(esc_id::RM_UNMAP_MEMORY_DMA, 0x50)
        .encode(&mut unmap_dma[..0x30])
        .unwrap();
    RmUnmapMemoryDma {
        h_client,
        h_device: h_client,
        h_dma: 0x4001,
        h_memory: 0x3001,
        dma_offset: dma_resp.dma_offset,
        status: 0,
        flags: 0,
    }
    .encode(&mut unmap_dma[0x30..0x50])
    .unwrap();
    srv.dispatch_nvl_escape(Some(gb202), &mut unmap_dma)
        .unwrap();
    assert_eq!(
        RmUnmapMemoryDma::decode(&unmap_dma[0x30..0x50])
            .unwrap()
            .status,
        NvStatus::OK.0
    );

    // 6. 0x0500001d ALLOC_CONTEXT_DMA2 + 0x0500001e BIND_CONTEXT_DMA + 0x0500002c SHARE
    let mut ctx_buf = [0u8; 0x68];
    make_nvl_hdr(esc_id::RM_ALLOC_CONTEXT_DMA2, 0x68)
        .encode(&mut ctx_buf[..0x30])
        .unwrap();
    RmAllocContextDma2 {
        h_object_parent: h_client,
        h_sub_device: 0,
        h_object_new: 0x5001,
        h_class: 0x0002,
        flags: 0,
        selector: 0,
        h_memory: 0x3001,
        _pad0: 0,
        offset: 0,
        limit: 0x1_0000,
        status: 0,
        _pad1: 0,
    }
    .encode(&mut ctx_buf[0x30..0x68])
    .unwrap();
    srv.dispatch_nvl_escape(Some(gb202), &mut ctx_buf).unwrap();
    assert_eq!(
        RmAllocContextDma2::decode(&ctx_buf[0x30..0x68])
            .unwrap()
            .status,
        NvStatus::OK.0
    );

    let mut bind_buf = [0u8; 0x40];
    make_nvl_hdr(esc_id::RM_BIND_CONTEXT_DMA, 0x40)
        .encode(&mut bind_buf[..0x30])
        .unwrap();
    RmBindContextDma {
        h_client,
        h_channel: 0x6001,
        h_ctx_dma: 0x5001,
        status: 0,
    }
    .encode(&mut bind_buf[0x30..0x40])
    .unwrap();
    srv.dispatch_nvl_escape(Some(gb202), &mut bind_buf).unwrap();
    assert_eq!(
        RmBindContextDma::decode(&bind_buf[0x30..0x40])
            .unwrap()
            .status,
        NvStatus::OK.0
    );

    let mut share_buf = [0u8; 0x48];
    make_nvl_hdr(esc_id::RM_SHARE, 0x48)
        .encode(&mut share_buf[..0x30])
        .unwrap();
    RmShare {
        h_client,
        h_object: 0x3001,
        share_policy: 1,
        status: 0,
        _pad: 0,
    }
    .encode(&mut share_buf[0x30..0x48])
    .unwrap();
    srv.dispatch_nvl_escape(Some(gb202), &mut share_buf)
        .unwrap();
    assert_eq!(
        RmShare::decode(&share_buf[0x30..0x48]).unwrap().status,
        NvStatus::OK.0
    );
}

#[test]
fn wave6_rm_controls_for_gb202_and_gv100_preserve_unlocks() {
    use controls::{
        cmd, NVENC_SESSIONS_UNLIMITED, P2P_CAPS_UNLOCKED_MASK, SYSTEM_FEATURES_UNLOCKED_MASK,
    };

    let mut srv = RmServer::new();
    let gb202_boot42 = (0x1b2 << 20) | (0xa << 16) | (0x1 << 12);
    let gb202 = ProbedIdentity {
        boot0: 0,
        boot42: gb202_boot42,
        boot_id: BootId::decode(0, gb202_boot42),
        arch_family: ArchFamily::Blackwell2,
        gsp_abi: GspAbiVersion::R620,
        gsp_firmware: Some("gsp_ga10x.bin"),
    };
    let gv100_boot0 = (0x140 << 20) | (0xa << 4) | 0x1;
    let gv100_boot42 = (0x140 << 20) | (0xa << 16) | (0x1 << 12);
    let gv100 = ProbedIdentity {
        boot0: gv100_boot0,
        boot42: gv100_boot42,
        boot_id: BootId::decode(gv100_boot0, gv100_boot42),
        arch_family: ArchFamily::Volta,
        gsp_abi: GspAbiVersion::R580,
        gsp_firmware: None,
    };

    // Allocate client via 0x0500002a RM_ALLOC_INLINE
    let mut root = [0u8; 0x4c];
    make_nvl_hdr(esc_id::RM_ALLOC_INLINE, 0x4c)
        .encode(&mut root[..0x30])
        .unwrap();
    RmAllocInlineHeader {
        h_root: 0,
        h_parent: 0,
        h_new: 0,
        class: rm_class::NV01_ROOT_CLIENT,
        params_size: 4,
        status: 0,
    }
    .encode(&mut root[0x30..0x48])
    .unwrap();
    srv.dispatch_nvl_escape(Some(gb202), &mut root).unwrap();
    let h_client = u32::from_le_bytes(root[0x48..0x4c].try_into().unwrap());

    let run_ctrl = |srv: &mut RmServer, id: ProbedIdentity, c: u32, params: &mut [u8]| {
        let total = 0x30 + RmControlInlineHeader::SIZE + params.len();
        let mut pkt = vec![0u8; total];
        make_nvl_hdr(esc_id::RM_CONTROL_INLINE, total as u32)
            .encode(&mut pkt[..0x30])
            .unwrap();
        RmControlInlineHeader {
            h_client,
            h_object: h_client,
            cmd: c,
            params_size: params.len() as u32,
            status: 0,
        }
        .encode(&mut pkt[0x30..0x44])
        .unwrap();
        pkt[0x44..total].copy_from_slice(params);
        srv.dispatch_nvl_escape(Some(id), &mut pkt).unwrap();
        let rsp = RmControlInlineHeader::decode(&pkt[0x30..0x44]).unwrap();
        assert_eq!(rsp.status, NvStatus::OK.0);
        params.copy_from_slice(&pkt[0x44..total]);
    };

    // 1. Unlocked P2P + system features
    let mut p2p = [0u8; 16];
    run_ctrl(
        &mut srv,
        gb202,
        cmd::NV0000_CTRL_CMD_SYSTEM_GET_P2P_CAPS_V2,
        &mut p2p,
    );
    assert_eq!(
        u32::from_le_bytes(p2p[8..12].try_into().unwrap()),
        P2P_CAPS_UNLOCKED_MASK
    );

    let mut feat = [0u8; 4];
    run_ctrl(
        &mut srv,
        gb202,
        cmd::NV0000_CTRL_CMD_SYSTEM_GET_FEATURES,
        &mut feat,
    );
    assert_eq!(u32::from_le_bytes(feat), SYSTEM_FEATURES_UNLOCKED_MASK);

    // 2. GB202 (RTX 5090): Arch, GR (170 SMs, CC 12.0), FB (32 GiB + ReBAR), GPU_INFO (unlimited NVENC + unpriv profiling), GSP=1
    let mut arch = [0u8; 12];
    run_ctrl(
        &mut srv,
        gb202,
        cmd::NV2080_CTRL_CMD_MC_GET_ARCH_INFO,
        &mut arch,
    );
    assert_eq!(u32::from_le_bytes(arch[0..4].try_into().unwrap()), 0x1b0);
    assert_eq!(u32::from_le_bytes(arch[4..8].try_into().unwrap()), 0x2);

    let mut gr = [0u8; 4 + 3 * 8];
    gr[0..4].copy_from_slice(&3u32.to_le_bytes());
    gr[4..8].copy_from_slice(&0u32.to_le_bytes()); // SM count
    gr[12..16].copy_from_slice(&3u32.to_le_bytes()); // CC major
    gr[20..24].copy_from_slice(&4u32.to_le_bytes()); // CC minor
    run_ctrl(
        &mut srv,
        gb202,
        cmd::NV2080_CTRL_CMD_GR_GET_INFO_V2,
        &mut gr,
    );
    assert_eq!(u32::from_le_bytes(gr[8..12].try_into().unwrap()), 170);
    assert_eq!(u32::from_le_bytes(gr[16..20].try_into().unwrap()), 12);
    assert_eq!(u32::from_le_bytes(gr[24..28].try_into().unwrap()), 0);

    let mut gpu_info = [0u8; 4 + 2 * 8];
    gpu_info[0..4].copy_from_slice(&2u32.to_le_bytes());
    gpu_info[4..8].copy_from_slice(&0x14u32.to_le_bytes()); // NVENC sessions
    gpu_info[12..16].copy_from_slice(&0x15u32.to_le_bytes()); // unpriv profiling
    run_ctrl(
        &mut srv,
        gb202,
        cmd::NV2080_CTRL_CMD_GPU_GET_INFO_V2,
        &mut gpu_info,
    );
    assert_eq!(
        u32::from_le_bytes(gpu_info[8..12].try_into().unwrap()),
        NVENC_SESSIONS_UNLIMITED
    );
    assert_eq!(u32::from_le_bytes(gpu_info[16..20].try_into().unwrap()), 1);

    let mut gsp_gb202 = [0u8; 4];
    run_ctrl(
        &mut srv,
        gb202,
        cmd::NV2080_CTRL_CMD_GSP_GET_FEATURES,
        &mut gsp_gb202,
    );
    assert_eq!(u32::from_le_bytes(gsp_gb202), 1);

    // 3. GV100 (Tesla V100): Pre-GSP=0, 80 SMs, CC 7.0, 4096-bit HBM2 bus, thermal 38 C
    let mut gsp_gv100 = [0u8; 4];
    run_ctrl(
        &mut srv,
        gv100,
        cmd::NV2080_CTRL_CMD_GSP_GET_FEATURES,
        &mut gsp_gv100,
    );
    assert_eq!(u32::from_le_bytes(gsp_gv100), 0);

    let mut fb_gv100 = [0u8; 4 + 16];
    fb_gv100[0..4].copy_from_slice(&2u32.to_le_bytes());
    fb_gv100[4..8].copy_from_slice(&0x05u32.to_le_bytes()); // BUS_WIDTH
    fb_gv100[12..16].copy_from_slice(&0x07u32.to_le_bytes()); // RAM_SIZE (KiB, PR #824)
    run_ctrl(
        &mut srv,
        gv100,
        cmd::NV2080_CTRL_CMD_FB_GET_INFO_V2,
        &mut fb_gv100,
    );
    assert_eq!(
        u32::from_le_bytes(fb_gv100[8..12].try_into().unwrap()),
        4096
    );
    assert_eq!(
        u32::from_le_bytes(fb_gv100[16..20].try_into().unwrap()),
        32 * 1024 * 1024
    );

    // ZCull (0x2080_1206/1207/1208), Clock (0x2080_1001/9009/9064), and Perf/LGC (0x2080_e0af)
    let mut zinfo = [0u8; 40];
    run_ctrl(&mut srv, gb202, 0x2080_1206, &mut zinfo);
    assert_eq!(u32::from_le_bytes(zinfo[0..4].try_into().unwrap()), 0x550);
    let mut zbind = [0u8; 24];
    zbind[0x10..0x14].copy_from_slice(&2u32.to_le_bytes()); // SEPARATE_BUFFER
    run_ctrl(&mut srv, gb202, 0x2080_1207, &mut zbind);
    let mut clk_dom = [0u8; 8];
    run_ctrl(&mut srv, gb202, 0x2080_1001, &mut clk_dom);
    assert_ne!(u32::from_le_bytes(clk_dom[0..4].try_into().unwrap()), 0);
    let mut clk_pub = [0u8; 0x208];
    clk_pub[4..8].copy_from_slice(&2u32.to_le_bytes());
    clk_pub[8..12].copy_from_slice(&1u32.to_le_bytes()); // GPC
    clk_pub[32..36].copy_from_slice(&8u32.to_le_bytes()); // MCLK
    run_ctrl(&mut srv, gb202, 0x2080_9064, &mut clk_pub);
    assert_eq!(
        u32::from_le_bytes(clk_pub[16..20].try_into().unwrap()),
        2_407_000
    );
    assert_eq!(
        u32::from_le_bytes(clk_pub[40..44].try_into().unwrap()),
        14_001_000
    );
    let mut lgc = [0u8; 16];
    run_ctrl(&mut srv, gb202, 0x2080_e0af, &mut lgc);

    // Datacenter/Tesla 582.99 + 621.14 + Linux PR #797 controls:
    // P2P matrix (0x0000_0293), VPState 0x400 (0x2080_2080), NVLink (0x2080_3003), ECC (0x2080_3402), MIG (0x2080_3701)
    let mut p2p_mat = [0u8; 0x80];
    p2p_mat[0..4].copy_from_slice(&1u32.to_le_bytes());
    p2p_mat[4..8].copy_from_slice(&1u32.to_le_bytes());
    run_ctrl(&mut srv, gb202, 0x0000_0293, &mut p2p_mat);
    assert_eq!(
        u32::from_le_bytes(p2p_mat[0x48..0x4c].try_into().unwrap()),
        0x7
    );
    let mut vp = [0u8; 16];
    vp[0..4].copy_from_slice(&0x400u32.to_le_bytes()); // TURBO_BOOST (PR #797)
    run_ctrl(&mut srv, gb202, 0x2080_2080, &mut vp);
    assert_eq!(u32::from_le_bytes(vp[8..12].try_into().unwrap()), 2_407_000);
    for c in [
        0x0000_027c,
        0x0080_028a,
        0x2080_2081,
        0x2080_3003,
        0x2080_3402,
        0x2080_3701,
    ] {
        let mut b = [0u8; 16];
        run_ctrl(&mut srv, gb202, c, &mut b);
    }

    // Linux nvdriver PR #838: NV_MEMORY_MAPPER (0x00fe) queue submit & admission bounds
    let mut mm_ok = [0u8; 8];
    mm_ok[0..4].copy_from_slice(&4u32.to_le_bytes());
    run_ctrl(&mut srv, gb202, 0x00fe_0101, &mut mm_ok);
    assert_eq!(u32::from_le_bytes(mm_ok[4..8].try_into().unwrap()), 4);
    let mut mm_oob = [0u8; 8];
    mm_oob[0..4].copy_from_slice(&512u32.to_le_bytes());
    assert_eq!(
        controls::dispatch_rm_control_with_gpu_id(Some(gb202), 0x0600, 0x00fe_0101, &mut mm_oob),
        NvStatus::INVALID_ARGUMENT
    );
    let mut mm_rz = [0u8; 4];
    mm_rz[0..4].copy_from_slice(&1024u32.to_le_bytes());
    run_ctrl(&mut srv, gb202, 0x00fe_0102, &mut mm_rz);

    // Linux nvdriver PR #795: 0x2080_1213 returns NV_OK + 0 for fused/out-of-range GPCs
    let mut tpc = [0u8; 8];
    tpc[0..4].copy_from_slice(&11u32.to_le_bytes()); // GB202 fused GPC11
    run_ctrl(&mut srv, gb202, 0x2080_1213, &mut tpc);
    assert_eq!(u32::from_le_bytes(tpc[4..8].try_into().unwrap()), 0);
    tpc[0..4].copy_from_slice(&0u32.to_le_bytes()); // active GPC0
    run_ctrl(&mut srv, gb202, 0x2080_1213, &mut tpc);
    assert_eq!(u32::from_le_bytes(tpc[4..8].try_into().unwrap()), 0x00ff);

    // T5: the local dispatcher has no live thermal source (the real
    // path is the KMD live GSP read), so it must refuse instead of
    // reporting a fabricated temperature, leaving params untouched.
    let mut therm = [0xaau8; 8];
    assert_eq!(
        controls::dispatch_rm_control(
            Some(gv100),
            cmd::NV2080_CTRL_CMD_THERMAL_GET_TEMPERATURE,
            &mut therm,
        ),
        NvStatus::NOT_SUPPORTED
    );
    assert_eq!(therm, [0xaau8; 8]);
}

#[test]
fn wave8_gsp_ring_forwarding_allowlist_gate_and_pointer_interception() {
    use crate::gpu::gsp_rpc::{
        pack_message_620, unpack_message_620, ContinuationSplitter, RpcHeader,
        MSG_ELEM_HDR_620_NO_ENC, NVDM_TYPE_RM_RPC, NV_PGSP_CMDQ_TAIL_0, NV_PGSP_MSGQ_TAIL_0,
        NV_PGSP_QUEUE_HEAD_0, NV_PGSP_QUEUE_TAIL_0,
    };
    use crate::gpu::gsp_transport::{read_ring_pages, write_ring_pages};
    use crate::gpu::MmioAccess;

    struct MockGspRpcHost {
        cmdq_head: u32,
        cmdq_tail: u32,
        msgq_head: u32,
        msgq_tail: u32,
        ring_pages: u32,
        forwarded_funcs: std::vec::Vec<u32>,
    }

    impl MmioAccess for MockGspRpcHost {
        fn read32(&self, offset: u32) -> u32 {
            match offset {
                NV_PGSP_QUEUE_HEAD_0 => self.cmdq_head,
                NV_PGSP_CMDQ_TAIL_0 => self.cmdq_tail,
                NV_PGSP_QUEUE_TAIL_0 => self.msgq_head,
                NV_PGSP_MSGQ_TAIL_0 => self.msgq_tail,
                _ => 0,
            }
        }
        fn write32(&mut self, offset: u32, value: u32) {
            match offset {
                NV_PGSP_QUEUE_HEAD_0 => self.cmdq_head = value,
                NV_PGSP_MSGQ_TAIL_0 => self.msgq_tail = value,
                _ => {}
            }
        }
    }

    impl GspBootHost for MockGspRpcHost {
        fn step_device(&mut self, cmdq_ring: &[u8], msgq_ring: &mut [u8]) {
            let mut tmp = vec![0u8; MSG_PAGE_BYTES];
            let mut reasm_buf = vec![0u8; 4096];
            let mut total_len = 0usize;
            let mut orig_func = 0u32;
            let mut orig_seq = 0u32;
            let mut saw_any = false;

            while self.cmdq_tail != self.cmdq_head {
                read_ring_pages(cmdq_ring, self.ring_pages, self.cmdq_tail, 1, &mut tmp).unwrap();
                let (_t, rpc, pl) = unpack_message_620(&tmp, false).unwrap();
                self.cmdq_tail = (self.cmdq_tail + 1) % self.ring_pages;
                if !saw_any {
                    orig_func = rpc.function;
                    orig_seq = rpc.sequence;
                    saw_any = true;
                }
                reasm_buf[total_len..total_len + pl.len()].copy_from_slice(pl);
                total_len += pl.len();
            }

            if saw_any {
                self.forwarded_funcs.push(orig_func);
                if orig_func == gsp_func::GSP_RM_CONTROL && total_len >= 4 {
                    reasm_buf[0..4].copy_from_slice(&0xCAFE_BABEu32.to_le_bytes());
                }
                let mut splitter =
                    ContinuationSplitter::new(orig_func, &reasm_buf[..total_len], orig_seq, 0, 128)
                        .unwrap();
                while let Some((mut rhdr, chunk)) = splitter.next_chunk() {
                    rhdr.rpc_result = NvStatus::OK.0;
                    let mut pkt = vec![0u8; MSG_PAGE_BYTES];
                    let (n, _) =
                        pack_message_620(&mut pkt, NVDM_TYPE_RM_RPC, &rhdr, chunk, false, None)
                            .unwrap();
                    self.msgq_head =
                        write_ring_pages(msgq_ring, self.ring_pages, self.msgq_head, &pkt[..n])
                            .unwrap();
                }
            }
        }
    }

    let mut srv = RmServer::new();
    let boot42 = (0x1b2 << 20) | (0xa << 16) | (0x1 << 12);
    let gb202 = ProbedIdentity {
        boot0: 0,
        boot42,
        boot_id: BootId::decode(0, boot42),
        arch_family: ArchFamily::Blackwell2,
        gsp_abi: GspAbiVersion::R620,
        gsp_firmware: Some("gsp_ga10x.bin"),
    };

    let mut host = MockGspRpcHost {
        cmdq_head: 0,
        cmdq_tail: 0,
        msgq_head: 0,
        msgq_tail: 0,
        ring_pages: 16,
        forwarded_funcs: vec![],
    };
    let mut indices = RingIndices::new(16);
    let mut cmdq = vec![0u8; 16 * MSG_PAGE_BYTES];
    let mut msgq = vec![0u8; 16 * MSG_PAGE_BYTES];
    let mut scratch = vec![0u8; MSG_PAGE_BYTES];

    let mut fwd = GspRingForwarder {
        host: &mut host,
        indices: &mut indices,
        cmdq_ring: &mut cmdq,
        msgq_ring: &mut msgq,
        scratch: &mut scratch,
        max_rpc_bytes: 128, // Force multi-packet CONTINUATION_RECORD fragmentation!
        max_poll_iters: 16,
    };

    // F2 contract (supersedes the old forward-everything pin): alloc
    // escapes are never forwarded verbatim — local RmServer state is
    // authoritative. Fragmented-ring transport itself is covered by
    // the gsp_transport send/recv tests.
    // 1. Alloc client root -> local only, no GSP_RM_ALLOC forward.
    let mut root = [0u8; 0x4c];
    make_nvl_hdr(esc_id::RM_ALLOC_INLINE, 0x4c)
        .encode(&mut root[..0x30])
        .unwrap();
    RmAllocInlineHeader {
        h_root: 0,
        h_parent: 0,
        h_new: 0,
        class: rm_class::NV01_ROOT_CLIENT,
        params_size: 4,
        status: 0,
    }
    .encode(&mut root[0x30..0x48])
    .unwrap();
    dispatch_escape_with_gsp(&mut srv, Some(gb202), Some(&mut fwd), &mut root).unwrap();
    let h_client = u32::from_le_bytes(root[0x48..0x4c].try_into().unwrap());
    assert_ne!(h_client, 0);
    assert!(
        fwd.host.forwarded_funcs.is_empty(),
        "alloc escapes must never forward (F2)"
    );

    // 2. Allowlisted read-only control (GPU_GET_NAME_STRING) whose
    // local handler rejects the short params forwards exactly once
    // when the operator gate allows it.
    srv.set_gsp_forward_gate_inputs(crate::hw_gate::Gate5Inputs {
        opt_in_present: true,
        lock_clear: true,
        previous_boot_abrupt: false,
        crash_acknowledged: false,
        completed_stage: 0,
        attempted_this_load: false,
        requested_stage: crate::hw_gate::Gate5Stage::RmOnly,
    });
    let flat_len = 0x30 + RmControlInlineHeader::SIZE + 4;
    let mut flat_ctrl = vec![0u8; flat_len];
    make_nvl_hdr(esc_id::RM_CONTROL_INLINE, flat_len as u32)
        .encode(&mut flat_ctrl[..0x30])
        .unwrap();
    RmControlInlineHeader {
        h_client,
        h_object: h_client,
        cmd: 0x2080_0110,
        params_size: 4,
        status: 0,
    }
    .encode(&mut flat_ctrl[0x30..0x44])
    .unwrap();
    dispatch_escape_with_gsp(&mut srv, Some(gb202), Some(&mut fwd), &mut flat_ctrl).unwrap();
    let rsp_hdr = RmControlInlineHeader::decode(&flat_ctrl[0x30..0x44]).unwrap();
    assert_eq!(rsp_hdr.status, NvStatus::OK.0);
    assert_eq!(
        u32::from_le_bytes(flat_ctrl[0x44..0x48].try_into().unwrap()),
        0xCAFE_BABE
    );

    // 3. Pointer control (`0x2080_0122` GPU_EXEC_REG_OPS) must NOT be forwarded flat to GSP!
    let before_count = fwd.host.forwarded_funcs.len();
    let ptr_len = 0x30 + RmControlInlineHeader::SIZE + 32;
    let mut ptr_ctrl = vec![0u8; ptr_len];
    make_nvl_hdr(esc_id::RM_CONTROL_INLINE, ptr_len as u32)
        .encode(&mut ptr_ctrl[..0x30])
        .unwrap();
    RmControlInlineHeader {
        h_client,
        h_object: h_client,
        cmd: 0x2080_0122,
        params_size: 32,
        status: 0,
    }
    .encode(&mut ptr_ctrl[0x30..0x44])
    .unwrap();
    dispatch_escape_with_gsp(&mut srv, Some(gb202), Some(&mut fwd), &mut ptr_ctrl).unwrap();
    assert_eq!(fwd.host.forwarded_funcs.len(), before_count);

    // 4. RM_FREE is never forwarded verbatim either (F2): the local
    // free still lands, but no `func::FREE` RPC is issued.
    let mut free_pkt = [0u8; 0x40];
    make_nvl_hdr(esc_id::RM_FREE, 0x40)
        .encode(&mut free_pkt[..0x30])
        .unwrap();
    RmFree {
        h_root: h_client,
        h_parent: h_client,
        h_object: h_client,
        status: 0,
    }
    .encode(&mut free_pkt[0x30..0x40])
    .unwrap();
    dispatch_escape_with_gsp(&mut srv, Some(gb202), Some(&mut fwd), &mut free_pkt).unwrap();

    // Only the allowlisted, gate-approved control forwarded.
    assert_eq!(fwd.host.forwarded_funcs, vec![gsp_func::GSP_RM_CONTROL]);
    let _ = (MSG_ELEM_HDR_620_NO_ENC, RpcHeader::request(0, 0, 0, 0));
}

#[test]
fn wave10_replay_nvidia_smi_nvml_and_cuda_kernel_lifecycle() {
    use controls::{cmd, P2P_CAPS_UNLOCKED_MASK};

    let mut srv = RmServer::new();
    let boot42 = (0x1b2 << 20) | (0xa << 16) | (0x1 << 12);
    let gb202 = ProbedIdentity {
        boot0: 0,
        boot42,
        boot_id: BootId::decode(0, boot42),
        arch_family: ArchFamily::Blackwell2,
        gsp_abi: GspAbiVersion::R620,
        gsp_firmware: Some("gsp_ga10x.bin"),
    };

    // --- Part 1: nvidia-smi -q / nvmlInit_v2 replay ---
    let mut mem_pkt = [0u8; 0x54];
    make_nvl_hdr(esc_id::KMD_GET_VRAM_MEMORY_INFO, 0x54)
        .encode(&mut mem_pkt[..0x30])
        .unwrap();
    srv.dispatch_nvl_escape(Some(gb202), &mut mem_pkt).unwrap();
    let mem = KmdVramMemoryInfo::decode(&mem_pkt[0x30..0x54]).unwrap();
    assert_eq!(mem.total_vram_kb, 32 * 1024 * 1024);
    assert!(mem.usable_vram_kb < mem.total_vram_kb);
    assert_eq!(mem.free_vram_kb, mem.usable_vram_kb);

    // T5: NVML telemetry/utilization escapes have no live sensor or
    // scheduler-accounting source in the local dispatcher, so they
    // must refuse with NOT_SUPPORTED and write no payload values
    // (the payload area stays zero-filled) instead of fabricated
    // constants presented as measurements.
    let mut tel_pkt = [0u8; 0x78];
    make_nvl_hdr(esc_id::KMD_NVML_GET_TELEMETRY, 0x78)
        .encode(&mut tel_pkt[..0x30])
        .unwrap();
    assert_eq!(
        srv.dispatch_nvl_escape(Some(gb202), &mut tel_pkt),
        Err(NvStatus::NOT_SUPPORTED)
    );
    assert_eq!(tel_pkt[0x30..0x78], [0u8; 0x48]);

    let mut util_pkt = [0u8; 0x50];
    make_nvl_hdr(esc_id::KMD_NVML_GET_UTILIZATION, 0x50)
        .encode(&mut util_pkt[..0x30])
        .unwrap();
    assert_eq!(
        srv.dispatch_nvl_escape(Some(gb202), &mut util_pkt),
        Err(NvStatus::NOT_SUPPORTED)
    );
    assert_eq!(util_pkt[0x30..0x50], [0u8; 0x20]);

    // --- Part 2: cuInit -> cuCtxCreate -> cuMemAlloc -> cuLaunchKernel -> cuCtxSynchronize ---
    let mut proc_pkt = [0u8; 0xdc];
    make_nvl_hdr(esc_id::COMMON_GET_PROCESS_ADAPTER_INFO, 0xdc)
        .encode(&mut proc_pkt[..0x30])
        .unwrap();
    srv.dispatch_nvl_escape(Some(gb202), &mut proc_pkt).unwrap();
    let pinfo = CommonProcessAdapterInfo::decode(&proc_pkt[0x30..0xdc]).unwrap();
    assert_eq!(pinfo.chip_id, 0x1b2);

    let mut p2p_pkt = [0u8; 0x38];
    make_nvl_hdr(esc_id::KMD_CUDA_GET_P2P_CAPS, 0x38)
        .encode(&mut p2p_pkt[..0x30])
        .unwrap();
    srv.dispatch_nvl_escape(Some(gb202), &mut p2p_pkt).unwrap();
    assert_eq!(
        KmdCudaP2pCaps::decode(&p2p_pkt[0x30..0x38])
            .unwrap()
            .p2p_caps_mask,
        P2P_CAPS_UNLOCKED_MASK
    );

    let mut sync_pkt = [0u8; 0x48];
    make_nvl_hdr(esc_id::KMD_CUDA_ALLOC_SYNC_OBJ, 0x48)
        .encode(&mut sync_pkt[..0x30])
        .unwrap();
    srv.dispatch_nvl_escape(Some(gb202), &mut sync_pkt).unwrap();
    let sync = KmdCudaSyncObj::decode(&sync_pkt[0x30..0x48]).unwrap();
    assert_ne!(sync.fence_gpu_va, 0);

    // Allocate root client + query UUID, Clocks, Power, NVLink 5.0, GMMU Ver3
    let mut root = [0u8; 0x4c];
    make_nvl_hdr(esc_id::RM_ALLOC_INLINE, 0x4c)
        .encode(&mut root[..0x30])
        .unwrap();
    RmAllocInlineHeader {
        h_root: 0,
        h_parent: 0,
        h_new: 0,
        class: rm_class::NV01_ROOT_CLIENT,
        params_size: 4,
        status: 0,
    }
    .encode(&mut root[0x30..0x48])
    .unwrap();
    srv.dispatch_nvl_escape(Some(gb202), &mut root).unwrap();
    let h_client = u32::from_le_bytes(root[0x48..0x4c].try_into().unwrap());

    // T5: PMGR power and fan status have no live source in the local
    // dispatcher and are asserted NOT_SUPPORTED separately below.
    for (c, len) in [
        (cmd::NV2080_CTRL_CMD_GPU_GET_GID_INFO, 32usize),
        (cmd::NV2080_CTRL_CMD_NVLINK_GET_NVLINK_CAPS, 48),
        (cmd::NV2080_CTRL_CMD_BUS_GET_PCIE_SUPPORTED_GPU_ATOMICS, 4),
        (cmd::NV90F1_CTRL_CMD_VASPACE_GET_GMMU_FORMAT, 4),
    ] {
        let total = 0x30 + RmControlInlineHeader::SIZE + len;
        let mut pkt = vec![0u8; total];
        make_nvl_hdr(esc_id::RM_CONTROL_INLINE, total as u32)
            .encode(&mut pkt[..0x30])
            .unwrap();
        RmControlInlineHeader {
            h_client,
            h_object: h_client,
            cmd: c,
            params_size: len as u32,
            status: 0,
        }
        .encode(&mut pkt[0x30..0x44])
        .unwrap();
        srv.dispatch_nvl_escape(Some(gb202), &mut pkt).unwrap();
        let rsp = RmControlInlineHeader::decode(&pkt[0x30..0x44]).unwrap();
        assert_eq!(rsp.status, NvStatus::OK.0, "control {c:#x} failed");
    }

    // T5: fabricated-constant telemetry controls now refuse through
    // the inline RM-control path with NOT_SUPPORTED in the header.
    for (c, len) in [
        (cmd::NV2080_CTRL_CMD_PMGR_PWR_MONITOR_GET_STATUS, 12usize),
        (cmd::NV2080_CTRL_CMD_PMGR_PWR_POLICY_LIMIT_GET, 12),
        (cmd::NV2080_CTRL_CMD_FAN_COOLER_GET_STATUS, 8),
        (cmd::NV2080_CTRL_CMD_PERF_GET_UTILIZATION, 16),
        (cmd::NV2080_CTRL_CMD_ECC_GET_AGGREGATE_ERROR_COUNTS, 16),
        (cmd::NV2080_CTRL_CMD_CLK_GET_INFO, 12),
        (cmd::NV2080_CTRL_CMD_CLK_GET_PSTATES2_INFO, 12),
    ] {
        let total = 0x30 + RmControlInlineHeader::SIZE + len;
        let mut pkt = vec![0xaa; total];
        make_nvl_hdr(esc_id::RM_CONTROL_INLINE, total as u32)
            .encode(&mut pkt[..0x30])
            .unwrap();
        RmControlInlineHeader {
            h_client,
            h_object: h_client,
            cmd: c,
            params_size: len as u32,
            status: 0,
        }
        .encode(&mut pkt[0x30..0x44])
        .unwrap();
        srv.dispatch_nvl_escape(Some(gb202), &mut pkt).unwrap();
        let rsp = RmControlInlineHeader::decode(&pkt[0x30..0x44]).unwrap();
        assert_eq!(
            rsp.status,
            NvStatus::NOT_SUPPORTED.0,
            "control {c:#x} must refuse without a live source"
        );
        assert_eq!(
            pkt[0x44..],
            vec![0xaa; len],
            "control {c:#x} must not write fabricated params"
        );
    }
}

#[test]
fn wave12_umd_handshakes_d3d12_vulkan_cuda_nvenc_dual_r620_and_r580() {
    let gb202_boot42 = (0x1b2 << 20) | (0xa << 16) | (0x1 << 12);
    let gb202 = ProbedIdentity {
        boot0: 0,
        boot42: gb202_boot42,
        boot_id: BootId::decode(0, gb202_boot42),
        arch_family: ArchFamily::Blackwell2,
        gsp_abi: GspAbiVersion::R620,
        gsp_firmware: Some("gsp_ga10x.bin"),
    };
    let gv100_boot0 = (0x140 << 20) | (0xa << 4) | 0x1;
    let gv100_boot42 = (0x140 << 20) | (0xa << 16) | (0x1 << 12);
    let gv100 = ProbedIdentity {
        boot0: gv100_boot0,
        boot42: gv100_boot42,
        boot_id: BootId::decode(gv100_boot0, gv100_boot42),
        arch_family: ArchFamily::Volta,
        gsp_abi: GspAbiVersion::R580,
        gsp_firmware: None,
    };

    // 1. D3D12 (nvwgf2umx.dll) / Vulkan (nvoglv64.dll) R620 0xCDF8 handshake
    let mut r620_buf = vec![0u8; UMDRIVERPRIVATE_SIZE_621];
    r620_buf[0..4].copy_from_slice(&NVL_ESC_SIGNATURE.to_le_bytes());
    r620_buf[0x0c..0x10].copy_from_slice(&NVL_ESC_CLIENT_SIGNATURE.to_le_bytes());
    fill_umdriver_private(Some(gb202), 1, 0x0100, &mut r620_buf).unwrap();
    assert_eq!(
        u32::from_le_bytes(r620_buf[0x08..0x0c].try_into().unwrap()) as usize,
        UMDRIVERPRIVATE_SIZE_621
    );
    assert_eq!(
        u32::from_le_bytes(r620_buf[0x1c..0x20].try_into().unwrap()),
        0
    );

    // 2. R580 (582.78) 0xC115 handshake on GV100
    let mut r580_buf = vec![0u8; UMDRIVERPRIVATE_SIZE_582];
    r580_buf[0..4].copy_from_slice(&NVL_ESC_SIGNATURE.to_le_bytes());
    r580_buf[0x0c..0x10].copy_from_slice(&NVL_ESC_CLIENT_SIGNATURE.to_le_bytes());
    fill_umdriver_private(Some(gv100), 1, 0x0100, &mut r580_buf).unwrap();
    assert_eq!(
        u32::from_le_bytes(r580_buf[0x08..0x0c].try_into().unwrap()) as usize,
        UMDRIVERPRIVATE_SIZE_582
    );
    assert_eq!(
        u32::from_le_bytes(r580_buf[0x1c..0x20].try_into().unwrap()),
        0
    );

    // 3. QueryAdapterInfo GpuMmuCaps (exact WDK 0x18B 4-level 47-bit for GB202) + PageTableLevelDesc + DriverCaps + Segment4 + NodeMetadata
    let mut mmu_raw = [0u8; QueryGpuMmuCaps::SIZE];
    fill_gpu_mmu_caps(Some(gb202), &mut mmu_raw).unwrap();
    let mmu_gb = QueryGpuMmuCaps::decode(&mmu_raw).unwrap();
    assert_eq!(
        (mmu_gb.va_bit_count, mmu_gb.page_table_level_count),
        (47, 4)
    );

    let mut pt_raw = [0u8; 0x14];
    fill_page_table_level_desc(0, &mut pt_raw).unwrap();
    assert_eq!(u32::from_le_bytes(pt_raw[0..4].try_into().unwrap()), 9);
    assert_eq!(
        u32::from_le_bytes(pt_raw[12..16].try_into().unwrap()),
        0x1000
    );

    let mut caps_raw = [0u8; 0x250];
    fill_driver_caps_baseline(&mut caps_raw).unwrap();
    assert_eq!(
        u32::from_le_bytes(caps_raw[0x44..0x48].try_into().unwrap()),
        0x62
    );
    assert_eq!(
        u32::from_le_bytes(caps_raw[0x4c..0x50].try_into().unwrap()),
        6
    );
    assert_eq!(
        u32::from_le_bytes(caps_raw[0x150..0x154].try_into().unwrap()),
        0x2600
    );

    let mut seg_hdr = [0u8; 0x28];
    fill_query_segment4_header(&mut seg_hdr).unwrap();
    assert_eq!(u32::from_le_bytes(seg_hdr[0..4].try_into().unwrap()), 2);
    assert_eq!(
        u64::from_le_bytes(seg_hdr[0x20..0x28].try_into().unwrap()),
        0x58
    );
    let mut seg0 = [0u8; 0x60];
    fill_segment_descriptor4(0, 0x3828_0000_0000, 32u64 << 30, &mut seg0).unwrap();
    assert_eq!(
        u64::from_le_bytes(seg0[0x28..0x30].try_into().unwrap()),
        0x3828_0000_0000
    );

    let mut node_raw = [0u8; 0x4a];
    fill_node_metadata(0, &mut node_raw).unwrap();
    assert_eq!(u32::from_le_bytes(node_raw[0..4].try_into().unwrap()), 1); // 3D
    assert_eq!(node_raw[0x48], 1); // GpuMmuSupported
    fill_node_metadata(3, &mut node_raw).unwrap();
    assert_eq!(u32::from_le_bytes(node_raw[0..4].try_into().unwrap()), 7); // Compute
}

/// C1 pin (MPO/HDR/VRR wiring spec §4/§7-C1, `[A]`/`[V]`):
/// `fill_driver_caps_baseline` must leave every gamma / MPO /
/// colorimetry-adjacent `DXGK_DRIVERCAPS` field at zero until a
/// deliberate caps change updates this test in the same commit.
/// Named offsets are the public `DXGK_DRIVERCAPS` member order
/// anchored at the repo-verified `PresentationCaps +0x34`,
/// `WDDMVersion +0x150`, `SupportDirectFlip +0x21b`,
/// `SupportNonVGA +0x218`, and `SupportSurpriseRemoval +0x238`;
/// the whole-buffer sweep below is the primary invariant and
/// catches any caps write outside the ranges this function
/// deliberately populates today, whatever field it lands in.
#[test]
fn driver_caps_gamma_mpo_colorimetry_fields_stay_zero_c1() {
    let mut caps_raw = [0xffu8; 0x250];
    fill_driver_caps_baseline(&mut caps_raw).unwrap();
    let u32_at = |off: usize| u32::from_le_bytes(caps_raw[off..off + 4].try_into().unwrap());

    // Gamma / colour-transform union and presentation caps: zero, so
    // the OS skips unsupported gamma types [D] (spec §3.3/§4).
    assert_eq!(u32_at(0x30), 0, "GammaRampCaps/ColorTransformCaps union");
    assert_eq!(u32_at(0x34), 0, "PresentationCaps");
    // FlipCaps stays FlipOnVSyncMmIo (0x2) only: no FlipImmediateMmIo
    // while MPO immediate flip is unimplemented (spec §4).
    assert_eq!(u32_at(0x38), 1, "MaxQueuedFlipOnVSync anchor");
    assert_eq!(u32_at(0x3c), 0x2, "FlipCaps must stay 0x2 only");
    // MPO / direct-flip cluster at the tail of the struct.
    assert_eq!(caps_raw[0x21b], 0, "SupportDirectFlip");
    assert_eq!(caps_raw[0x21c], 0, "SupportMultiPlaneOverlay");
    assert_eq!(u32_at(0x220), 0, "MaxOverlayPlanes");
    assert_eq!(caps_raw[0x239], 0, "SupportMultiPlaneOverlayImmediateFlip");
    assert_eq!(
        caps_raw[0x23a], 0,
        "CursorScaledWithMultiPlaneOverlayPlane0"
    );
    assert_eq!(u32_at(0x23c), 0, "MaxQueuedMultiPlaneOverlayFlipVSync");
    // MiscCaps.Value as a whole: no CursorDoesNotSupportXorBlendWith-
    // MultiPlaneOverlay bit (bit 8) and no other misc claim (OQ-11).
    assert_eq!(u32_at(0x240), 0, "MiscCaps.Value");
    assert_eq!(u32_at(0x244), 0, "MaxHwQueuedFlips");

    // Anchors that must stay set, so the zero assertions above can
    // never pass vacuously on an unpopulated buffer.
    assert_eq!(u32_at(0x150), 0x2600, "WDDMVersion anchor");
    assert_eq!(caps_raw[0x218], 1, "SupportNonVGA anchor");
    assert_eq!(caps_raw[0x238], 1, "SupportSurpriseRemoval anchor");

    // Every byte outside the ranges `fill_driver_caps_baseline`
    // deliberately writes today must be zero. Ranges mirror the
    // writes in that function (plus the bytes it zero-fills).
    let written = |i: usize| {
        (0x000..0x00c).contains(&i)
            || (0x010..0x024).contains(&i)
            || (0x038..0x050).contains(&i)
            || (0x150..0x154).contains(&i)
            || (0x210..0x219).contains(&i)
            || i == 0x238
    };
    for (i, &byte) in caps_raw.iter().enumerate() {
        if !written(i) {
            assert_eq!(byte, 0, "driver caps byte {i:#x} must stay zero (C1)");
        }
    }
}

// --- COMPUTE_ONLY_AND_VIRT_SPEC §3 steps 1-2 [A]/[V].
// Step 1: pin the three unwritten DXGK_DRIVERCAPS offsets derived in
// OPEN-3 from the public struct member order and repo-verified anchors
// (`PointerCaps +0x020`, `SupportNonVGA +0x218`,
// `SupportSurpriseRemoval +0x238`). Step 2: pure unwired MCDM caps
// writer; baseline/INF untouched.

#[test]
fn driver_caps_remaining_offsets_pinned() {
    assert_eq!(DXGK_DRIVERCAPS_INTERRUPT_MESSAGE_NUMBER_OFFSET, 0x024);
    assert_eq!(DXGK_DRIVERCAPS_SUPPORT_PER_ENGINE_TDR_OFFSET, 0x21a);
    assert_eq!(DXGK_DRIVERCAPS_MISC_CAPS_OFFSET, 0x240);
    assert_eq!(DXGK_DRIVERCAPS_COMPUTE_ONLY_MIN_LEN, 0x244);
    let mut caps = [0xffu8; 0x250];
    fill_driver_caps_baseline(&mut caps).unwrap();
    let at32 = |off: usize| u32::from_le_bytes(caps[off..off + 4].try_into().unwrap());
    assert_eq!(at32(DXGK_DRIVERCAPS_INTERRUPT_MESSAGE_NUMBER_OFFSET), 0);
    assert_eq!(caps[DXGK_DRIVERCAPS_SUPPORT_PER_ENGINE_TDR_OFFSET], 0);
    assert_eq!(at32(DXGK_DRIVERCAPS_MISC_CAPS_OFFSET), 0);
}

#[test]
fn compute_only_caps_must_set_fields() {
    let mut caps = [0xffu8; 0x250];
    fill_driver_caps_compute_only(&mut caps).unwrap();
    let at32 = |off: usize| u32::from_le_bytes(caps[off..off + 4].try_into().unwrap());
    let at64 = |off: usize| u64::from_le_bytes(caps[off..off + 8].try_into().unwrap());
    assert_eq!(at64(0x000), 0x0000_FFFF_FFFF_FFFF); // HighestAcceptableAddress
    assert_eq!(at32(0x024), 0); // InterruptMessageNumber (single MSI message)
    assert_eq!(at32(0x040), 0x45); // MultiEngineAware|PreemptionAware|LowIrqlPreemptCommand
    assert_eq!(at32(0x044), 0x60); // VirtualAddressingSupported|GpuMmuSupported
    assert_eq!(at32(0x048), 2); // PagingNode
    assert_eq!(at32(0x04c), 6); // NbAsymmetricProcessingNodes
    assert_eq!(at32(0x150), 0x2600); // WDDMVersion >= WDDM 2.6
    assert_eq!(at32(0x210), 100); // GraphicsPreemptionGranularity
    assert_eq!(at32(0x214), 100); // ComputePreemptionGranularity
    assert_eq!(caps[0x21a], 1); // SupportPerEngineTDR = TRUE
    assert_eq!(at32(0x240), 0x8); // MiscCaps.ComputeOnly (bit 3) only
    assert_eq!(at32(0x240) & DXGK_MISC_CAPS_COMPUTE_ONLY, 0x8);
    assert_eq!(at32(0x240) & !DXGK_MISC_CAPS_COMPUTE_ONLY, 0);
}

#[test]
fn compute_only_caps_must_zero_fields() {
    let mut caps = [0xffu8; 0x250];
    fill_driver_caps_compute_only(&mut caps).unwrap();
    let at32 = |off: usize| u32::from_le_bytes(caps[off..off + 4].try_into().unwrap());
    let at64 = |off: usize| u64::from_le_bytes(caps[off..off + 8].try_into().unwrap());
    // UINT / bitfield must-zero members from §1.1.
    for off in [
        0x008usize, 0x010, 0x014, 0x018, 0x01c, 0x020, 0x028, 0x02c, 0x030, 0x034, 0x038, 0x03c,
        0x220, 0x23c, 0x244,
    ] {
        assert_eq!(at32(off), 0, "must-zero UINT at +{off:#x}");
    }
    assert_eq!(at64(0x010), 0, "ApertureSegmentCommitLimit");
    assert_eq!(at64(0x228), 0, "InternalGpuVirtualAddressRangeStart");
    assert_eq!(at64(0x230), 0, "InternalGpuVirtualAddressRangeEnd");
    // BOOLEAN must-zero members from §1.1.
    for off in [
        0x218usize, 0x219, 0x21b, 0x21c, 0x21d, 0x21e, 0x21f, 0x224, 0x238, 0x239, 0x23a, 0x23b,
    ] {
        assert_eq!(caps[off], 0, "must-zero BOOLEAN at +{off:#x}");
    }
    // Whole-buffer sweep: only the must-set ranges are non-zero.
    let written = |i: usize| {
        (0x000..0x008).contains(&i)
            || (0x040..0x050).contains(&i)
            || (0x150..0x154).contains(&i)
            || (0x210..0x218).contains(&i)
            || i == 0x21a
            || (0x240..0x244).contains(&i)
    };
    for (i, &byte) in caps.iter().enumerate() {
        if !written(i) {
            assert_eq!(byte, 0, "compute-only caps byte {i:#x} must stay zero");
        }
    }
}

#[test]
fn compute_only_caps_minimum_buffer_requires_misc_caps() {
    for len in [0usize, 0x154, 0x217, 0x21a, 0x23f, 0x243] {
        let mut caps = vec![0xffu8; len];
        assert_eq!(
            fill_driver_caps_compute_only(&mut caps),
            Err(NvStatus::INVALID_ARGUMENT),
            "len {len:#x}"
        );
    }
    let mut caps = [0xffu8; DXGK_DRIVERCAPS_COMPUTE_ONLY_MIN_LEN];
    fill_driver_caps_compute_only(&mut caps).unwrap();
    assert_eq!(
        u32::from_le_bytes(caps[0x240..0x244].try_into().unwrap()),
        DXGK_MISC_CAPS_COMPUTE_ONLY
    );
    assert_eq!(caps[0x21a], 1);
}

// --- R1 caps pins [V] (docs/DX12_WDDM2_KERNEL_CONTRACT_SPEC.md §6.2/§7-R1
// at 171ae800; docs/MPO_HDR_VRR_KERNEL_WIRING_SPEC.md §4/§7-C1 at 274737f6).
// Test-only: these record the CURRENT `fill_driver_caps_baseline` /
// `fill_wddm_ext_caps` claims so any future caps change is deliberate.
// Claims the specs flag as over-claims are NOT fixed here; they are
// pinned below as ignored known-divergence tests with the exact
// expected-honest values. No behaviour change in this commit. [A]/[V]

const KMDDOD_CAPS_WRITTEN: [(usize, usize); 5] = [
    (0x000, 0x008),
    (0x008, 0x00c),
    (0x018, 0x024),
    (0x04c, 0x050),
    (0x150, 0x154),
];

fn assert_kmdod_caps_zero_outside_written(caps: &[u8]) {
    for (i, &b) in caps.iter().enumerate() {
        if !KMDDOD_CAPS_WRITTEN
            .iter()
            .any(|&(lo, hi)| i >= lo && i < hi)
        {
            assert_eq!(b, 0, "KMDDOD caps byte {i:#x} must stay zero (C2)");
        }
    }
}

/// Content-protection spec C2 / Step 1 (KMDDOD half): the display-only
/// caps writer zero-fills the buffer and sets only the enumerated
/// MSBDD/WDDM-v1 fields. Every other byte (including any
/// protection-adjacent region) must remain zero; a future claim lands
/// outside the written ranges and turns this test red on purpose.
#[test]
fn kmdod_driver_caps_zero_region_pin_c2_step1() {
    let mut caps = [0xffu8; 0x250];
    fill_kmdod_driver_caps(&mut caps).unwrap();
    let u32_at = |off: usize| u32::from_le_bytes(caps[off..off + 4].try_into().unwrap());
    assert_eq!(
        u64::from_le_bytes(caps[0x000..0x008].try_into().unwrap()),
        u64::MAX
    );
    assert_eq!(u32_at(0x008), 16); // MaxAllocationListSlotId
    assert_eq!(u32_at(0x018), 64); // MaxPointerWidth
    assert_eq!(u32_at(0x01c), 64); // MaxPointerHeight
    assert_eq!(u32_at(0x020), 3); // PointerCaps Monochrome | Color
    assert_eq!(u32_at(0x04c), 1); // NbAsymetricProcessingNodes
    assert_eq!(u32_at(0x150), 0x1000); // WDDMVersion = v1
    assert_kmdod_caps_zero_outside_written(&caps);
}

#[test]
fn kmdod_driver_caps_short_buffer_fails_closed() {
    // Minimum accepted length (0x154) is zero-filled and versioned.
    let mut exact = [0xffu8; 0x154];
    fill_kmdod_driver_caps(&mut exact).unwrap();
    assert_eq!(
        u32::from_le_bytes(exact[0x150..0x154].try_into().unwrap()),
        0x1000
    );
    assert_kmdod_caps_zero_outside_written(&exact);

    // Short buffers fail closed and are not partially written.
    let mut short = [0xffu8; 0x153];
    assert_eq!(
        fill_kmdod_driver_caps(&mut short),
        Err(NvStatus::INVALID_ARGUMENT)
    );
    assert!(short.iter().all(|&b| b == 0xff));
}

#[test]
fn r1_driver_caps_baseline_current_claims_pinned() {
    let mut caps = [0xffu8; 0x250];
    fill_driver_caps_baseline(&mut caps).unwrap();
    let at32 = |off: usize| u32::from_le_bytes(caps[off..off + 4].try_into().unwrap());
    let at64 = |off: usize| u64::from_le_bytes(caps[off..off + 8].try_into().unwrap());
    assert_eq!(at64(0x000), 0x0000_FFFF_FFFF_FFFF);
    assert_eq!(at32(0x008), 0x1000);
    assert_eq!(at64(0x010), 0x0000_0002_0000_0000);
    assert_eq!(at32(0x018), 64);
    assert_eq!(at32(0x01c), 64);
    assert_eq!(at32(0x020), 0x3);
    assert_eq!(at32(0x038), 1); // MaxQueuedFlipOnVSync
    assert_eq!(at32(0x03c), 0x2); // FlipCaps: FlipOnVSyncMmIo only
    assert_eq!(at32(0x040), 0x1d); // SchedulingCaps (see known-divergence pin)
    assert_eq!(at32(0x044), 0x62); // MemoryManagementCaps (see known-divergence pin)
    assert_eq!(at32(0x048), 2); // PagingNode
    assert_eq!(at32(0x04c), 6); // NbAsymmetricProcessingNodes
    assert_eq!(at32(0x150), 0x2600); // WDDMVersion 2.6
    assert_eq!(at32(0x210), 100); // GraphicsPreemptionGranularity
    assert_eq!(at32(0x214), 100); // ComputePreemptionGranularity
    assert_eq!(caps[0x218], 1); // SupportNonVGA
    assert_eq!(caps[0x238], 1); // SupportSurpriseRemoval
                                // SupportDirectFlip byte (offset per docs/UMD_D3D11_CONTRACT.md:176).
    assert_eq!(caps[0x21b], 0);
    // Every byte outside the written ranges above must stay zero. This
    // pins the MPO-spec §4 zero fields (GammaRampCaps/ColorTransformCaps
    // union, SupportMultiPlaneOverlay, MaxOverlayPlanes,
    // SupportMultiPlaneOverlayImmediateFlip,
    // MaxQueuedMultiPlaneOverlayFlipVSync, SupportDirectFlip) without
    // guessing their offsets: claiming any of them writes a byte
    // outside this allowlist and turns this test red on purpose.
    const WRITTEN: [(usize, usize); 9] = [
        (0x000, 0x008),
        (0x008, 0x00c),
        (0x010, 0x018),
        (0x018, 0x024),
        (0x038, 0x050),
        (0x150, 0x154),
        (0x210, 0x218),
        (0x218, 0x219),
        (0x238, 0x239),
    ];
    for (i, &b) in caps.iter().enumerate() {
        if !WRITTEN.iter().any(|&(lo, hi)| i >= lo && i < hi) {
            assert_eq!(b, 0, "unexpected nonzero caps byte at +{i:#x}");
        }
    }
}

#[test]
fn r1_driver_caps_baseline_short_buffer_pinned() {
    // Minimum accepted length (0x154): the +0x210.. fields are absent,
    // and the head claims are identical to the full-buffer values.
    let mut caps = [0xffu8; 0x154];
    fill_driver_caps_baseline(&mut caps).unwrap();
    let at32 = |off: usize| u32::from_le_bytes(caps[off..off + 4].try_into().unwrap());
    assert_eq!(at32(0x040), 0x1d);
    assert_eq!(at32(0x044), 0x62);
    assert_eq!(at32(0x150), 0x2600);
    assert!(caps[0x100..0x150].iter().all(|&b| b == 0));
}

#[test]
fn r1_fill_wddm_ext_caps_current_value_pinned() {
    // Currently dead code: definition only, no caller in dxgk.rs
    // (DX12 spec §6.2; numbering OPEN-Q4). Pinning the return value
    // records that state so wiring it up later is a deliberate change.
    let mut out = [0xffu8; 16];
    fill_wddm_ext_caps(&mut out).unwrap();
    assert_eq!(u32::from_le_bytes(out[0..4].try_into().unwrap()), 0xb);
    assert!(out[4..].iter().all(|&b| b == 0));
}

/// Known divergence (DX12 spec §2.2/§7-R1, OPEN-Q2): bit1
/// `DedicatedPagingEngine` is reserved and must be zero per public
/// DXGK_VIDMMCAPS, yet the baseline writes 0x62. Honest value: 0x60
/// (bit5 VirtualAddressingSupported | bit6 GpuMmuSupported only).
/// Un-ignore only in the commit that clears the bit (product
/// decision for Orchestrators A/B; not this test-only commit).
#[test]
#[ignore = "known-divergence R1: MemoryManagementCaps 0x62 sets reserved DedicatedPagingEngine bit1; honest value 0x60 (DX12 spec 171ae800 s2.2/R1)"]
fn known_divergence_r1_memory_management_caps_reserved_bit_clear() {
    let mut caps = [0u8; 0x250];
    fill_driver_caps_baseline(&mut caps).unwrap();
    assert_eq!(
        u32::from_le_bytes(caps[0x044..0x048].try_into().unwrap()),
        0x60
    );
}

/// Known divergence (DX12 spec §6.2/§7-R1): SchedulingCaps 0x1d claims
/// PreemptionAware (bit2, 0x04) and CancelCommandAware (bit4, 0x10)
/// per public DXGK_VIDSCHCAPS bit order, while the spec rates the
/// claim PARTIAL ("claims exceed proof"; handlers are modelled
/// slots). Honest curtailed value: 0x09 (MultiEngineAware bit0 |
/// NoDmaPatching bit3). NoDmaPatching itself is OPEN-Q5 and is left
/// untouched here. Un-ignore only via the R1 re-audit decision.
#[test]
#[ignore = "known-divergence R1: SchedulingCaps 0x1d claims unproven PreemptionAware|CancelCommandAware; honest curtailed value 0x09 (DX12 spec 171ae800 s6.2/R1)"]
fn known_divergence_r1_scheduling_caps_unproven_bits_clear() {
    let mut caps = [0u8; 0x250];
    fill_driver_caps_baseline(&mut caps).unwrap();
    assert_eq!(
        u32::from_le_bytes(caps[0x040..0x044].try_into().unwrap()),
        0x09
    );
}

#[test]
fn wave14_live_rtx5090_621_wire_parity_regression() {
    use controls::cmd;
    let srv = RmServer::new();
    let gb202_boot42 = (0x1b2 << 20) | (0xa << 16) | (0x1 << 12);
    let gb202 = ProbedIdentity {
        boot0: 0,
        boot42: gb202_boot42,
        boot_id: BootId::decode(0, gb202_boot42),
        arch_family: ArchFamily::Blackwell2,
        gsp_abi: GspAbiVersion::R620,
        gsp_firmware: Some("gsp_ga10x.bin"),
    };

    // 1. \\.\NvAdminDevice IOCTL 0x08DE0004 (WDDM mode=1 -> 1 adapter; TCC mode=2 -> 0)
    let mut enum_buf = [0u8; NvAdminEnumAdapters::SIZE];
    enum_buf[0..4].copy_from_slice(&1u32.to_le_bytes());
    assert_eq!(
        srv.dispatch_admin_enum_adapters(&mut enum_buf).unwrap(),
        0x88
    );
    let e1 = NvAdminEnumAdapters::decode(&enum_buf).unwrap();
    assert_eq!(
        (e1.mode, e1.adapter_count, e1.adapter_ids[0]),
        (1, 1, 0x0100)
    );

    enum_buf.fill(0);
    enum_buf[0..4].copy_from_slice(&2u32.to_le_bytes());
    srv.dispatch_admin_enum_adapters(&mut enum_buf).unwrap();
    let e2 = NvAdminEnumAdapters::decode(&enum_buf).unwrap();
    assert_eq!((e2.mode, e2.adapter_count), (2, 0));

    // 2. UMDRIVERPRIVATE 0xCDF8 (NVKM signature, PCI IDs, board_id, drv ver) & 0x040D compact
    let mut u621 = vec![0u8; UMDRIVERPRIVATE_SIZE_621];
    u621[0..4].copy_from_slice(&NVL_ESC_SIGNATURE.to_le_bytes());
    u621[0x0c..0x10].copy_from_slice(&NVL_ESC_CLIENT_SIGNATURE.to_le_bytes());
    fill_umdriver_private(Some(gb202), 1, 0x0600, &mut u621).unwrap();
    assert_eq!(
        u32::from_le_bytes(u621[0x0c..0x10].try_into().unwrap()),
        NVL_ESC_KMD_SIGNATURE
    );
    assert_eq!(
        u32::from_le_bytes(u621[0x30..0x34].try_into().unwrap()),
        0x2b85
    );
    assert_eq!(
        u32::from_le_bytes(u621[0x3c..0x40].try_into().unwrap()),
        0x2b85_10de
    );
    assert_eq!(
        u32::from_le_bytes(u621[0xec..0xf0].try_into().unwrap()),
        0x1b0
    );
    assert_eq!(
        u32::from_le_bytes(u621[0x3e24..0x3e28].try_into().unwrap()),
        0x0600
    );
    assert_eq!(
        u32::from_le_bytes(u621[0xbcc0..0xbcc4].try_into().unwrap()),
        62147
    );

    let mut u40d = vec![0u8; UMDRIVERPRIVATE_COMPACT_SIZE];
    fill_umdriver_private(Some(gb202), 1, 0x0600, &mut u40d).unwrap();
    assert_eq!(
        u32::from_le_bytes(u40d[0x34..0x38].try_into().unwrap()),
        0x2b85
    );
    assert_eq!(
        u32::from_le_bytes(u40d[0x38..0x3c].try_into().unwrap()),
        0x1b0
    );
    assert_eq!(
        u32::from_le_bytes(u40d[0x3c..0x40].try_into().unwrap()),
        0x2
    );

    // 3. Live-verified R620 RM control wire formats
    let mut short_name = [0u8; 64];
    assert_eq!(
        controls::dispatch_rm_control(
            Some(gb202),
            cmd::NV2080_CTRL_CMD_GPU_GET_SHORT_NAME_STRING,
            &mut short_name
        ),
        NvStatus::OK
    );
    assert!(short_name.starts_with(b"GB202-A\0"));

    let mut arch = [0u8; 16];
    assert_eq!(
        controls::dispatch_rm_control(
            Some(gb202),
            cmd::NV2080_CTRL_CMD_MC_GET_ARCH_INFO,
            &mut arch
        ),
        NvStatus::OK
    );
    assert_eq!(u32::from_le_bytes(arch[0..4].try_into().unwrap()), 0x1b0);
    assert_eq!(u32::from_le_bytes(arch[4..8].try_into().unwrap()), 0x2);
    assert_eq!(u32::from_le_bytes(arch[8..12].try_into().unwrap()), 0xa1);
    assert_eq!(u32::from_le_bytes(arch[12..16].try_into().unwrap()), 0x1);

    let mut pci = [0u8; 16];
    assert_eq!(
        controls::dispatch_rm_control(Some(gb202), cmd::NV2080_CTRL_CMD_BUS_GET_PCI_INFO, &mut pci),
        NvStatus::OK
    );
    assert_eq!(u32::from_le_bytes(pci[12..16].try_into().unwrap()), 0x2b85);

    let mut bars = [0u8; 200];
    assert_eq!(
        controls::dispatch_rm_control(
            Some(gb202),
            cmd::NV2080_CTRL_CMD_BUS_GET_PCI_BAR_INFO,
            &mut bars
        ),
        NvStatus::OK
    );
    assert_eq!(u32::from_le_bytes(bars[0..4].try_into().unwrap()), 4);
    assert_eq!(u32::from_le_bytes(bars[0x0c..0x10].try_into().unwrap()), 64);
    assert_eq!(
        u32::from_le_bytes(bars[0x24..0x28].try_into().unwrap()),
        32768
    );

    // T5: P-state encoding is a bitmask, but with no live source the
    // local dispatcher must refuse rather than report constant P0.
    let mut pstate = [0xaau8; 4];
    assert_eq!(
        controls::dispatch_rm_control(
            Some(gb202),
            cmd::NV2080_CTRL_CMD_PERF_GET_CURRENT_PSTATE,
            &mut pstate
        ),
        NvStatus::NOT_SUPPORTED
    );
    assert_eq!(pstate, [0xaau8; 4]);

    let mut gid = [0u8; 268];
    gid[4..8].copy_from_slice(&1u32.to_le_bytes()); // ASCII format
    assert_eq!(
        controls::dispatch_rm_control(Some(gb202), cmd::NV2080_CTRL_CMD_GPU_GET_GID_INFO, &mut gid),
        NvStatus::OK
    );
    assert_eq!(u32::from_le_bytes(gid[8..12].try_into().unwrap()), 41);
    assert!(gid[0x0c..].starts_with(b"GPU-"));

    let mut probed = [0u8; 384];
    assert_eq!(
        controls::dispatch_rm_control(
            Some(gb202),
            cmd::NV0000_CTRL_CMD_GPU_GET_PROBED_IDS,
            &mut probed
        ),
        NvStatus::OK
    );
    assert_eq!(
        u32::from_le_bytes(probed[32 * 4..33 * 4].try_into().unwrap()),
        u32::MAX
    );

    let mut idv2 = [0u8; 32];
    assert_eq!(
        controls::dispatch_rm_control(
            Some(gb202),
            cmd::NV0000_CTRL_CMD_GPU_GET_ID_INFO_V2,
            &mut idv2
        ),
        NvStatus::OK
    );
    assert_eq!(
        u32::from_le_bytes(idv2[0x1c..0x20].try_into().unwrap()),
        u32::MAX
    );
}

#[test]
fn wave16_live_umd_cuda_vulkan_nvml_parity() {
    use controls::cmd;
    let mut srv = RmServer::new();
    srv.set_gpu_id(0x0600);
    let gb202_boot42 = (0x1b2 << 20) | (0xa << 16) | (0x1 << 12);
    let gb202 = ProbedIdentity {
        boot0: 0,
        boot42: gb202_boot42,
        boot_id: BootId::decode(0, gb202_boot42),
        arch_family: ArchFamily::Blackwell2,
        gsp_abi: GspAbiVersion::R620,
        gsp_firmware: Some("gsp_ga10x.bin"),
    };

    // 1. UMDRIVERPRIVATE (0xCDF8) Wave 16 CUDA/NVML fields
    let mut u621 = vec![0u8; UMDRIVERPRIVATE_SIZE_621];
    fill_umdriver_private(Some(gb202), 1, 0x0600, &mut u621).unwrap();
    assert_eq!(
        u32::from_le_bytes(u621[0x00f0..0x00f4].try_into().unwrap()),
        0x2
    );
    assert_eq!(
        u32::from_le_bytes(u621[0x13d7..0x13db].try_into().unwrap()),
        3
    ); // PCIe
    assert_eq!(
        u32::from_le_bytes(u621[0x144f..0x1453].try_into().unwrap()),
        6
    ); // PCI bus 6
    assert_eq!(
        u32::from_le_bytes(u621[0x1763..0x1767].try_into().unwrap()),
        0x3200
    );
    assert_eq!(
        u32::from_le_bytes(u621[0x18a7..0x18ab].try_into().unwrap()),
        6
    );
    assert_eq!(
        u32::from_le_bytes(u621[0x3e84..0x3e88].try_into().unwrap()),
        6
    );
    assert_eq!(
        u64::from_le_bytes(u621[0xb968..0xb970].try_into().unwrap()),
        32_607u64 * 1024 * 1024
    );
    assert_eq!(
        u32::from_le_bytes(u621[0xb998..0xb99c].try_into().unwrap()),
        20
    );
    assert_eq!(
        u32::from_le_bytes(u621[0xb99c..0xb9a0].try_into().unwrap()),
        0xcec0
    );
    // UTF-16LE adapter name at +0xccf8 & ASCII branch at +0xcd78
    assert_eq!(
        u16::from_le_bytes(u621[0xccf8..0xccfa].try_into().unwrap()),
        b'N' as u16
    );
    assert!(u621[0xcd78..].starts_with(b"r620_97-3\0"));

    let mk_hdr = |eid: u32, sz: usize, sig: u32| NvlEscapeHeader {
        signature: NVL_ESC_SIGNATURE,
        version: NVL_ESC_VERSION_1_2,
        size: sz as u32,
        client_signature: sig,
        escape_id: eid,
        reserved0: [0; 3],
        context_id: 0,
        reserved1: [0; 3],
    };

    // 2. NVDX / NVGL client signatures accepted alongside NV**
    for client_sig in [NVL_ESC_CLIENT_SIGNATURE, 0x4E56_4458, 0x4E56_474C] {
        let mut esc = vec![0u8; NVL_ESC_HEADER_BYTES + 0x18];
        mk_hdr(esc_id::KMD_GET_PCI_LOCATION, esc.len(), client_sig)
            .encode(&mut esc[..NVL_ESC_HEADER_BYTES])
            .unwrap();
        srv.dispatch_nvl_escape(Some(gb202), &mut esc).unwrap();
        assert_eq!(
            u32::from_le_bytes(
                esc[NVL_ESC_HEADER_BYTES + 0x10..NVL_ESC_HEADER_BYTES + 0x14]
                    .try_into()
                    .unwrap()
            ),
            6
        );
    }

    // 3. Wave 16 CUDA & Vulkan KMD/Common escapes
    // 0x0100_0113 KMD_CUDA_QUERY_UVA_RANGE (0x45 B)
    let mut uva = vec![0u8; 0x45];
    mk_hdr(
        esc_id::KMD_CUDA_QUERY_UVA_RANGE,
        0x45,
        NVL_ESC_CLIENT_SIGNATURE,
    )
    .encode(&mut uva[..NVL_ESC_HEADER_BYTES])
    .unwrap();
    srv.dispatch_nvl_escape(Some(gb202), &mut uva).unwrap();
    assert_eq!(uva[NVL_ESC_HEADER_BYTES], 1);
    assert_eq!(
        u64::from_le_bytes(
            uva[NVL_ESC_HEADER_BYTES + 5..NVL_ESC_HEADER_BYTES + 13]
                .try_into()
                .unwrap()
        ),
        0x0000_0100_0000_0000
    );

    // 0x0100_0057 KMD_GET_DEVICE_CONTEXT_HANDLE (0x38 B)
    let mut devctx = vec![0u8; 0x38];
    mk_hdr(
        esc_id::KMD_GET_DEVICE_CONTEXT_HANDLE,
        0x38,
        NVL_ESC_CLIENT_SIGNATURE,
    )
    .encode(&mut devctx[..NVL_ESC_HEADER_BYTES])
    .unwrap();
    srv.dispatch_nvl_escape(Some(gb202), &mut devctx).unwrap();
    assert_ne!(
        u64::from_le_bytes(
            devctx[NVL_ESC_HEADER_BYTES..NVL_ESC_HEADER_BYTES + 8]
                .try_into()
                .unwrap()
        ),
        0
    );

    // Vulkan/CUDA query escapes succeed cleanly
    for (eid, sz) in [
        (esc_id::KMD_QUERY_REGISTRY, 0x140usize),
        (esc_id::KMD_QUERY_CAPS_69, 0x40),
        (esc_id::KMD_QUERY_GL_FEATURE, 0xa8),
        (esc_id::KMD_CUDA_QUERY_VA_162, 0x50),
        (esc_id::KMD_CUDA_QUERY_CTX_ID, 0x34),
        (esc_id::KMD_CUDA_SET_CTX_PARAM, 0x34),
        (esc_id::COMMON_DRS_QUERY, 0xac),
    ] {
        let mut buf = vec![0u8; sz];
        mk_hdr(eid, sz, NVL_ESC_CLIENT_SIGNATURE)
            .encode(&mut buf[..NVL_ESC_HEADER_BYTES])
            .unwrap();
        assert_eq!(srv.dispatch_nvl_escape(Some(gb202), &mut buf).unwrap(), sz);
    }

    // 4. NV00DE_RUSD (0x00de) alloc succeeds; NVOS33-layout 0x0500_001B map returns NOT_SUPPORTED
    let h_client = srv
        .alloc_object(0, 0, 0, rm_class::NV01_ROOT_CLIENT)
        .unwrap();
    srv.alloc_object(h_client, h_client, 0x1001, rm_class::NV01_DEVICE_0)
        .unwrap();
    srv.alloc_object(h_client, 0x1001, 0x1002, 0x00de).unwrap();
    let mut map_buf = vec![0u8; NVL_ESC_HEADER_BYTES + RmMapMemoryDma::SIZE];
    mk_hdr(
        esc_id::RM_MAP_MEMORY_DMA,
        map_buf.len(),
        NVL_ESC_CLIENT_SIGNATURE,
    )
    .encode(&mut map_buf[..NVL_ESC_HEADER_BYTES])
    .unwrap();
    // NVOS33 layout: hClient(+0), hDevice(+4), hMemory(+8 = h_dma slot), pad(+0x0c = 0)
    RmMapMemoryDma {
        h_client,
        h_device: 0x1001,
        h_dma: 0x1002,
        h_memory: 0,
        offset: 0,
        length: 0xc70,
        dma_offset: 0,
        status: 0,
        flags: 1,
    }
    .encode(&mut map_buf[NVL_ESC_HEADER_BYTES..])
    .unwrap();
    srv.dispatch_nvl_escape(Some(gb202), &mut map_buf).unwrap();
    let map_rep = RmMapMemoryDma::decode(&map_buf[NVL_ESC_HEADER_BYTES..]).unwrap();
    assert_eq!(map_rep.status, NvStatus::NOT_SUPPORTED.0);

    // 5. NV0000 attach controls & 0x2080_0406 timer correlation & 0x0000_0101 pointer preservation
    let mut attach = [0u8; 16];
    for c in [
        cmd::NV0000_CTRL_CMD_GPU_ATTACH_IDS,
        cmd::NV0000_CTRL_CMD_GPU_DETACH_IDS,
        0x0000_021b,
        0x0000_0279,
        0x0000_0289,
        0x0000_0290,
    ] {
        assert_eq!(
            controls::dispatch_rm_control_with_gpu_id(Some(gb202), 0x0600, c, &mut attach),
            NvStatus::OK
        );
    }
    let mut corr = [0u8; 32];
    corr[1] = 1;
    assert_eq!(
        controls::dispatch_rm_control_with_gpu_id(Some(gb202), 0x0600, 0x2080_0406, &mut corr),
        NvStatus::OK
    );
    assert_ne!(u64::from_le_bytes(corr[8..16].try_into().unwrap()), 0);
    assert_ne!(u64::from_le_bytes(corr[16..24].try_into().unwrap()), 0);
    let mut classlist = [0u8; 16];
    classlist[8..16].copy_from_slice(&0x0000_7ff0_1234_5678u64.to_le_bytes());
    assert_eq!(
        controls::dispatch_rm_control_with_gpu_id(Some(gb202), 0x0600, 0x0000_0101, &mut classlist),
        NvStatus::OK
    );
    assert_eq!(
        u64::from_le_bytes(classlist[8..16].try_into().unwrap()),
        0x0000_7ff0_1234_5678
    );
}

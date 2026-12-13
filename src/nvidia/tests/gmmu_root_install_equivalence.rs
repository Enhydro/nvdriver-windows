//! Equivalence pin: the pure-core SET_PAGE_DIRECTORY codec
//! encodes byte-identically to the hand-packed kernel frame in
//! `kernel-wddm/src/hw_exec.rs` `bind_vaspace_live` (main
//! 063fcaf7), so a later change can route that call site
//! through the codec safely. Evidence `[V]` offline test only;
//! no kernel code is touched or called here.
//!
//! Hand-pack golden replicated from hw_exec.rs (line cites on
//! 063fcaf7): buffer zeroed over `[..0x20]` (:1358), then
//! `+0x00 physAddress = pd4_pa` (:1359-1360), `+0x08
//! numEntries = 2` (:1361-1362), `+0x0c flags = 0x19`
//! SYSMEM_COH|ALL_CHANNELS|IGNORE_CHANNEL_BUSY (:1363-1364),
//! `+0x10 hVASpace = va_h` (:1365-1366); remaining bytes
//! (chId/subDeviceId/pasid at +0x14..0x20) stay zero from the
//! initial zeroing. Control id const at hw_exec.rs:82 is
//! `0x0080_1813`, forwarded with the 32 B slice at :1367-1372.

use nv_win_core::gpu::display::gmmu_root_install::{
    SetPageDirectoryParams, CMD_DMA_SET_PAGE_DIRECTORY, FLAGS_ALL_CHANNELS,
    FLAGS_APERTURE_SYSMEM_COH, FLAGS_IGNORE_CHANNEL_BUSY,
};

/// Byte-for-byte replication of the hw_exec.rs hand-pack logic
/// (zeroed 32 B buffer; four LE stores at 0x00/0x08/0x0c/0x10).
fn hand_packed(pd4_pa: u64, va_h: u32) -> [u8; 32] {
    let mut buf = [0u8; 0x20];
    buf[0x00..0x08].copy_from_slice(&pd4_pa.to_le_bytes());
    buf[0x08..0x0c].copy_from_slice(&2u32.to_le_bytes());
    buf[0x0c..0x10].copy_from_slice(&0x19u32.to_le_bytes());
    buf[0x10..0x14].copy_from_slice(&va_h.to_le_bytes());
    buf
}

fn codec_params(pd4_pa: u64, va_h: u32) -> SetPageDirectoryParams {
    SetPageDirectoryParams {
        phys_address: pd4_pa,
        num_entries: 2,
        flags: FLAGS_APERTURE_SYSMEM_COH | FLAGS_ALL_CHANNELS | FLAGS_IGNORE_CHANNEL_BUSY,
        h_vaspace: va_h,
        ch_id: 0,
        sub_device_id: 0,
        pasid: 0,
    }
}

#[test]
fn kernel_hand_pack_is_byte_identical_to_codec() {
    // Control-id const parity: hw_exec.rs:82 vs codec const.
    assert_eq!(CMD_DMA_SET_PAGE_DIRECTORY, 0x0080_1813);
    // Flag composition used by the kernel site equals 0x19.
    assert_eq!(
        FLAGS_APERTURE_SYSMEM_COH | FLAGS_ALL_CHANNELS | FLAGS_IGNORE_CHANNEL_BUSY,
        0x19
    );
    let cases: [(u64, u32); 5] = [
        (0x0000_0002_0000_0000, 0x42),
        (0, 0),
        (0xFFFF_FFFF_FFFF_FFFF, 0xFFFF_FFFF),
        (0x0000_0001_0000_2000, 0xAABB_CCDD),
        (0x1234_5678_9ABC_DEF0, 1),
    ];
    for (pd4_pa, va_h) in cases {
        let golden = hand_packed(pd4_pa, va_h);
        let mut encoded = [0u8; 32];
        assert_eq!(codec_params(pd4_pa, va_h).encode_to(&mut encoded), Ok(32));
        assert_eq!(
            encoded, golden,
            "codec frame must byte-match hw_exec hand-pack for pd4_pa={pd4_pa:#x} va_h={va_h:#x}"
        );
        assert_eq!(
            SetPageDirectoryParams::decode_from(&golden),
            Ok(codec_params(pd4_pa, va_h))
        );
    }
}

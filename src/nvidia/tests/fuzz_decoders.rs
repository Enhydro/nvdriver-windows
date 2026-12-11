//! Deterministic robustness fuzz for public decoders in `nv-win-core`
//! (P-Muse-5). Evidence `[V]` offline only: no hardware, no external
//! crates, fixed xorshift seeds, bounded iterations.
//!
//! Coverage is through public APIs only: gsp_rpc header decoders and
//! 620 unpack paths, rmapi escape dispatch on random buffers, EDID /
//! mode-list parsing, head-readback replies, DP link DPCD decoding,
//! Evo notifier + push-ring models, VBIOS/FWSEC/boot-image parsers,
//! the GSP sequencer command decoder, and MMU PTE decoding.
//!
//! A decoder that panics on hostile input fails its test. Owners:
//! rmapi/gsp_rpc/ga10x_gsp panics are fixed in place; panics in other
//! agents' files are recorded as `#[ignore = "known panic: ..."]`
//! reproducers with the exact input (see docs/FUZZ_SUITE.md).

use nv_win_abi::wddm::NVL_ESC_SIGNATURE;
use nv_win_core::gpu::chip_arch::ArchFamily;
use nv_win_core::gpu::display::dcb::{parse_dcb4x, DcbOutputEntry, MAX_DCB_OUTPUTS};
use nv_win_core::gpu::display::dp_link_model::{
    parse_adjust, parse_lane_status, parse_receiver_caps,
};
use nv_win_core::gpu::display::edid::{parse_base_block, parse_cta_block, parse_extension};
use nv_win_core::gpu::display::evo_notifier::{arm_notifier, decode_notifier, NotifierClass};
use nv_win_core::gpu::display::evo_ring::PushRing;
use nv_win_core::gpu::display::head_readback::{
    decode_connector_data_reply, decode_dfp_get_info_reply, decode_dp_link_config_reply,
    decode_edid_buffer_size, decode_or_get_info_reply, decode_pixel_clock_reply,
    decode_scanline_reply, decode_system_get_active_reply, decode_vblank_reply,
};
use nv_win_core::gpu::display::mode_list::{build_from_edid, nearest_mode, to_klog};
use nv_win_core::gpu::fsp::parse_fmc;
use nv_win_core::gpu::ga10x_booter;
use nv_win_core::gpu::ga10x_bootloader;
use nv_win_core::gpu::ga10x_fwsec::parse_fwsec;
use nv_win_core::gpu::ga10x_gsp::{find_vbios_bit_offset, parse_riscv_bootloader};
use nv_win_core::gpu::ga10x_r570::parse_msg_element;
use nv_win_core::gpu::gsp_image::GspElfImage;
use nv_win_core::gpu::gsp_rpc::{
    pack_message_620, unpack_message_620, unpack_raw_620, GmcApiHeader, GspStaticConfigInfo,
    GspSystemInfo, RmAllocHeader, RmControlHeader, RpcHeader,
};
use nv_win_core::gpu::gsp_sequencer::Command;
use nv_win_core::gpu::pre_gsp::vbios_devinit::parse_vbios_rom;
use nv_win_core::mmu::{decode_pte, Architecture};
use nv_win_core::rmapi::{dispatch_escape, RmServer};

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
    fn u32v(&mut self) -> u32 {
        self.next_u64() as u32
    }
}

#[test]
fn fuzz_gsp_rpc_header_decoders() {
    let mut rng = XorShift::new(0xC0_0001);
    for len in 0..=512usize {
        let buf = rng.buffer(len);
        let _ = RmControlHeader::decode(&buf);
        let _ = RmAllocHeader::decode(&buf);
        let _ = RpcHeader::decode(&buf);
        let _ = GmcApiHeader::decode(&buf);
        let _ = GspSystemInfo::decode(&buf);
        let _ = GspStaticConfigInfo::decode(&buf);
        let _ = GspStaticConfigInfo::decode_r620_gsp_init_tlv(&buf);
        let _ = unpack_raw_620(&buf, false);
        let _ = unpack_raw_620(&buf, true);
        let _ = unpack_message_620(&buf, false);
        let _ = unpack_message_620(&buf, true);
    }
}

#[test]
fn fuzz_gsp_rpc_valid_frame_corruptions() {
    let mut rng = XorShift::new(0xC0_0002);
    let payload: Vec<u8> = (0..64u32).map(|i| i as u8).collect();
    let rpc = RpcHeader::request(0x48, payload.len() as u32, 7, 0);
    let mut frame = vec![0u8; 512];
    let (total, _) =
        pack_message_620(&mut frame, 0x25, &rpc, &payload, false, None).expect("pack valid frame");
    let valid = &frame[..total];

    // Every truncation length and every single-bit flip: no panic.
    for len in 0..=total {
        let _ = unpack_raw_620(&valid[..len], false);
        let _ = unpack_message_620(&valid[..len], false);
        let _ = unpack_raw_620(&valid[..len], true);
        let _ = unpack_message_620(&valid[..len], true);
    }
    for byte_idx in 0..total {
        for bit in 0..8u32 {
            let mut corrupted = valid.to_vec();
            corrupted[byte_idx] ^= 1u8 << bit;
            let _ = unpack_raw_620(&corrupted, false);
            let _ = unpack_message_620(&corrupted, false);
        }
    }
    for _ in 0..256 {
        let mut corrupted = valid.to_vec();
        for _ in 0..1 + rng.below(8) {
            let idx = rng.below(total);
            corrupted[idx] = rng.byte();
        }
        let _ = unpack_raw_620(&corrupted, false);
        let _ = unpack_message_620(&corrupted, false);
    }
}

#[test]
fn fuzz_rmapi_dispatch_random_buffers() {
    let mut rng = XorShift::new(0xC0_0003);
    for len in 0..=512usize {
        let mut buf = rng.buffer(len);
        let mut server = RmServer::new();
        let _ = dispatch_escape(&mut server, None, &mut buf);
    }
    // Buffers carrying a valid NVL escape signature reach deeper
    // dispatch paths (header size / escape-id handling).
    for _ in 0..512 {
        let len = rng.below(513);
        let mut buf = rng.buffer(len);
        if len >= 4 {
            buf[0..4].copy_from_slice(&NVL_ESC_SIGNATURE.to_le_bytes());
        }
        if len >= 12 {
            let size = rng.u32v();
            buf[8..12].copy_from_slice(&size.to_le_bytes());
        }
        let mut server = RmServer::new();
        let _ = dispatch_escape(&mut server, None, &mut buf);
        let mut server = RmServer::new();
        let _ = server.dispatch_nvl_escape(None, &mut buf);
    }
}

/// Builds a minimal valid 128-byte EDID base block (header + checksum).
fn valid_edid_base() -> Vec<u8> {
    let mut block = vec![0xFFu8; 128];
    block[0..8].copy_from_slice(&[0x00, 0xFF, 0xFF, 0xFF, 0xFF, 0xFF, 0xFF, 0x00]);
    block[18] = 1; // EDID version (parse_base_block requires version == 1)
    block[19] = 4; // EDID revision
    block[127] = 0;
    let sum: u32 = block[..127].iter().map(|&b| u32::from(b)).sum();
    block[127] = ((256 - (sum % 256)) % 256) as u8;
    block
}

#[test]
fn fuzz_edid_parsers() {
    let mut rng = XorShift::new(0xC0_0004);
    for len in 0..=512usize {
        let buf = rng.buffer(len);
        let _ = parse_base_block(&buf);
        let _ = parse_cta_block(&buf);
        let _ = parse_extension(&buf, rng.below(4));
        let _ = parse_extension(&buf, usize::MAX);
    }

    // Corruptions of a valid base block (and a CTA-tagged copy).
    let valid = valid_edid_base();
    assert!(
        parse_base_block(&valid).is_ok(),
        "fixture base block must parse"
    );
    let mut cta = valid.clone();
    cta[0] = 0x02;
    cta[127] = 0;
    let sum: u32 = cta[..127].iter().map(|&b| u32::from(b)).sum();
    cta[127] = ((256 - (sum % 256)) % 256) as u8;
    for template in [&valid, &cta] {
        for byte_idx in 0..128 {
            for bit in [0u32, 3, 7] {
                let mut corrupted = template.clone();
                corrupted[byte_idx] ^= 1u8 << bit;
                let _ = parse_base_block(&corrupted);
                let _ = parse_cta_block(&corrupted);
                let _ = parse_extension(&corrupted, 1);
            }
        }
    }
}

#[test]
fn fuzz_mode_list_from_parsed_edid() {
    let mut rng = XorShift::new(0xC0_0005);
    let valid = valid_edid_base();
    let base = parse_base_block(&valid).expect("valid fixture base");
    let mut cta_block = valid.clone();
    cta_block[0] = 0x02;
    cta_block[127] = 0;
    let sum: u32 = cta_block[..127].iter().map(|&b| u32::from(b)).sum();
    cta_block[127] = ((256 - (sum % 256)) % 256) as u8;
    let cta = parse_cta_block(&cta_block).ok();

    let mut lists = vec![build_from_edid(&base, cta.as_ref())];
    // Random buffers that happen to parse also feed build_from_edid.
    for _ in 0..128 {
        let buf = rng.buffer(128);
        if let Ok(parsed) = parse_base_block(&buf) {
            lists.push(build_from_edid(&parsed, None));
        }
        if let Ok(parsed_cta) = parse_cta_block(&buf) {
            lists.push(build_from_edid(&base, Some(&parsed_cta)));
        }
    }

    for list in &lists {
        for _ in 0..8 {
            let _ = nearest_mode(list, rng.u32v(), rng.u32v(), rng.u32v());
        }
        for out_len in [0usize, 1, 16, 64, 256, 4096] {
            let mut out = vec![0u8; out_len];
            let written = to_klog(list, None, &mut out);
            assert!(written <= out_len, "to_klog wrote {written} > {out_len}");
            let name = [b'A'; 13];
            let written = to_klog(list, Some(name), &mut out);
            assert!(written <= out_len, "to_klog wrote {written} > {out_len}");
        }
    }
}

#[test]
fn fuzz_head_readback_decoders() {
    let mut rng = XorShift::new(0xC0_0006);
    for len in 0..=512usize {
        let buf = rng.buffer(len);
        let _ = decode_system_get_active_reply(&buf);
        let _ = decode_connector_data_reply(&buf);
        let _ = decode_dp_link_config_reply(&buf);
        let _ = decode_or_get_info_reply(&buf);
        let _ = decode_dfp_get_info_reply(&buf);
        let _ = decode_scanline_reply(&buf);
        let _ = decode_vblank_reply(&buf);
        let _ = decode_pixel_clock_reply(&buf);
        let _ = decode_edid_buffer_size(&buf);
    }
}

#[test]
fn fuzz_dp_link_model_decoders() {
    let mut rng = XorShift::new(0xC0_0007);
    for len in 0..=512usize {
        let buf = rng.buffer(len);
        let _ = parse_receiver_caps(&buf);
        for lanes in [0u8, 1, 2, 3, 4, 5, 255] {
            let _ = parse_lane_status(&buf, lanes);
        }
        for lane in [0u8, 1, 2, 3, 4, 255] {
            let _ = parse_adjust(&buf, lane);
        }
    }
}

#[test]
fn fuzz_evo_notifier_and_ring() {
    let mut rng = XorShift::new(0xC0_0008);
    let classes = [
        NotifierClass::C67dCore,
        NotifierClass::C67eWindow,
        NotifierClass::Ca7dCore,
        NotifierClass::Ca7eWindow,
    ];
    for _ in 0..512 {
        let len = rng.below(9);
        let words: Vec<u32> = (0..len).map(|_| rng.u32v()).collect();
        for class in classes {
            let _ = decode_notifier(class, &words);
        }
        let mut words_mut = words.clone();
        let _ = arm_notifier(&mut words_mut);
    }

    // PushRing state machine over random sizes/requests/GET samples.
    let sizes = [0u32, 1, 4, 52, 4096, 8192, 0xFFFF_FFF0, u32::MAX];
    for size in sizes {
        let mut ring = match PushRing::new(size) {
            Ok(ring) => ring,
            Err(_) => continue,
        };
        for _ in 0..256 {
            match rng.below(3) {
                0 => {
                    let dwords = rng.u32v();
                    if let Ok(reservation) = ring.reserve(dwords) {
                        let _ = ring.publish(reservation);
                    }
                }
                1 => {
                    let _ = ring.observe_get(rng.u32v());
                }
                _ => {
                    let _ = ring.reserve(rng.below(64) as u32);
                    let _ = ring.is_idle();
                    let _ = ring.put_byte_offset();
                    let _ = ring.get_byte_offset();
                }
            }
        }
    }
}

#[test]
fn fuzz_vbios_and_firmware_parsers() {
    let mut rng = XorShift::new(0xC0_0009);
    for len in 0..=512usize {
        let buf = rng.buffer(len);
        let _ = parse_vbios_rom(&buf);
        let _ = find_vbios_bit_offset(&buf);
        let _ = parse_riscv_bootloader(&buf);
        let _ = parse_msg_element(&buf);
        let _ = parse_fmc(&buf);
        let _ = ga10x_booter::parse(&buf);
        let _ = ga10x_bootloader::parse(&buf);
        for arch in [
            ArchFamily::Volta,
            ArchFamily::Ampere,
            ArchFamily::Blackwell2,
            ArchFamily::Rubin,
        ] {
            let _ = GspElfImage::parse(&buf, arch, false);
            let _ = GspElfImage::parse(&buf, arch, true);
        }
    }
    // Offset-bearing parsers with bounded offsets first.
    for _ in 0..256 {
        let buf = rng.buffer(256);
        let rom_off = rng.below(4096);
        let bit_addr = rng.below(4096);
        let _ = parse_fwsec(&buf, rom_off, bit_addr, false);
        let _ = parse_fwsec(&buf, rom_off, bit_addr, true);
        let mut out = [DcbOutputEntry::empty(); MAX_DCB_OUTPUTS];
        let _ = parse_dcb4x(&buf, rng.below(4096), &mut out);
    }
}

#[test]
fn fuzz_sequencer_command_and_mmu_pte() {
    let mut rng = XorShift::new(0xC0_0010);
    for len in 0..=512usize {
        let buf = rng.buffer(len);
        let _ = Command::decode(&buf);
    }
    // Valid-opcode prefixes exercise every payload arm.
    for opcode in [
        0x0000_0000u32,
        0x0000_0001,
        0x0000_0002,
        0x0000_0003,
        0x0000_0004,
        0x0000_0005,
        0x0000_0006,
        0x0000_0007,
        0x0000_0008,
        0xFFFF_FFFF,
    ] {
        for len in 0..=32usize {
            let mut buf = rng.buffer(len);
            if len >= 4 {
                buf[0..4].copy_from_slice(&opcode.to_le_bytes());
            }
            let _ = Command::decode(&buf);
        }
    }
    for arch in [
        Architecture::Maxwell,
        Architecture::Pascal,
        Architecture::Volta,
        Architecture::VoltaIntegrated,
        Architecture::Turing,
        Architecture::Ampere,
        Architecture::Hopper,
        Architecture::Blackwell,
    ] {
        for _ in 0..256 {
            let bits = rng.next_u64();
            let page = rng.next_u64();
            let _ = decode_pte(arch, bits, page);
        }
    }
}

/// Known panic (P-Muse-5, reported to the orchestrator for routing to
/// the dcb owner): `parse_dcb4x` computes `dcb_offset + 23` without a
/// checked add, so a near-`usize::MAX` offset overflows (panic with
/// overflow checks on) instead of returning `Err(INVALID_DATA)`.
/// Minimal repro: 64-byte zero buffer, offset = `usize::MAX`.
#[test]
fn dcb4x_huge_offset_returns_err() {
    let vbios = vec![0u8; 64];
    let mut out = [DcbOutputEntry::empty(); MAX_DCB_OUTPUTS];
    let _ = parse_dcb4x(&vbios, usize::MAX, &mut out);
}

/// Known panic (P-Muse-5, reported to the orchestrator for routing to
/// the ga10x_fwsec owner): `parse_fwsec` computes `bit_addr + 8` etc.
/// without a checked add, so `bit_addr = usize::MAX` overflows
/// (panic with overflow checks on) instead of returning an error.
/// Minimal repro: 64-byte zero buffer, rom offset 0, bit_addr MAX.
#[test]
fn fwsec_huge_bit_addr_returns_err() {
    let vbios = vec![0u8; 64];
    let _ = parse_fwsec(&vbios, 0, usize::MAX, false);
}

#[test]
fn libos_id8_and_default_edid_boundaries() {
    use nv_win_core::gpu::display::dcb::build_default_4k_edid;
    use nv_win_core::gpu::display::edid::parse_base_block;
    use nv_win_core::gpu::gsp_boot::encode_libos_id8;

    // encode_libos_id8: big-endian packing, zero-terminated, 8-byte cap.
    assert_eq!(encode_libos_id8(b""), 0);
    assert_eq!(encode_libos_id8(b"\x00"), 0);
    assert_eq!(encode_libos_id8(b"A"), 0x41);
    assert_eq!(encode_libos_id8(b"AB"), 0x4142);
    assert_eq!(encode_libos_id8(b"AB\x00CD"), 0x4142);
    assert_eq!(encode_libos_id8(b"ABCDEFGH"), 0x4142_4344_4546_4748);
    assert_eq!(encode_libos_id8(b"ABCDEFGHIJ"), 0x4142_4344_4546_4748);

    // build_default_4k_edid produces a block the EDID parser accepts
    // (checksum + magic paths exercised by the zip-copy conversion).
    let mut block = [0u8; 128];
    build_default_4k_edid(&mut block);
    assert_eq!(&block[0..8], b"\x00\xFF\xFF\xFF\xFF\xFF\xFF\x00");
    assert!(parse_base_block(&block).is_ok());
    assert_eq!(block.iter().fold(0u8, |acc, &b| acc.wrapping_add(b)), 0);
}

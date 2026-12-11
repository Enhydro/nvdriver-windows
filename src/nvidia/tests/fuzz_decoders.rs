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

// ---------------------------------------------------------------------------
// P-Muse-17 gap closing: vbios_rom + dp_aux (previously no fuzz presence).
// Sparse fake-MMIO driven, public APIs only, seeded/bounded.
// ---------------------------------------------------------------------------

#[test]
fn fuzz_vbios_rom_fake_mmio() {
    use nv_win_core::gpu::vbios_rom::{
        finish, max_len, open, read_dword, Prom, RomError, CFG_ROM_SHADOW, IFR_SIGNATURE,
        PROM_BASE, PROM_WINDOW, ROM_DIRECTORY_ID,
    };
    use nv_win_core::gpu::MmioAccess;
    use std::collections::BTreeMap;

    #[derive(Default)]
    struct FakeMmio {
        regs: BTreeMap<u32, u32>,
        writes: Vec<(u32, u32)>,
        default: u32,
    }
    impl FakeMmio {
        fn new(default: u32) -> Self {
            Self {
                regs: BTreeMap::new(),
                writes: Vec::new(),
                default,
            }
        }
        fn set(&mut self, off: u32, val: u32) {
            self.regs.insert(off, val);
        }
    }
    impl MmioAccess for FakeMmio {
        fn read32(&self, offset: u32) -> u32 {
            self.regs.get(&offset).copied().unwrap_or(self.default)
        }
        fn write32(&mut self, offset: u32, value: u32) {
            self.writes.push((offset, value));
            self.regs.insert(offset, value);
        }
    }

    fn oracle_read_dword(prom: &Prom, offset: u32) -> Result<u32, RomError> {
        // Restates read_dword's window arithmetic (value checked via fake).
        let abs = prom
            .pci_rom_offset
            .checked_add(offset)
            .ok_or(RomError::OutOfWindow)?;
        if abs & 3 != 0 || abs.checked_add(4).ok_or(RomError::OutOfWindow)? > PROM_WINDOW {
            return Err(RomError::OutOfWindow);
        }
        Ok(abs)
    }

    let mut rng = XorShift::new(0xD0_0017);

    // read_dword/max_len/finish oracle over hostile Prom values.
    for _ in 0..256 {
        let prom = Prom {
            pci_rom_offset: match rng.below(5) {
                0 => 0,
                1 => rng.u32v(),
                2 => PROM_WINDOW - rng.below(8) as u32,
                3 => u32::MAX - rng.below(8) as u32,
                _ => rng.u32v() & !(PROM_WINDOW - 1),
            },
            restore: if rng.next_u64() & 1 == 1 {
                Some(rng.u32v())
            } else {
                None
            },
        };
        let mut fake = FakeMmio::new(0x5A5A_5A5A);
        for off in [0u32, 1, 2, 3, 4, 0x100, u32::MAX, 0x8000_0000] {
            let got = read_dword(&fake, &prom, off);
            match (got, oracle_read_dword(&prom, off)) {
                (Ok(v), Ok(abs)) => {
                    assert_eq!(
                        v,
                        fake.read32(PROM_BASE + abs),
                        "off={off:#x} prom={prom:?}"
                    );
                }
                (Err(g), Err(w)) => assert_eq!(g, w, "off={off:#x} prom={prom:?}"),
                (g, w) => panic!("read_dword mismatch off={off:#x} prom={prom:?}: {g:?} vs {w:?}"),
            }
        }
        assert_eq!(
            max_len(&prom),
            PROM_WINDOW.saturating_sub(prom.pci_rom_offset)
        );
        finish(&mut fake, &prom);
        match prom.restore {
            Some(cfg) => assert_eq!(fake.writes, vec![(CFG_ROM_SHADOW, cfg)]),
            None => assert!(fake.writes.is_empty()),
        }
    }

    // open() scripted scenarios.
    // (a) Visible ROM directly at PROM_BASE.
    {
        let mut fake = FakeMmio::new(0);
        fake.set(PROM_BASE, 0x1234_AA55);
        let prom = open(&mut fake).expect("visible rom");
        assert_eq!(prom.pci_rom_offset, 0);
        assert_eq!(prom.restore, None);
    }
    // (b) Shadowed ROM: garbage until shadow bit cleared, then 0xAA55.
    {
        let mut fake = FakeMmio::new(0xFFFF_FFFF);
        fake.set(CFG_ROM_SHADOW, 0xDEAD_BEEF);
        // All-ones window never looks like a ROM; assert NoRom plus the
        // shadow-bit clear + restore write-back sequence.
        let err = open(&mut fake).expect_err("all-ones window is no-rom");
        assert_eq!(err, RomError::NoRom);
        assert_eq!(
            fake.writes.first(),
            Some(&(CFG_ROM_SHADOW, 0xDEAD_BEEF & !1)),
            "open must clear the shadow bit"
        );
        assert_eq!(
            fake.writes.last(),
            Some(&(CFG_ROM_SHADOW, 0xDEAD_BEEF)),
            "open must restore the shadow bit on failure"
        );
    }
    // (c) IFR v1: signature, version byte 1, data_size -> offset dword.
    {
        let mut fake = FakeMmio::new(0);
        let data_size = 0x40u32;
        let rom_off = 0x80u32;
        fake.set(PROM_BASE, IFR_SIGNATURE);
        fake.set(PROM_BASE + 4, (1u32 << 8) | (data_size << 16));
        fake.set(PROM_BASE + data_size + 4, rom_off);
        fake.set(PROM_BASE + rom_off, 0x1234_AA55);
        let prom = open(&mut fake).expect("ifr v1");
        assert_eq!(prom.pci_rom_offset, rom_off);
    }
    // (d) IFR v3: directory at data_size + 4096 with RFRD id.
    {
        let mut fake = FakeMmio::new(0);
        let data_size = 0x100u32;
        // v3: dword at PROM_BASE+data_size holds a base that +4096 maps
        // to the directory; store 0 so the directory sits at +4096.
        let dir = 4096u32;
        let rom_off = 0x2000u32;
        fake.set(PROM_BASE, IFR_SIGNATURE);
        fake.set(PROM_BASE + 4, 3u32 << 8);
        fake.set(PROM_BASE + 8, data_size & 0x000F_FFFF);
        fake.set(PROM_BASE + data_size, 0);
        fake.set(PROM_BASE + dir, ROM_DIRECTORY_ID);
        fake.set(PROM_BASE + dir + 8, rom_off);
        fake.set(PROM_BASE + rom_off, 0xAA55);
        let prom = open(&mut fake).expect("ifr v3");
        assert_eq!(prom.pci_rom_offset, rom_off);
    }
    // (e) Unsupported IFR version / bad directory / bad offset.
    {
        let mut fake = FakeMmio::new(0);
        fake.set(PROM_BASE, IFR_SIGNATURE);
        fake.set(PROM_BASE + 4, 9u32 << 8);
        assert_eq!(open(&mut fake), Err(RomError::UnsupportedIfr(9)));
    }
    {
        let mut fake = FakeMmio::new(0);
        fake.set(PROM_BASE, IFR_SIGNATURE);
        fake.set(PROM_BASE + 4, 3u32 << 8);
        fake.set(PROM_BASE + 8, 0x100);
        fake.set(PROM_BASE + 0x100 + 4096, 0xDEAD_BEEF);
        assert_eq!(open(&mut fake), Err(RomError::BadRomDirectory));
    }
    {
        let mut fake = FakeMmio::new(0);
        let data_size = 0x40u32;
        fake.set(PROM_BASE, IFR_SIGNATURE);
        fake.set(PROM_BASE + 4, (2u32 << 8) | (data_size << 16));
        fake.set(PROM_BASE + data_size + 4, 0x3000);
        fake.set(PROM_BASE + 0x3000, 0x1234_5678);
        assert_eq!(open(&mut fake), Err(RomError::BadOffset(0x3000)));
    }

    // Random sparse windows: open never panics; Ok offsets are inside
    // the window and point at a 0xAA55 low halfword in the fake.
    for _ in 0..256 {
        let mut fake = FakeMmio::new(rng.u32v());
        for _ in 0..8 {
            fake.set(PROM_BASE + (rng.below(64) as u32) * 4, rng.u32v());
        }
        fake.set(CFG_ROM_SHADOW, rng.u32v());
        if let Ok(prom) = open(&mut fake) {
            assert!(prom.pci_rom_offset < PROM_WINDOW);
            assert_eq!(
                fake.read32(PROM_BASE + prom.pci_rom_offset) & 0xffff,
                0xAA55,
                "ok offset must point at a PCI ROM signature"
            );
        }
    }
}

#[test]
fn fuzz_dp_aux_fake_mmio() {
    use nv_win_core::gpu::display::dp_aux::{
        dp_aux_read, dp_aux_write, is_link_trained, DpcdCaps, DP_AUX_ADDR, DP_AUX_CTRL,
        DP_AUX_CTRL_CMD_AUXRD, DP_AUX_CTRL_CMD_AUXWR, DP_AUX_CTRL_TRANSACTREQ, DP_AUX_DATA_OUT_0,
        NV_PMGR_DP_AUX_BASE, NV_PMGR_DP_AUX_STRIDE,
    };

    // DpcdCaps::parse oracle over random raw quads.
    let mut rng = XorShift::new(0xD0_0018);
    for _ in 0..256 {
        let raw = [rng.byte(), rng.byte(), rng.byte(), rng.byte()];
        let caps = DpcdCaps::parse(&raw);
        assert_eq!(caps.dpcd_rev, raw[0]);
        assert_eq!(caps.max_link_rate_270mhz, raw[1]);
        assert_eq!(caps.max_lane_count, raw[2] & 0x1f);
        assert_eq!(caps.enhanced_framing, raw[2] & 0x80 != 0);
    }

    // is_link_trained oracle (independent restatement of the rules).
    fn oracle_trained(lane_count: u8, lane0_1: u8, lane2_3: u8, align: u8) -> bool {
        if align & 0x01 == 0 {
            return false;
        }
        let m = 0x07u8;
        match lane_count {
            1 => lane0_1 & m == m,
            2 => lane0_1 & m == m && (lane0_1 >> 4) & m == m,
            4 => {
                lane0_1 & m == m
                    && (lane0_1 >> 4) & m == m
                    && lane2_3 & m == m
                    && (lane2_3 >> 4) & m == m
            }
            _ => false,
        }
    }
    for lane_count in [0u8, 1, 2, 3, 4, 5, 8, 255] {
        for l01 in [0u8, 0x07, 0x70, 0x77, 0xFF, 0xF8, 0x08] {
            for l23 in [0u8, 0x07, 0x77, 0xFF] {
                for align in [0u8, 1, 2, 0xFF] {
                    assert_eq!(
                        is_link_trained(lane_count, l01, l23, align),
                        oracle_trained(lane_count, l01, l23, align),
                        "lanes={lane_count} {l01:#x} {l23:#x} align={align:#x}"
                    );
                }
            }
        }
    }
    for _ in 0..256 {
        let (a, b, c, d) = (rng.byte(), rng.byte(), rng.byte(), rng.byte());
        assert_eq!(is_link_trained(a, b, c, d), oracle_trained(a, b, c, d));
    }

    // Validation oracle: bad port/len/addr fail closed before any MMIO.
    let mut io = RecordingMmio::default();
    for port in [4u8, 5, u8::MAX] {
        let mut out = [0u8; 4];
        assert!(dp_aux_read(&mut io, port, 0, &mut out).is_err());
        assert!(dp_aux_write(&mut io, port, 0, &[1, 2]).is_err());
    }
    for (addr, len) in [
        (1u32 << 20, 1usize),
        (u32::MAX, 1),
        (0, 0),
        (0, 17),
        (0xFFFFF, 17),
    ] {
        let mut out = vec![0u8; len];
        assert!(
            dp_aux_read(&mut io, 0, addr, &mut out).is_err(),
            "addr={addr:#x} len={len}"
        );
        assert!(
            dp_aux_write(&mut io, 0, addr, &out).is_err(),
            "addr={addr:#x} len={len}"
        );
    }
    assert!(
        io.writes.is_empty(),
        "validation failures must not touch MMIO"
    );

    // Happy-path read (port 2): CTRL-complete + ACK stat; DATA_IN
    // words land little-endian into the output buffer.
    {
        let mut io = RecordingMmio {
            data_in: vec![0x4433_2211, 0x8877_6655, 0xCCBB_AA99, 0xF0E1_D2C3],
            ..Default::default()
        };
        let mut out = [0u8; 13];
        let n = dp_aux_read(&mut io, 2, 0x1234, &mut out).expect("aux read");
        assert_eq!(n, 13);
        let expect: Vec<u8> = io.data_in.iter().flat_map(|w| w.to_le_bytes()).collect();
        assert_eq!(&out[..], &expect[..13]);
        let base = NV_PMGR_DP_AUX_BASE + 2 * NV_PMGR_DP_AUX_STRIDE;
        assert_eq!(
            io.writes,
            vec![
                (base + DP_AUX_ADDR, 0x1234),
                (
                    base + DP_AUX_CTRL,
                    DP_AUX_CTRL_TRANSACTREQ | DP_AUX_CTRL_CMD_AUXRD | (12 << 16)
                ),
            ]
        );
    }
    // Happy-path write (port 1): DATA_OUT words precede ADDR/CTRL.
    {
        let mut io = RecordingMmio::default();
        let data = [0xABu8, 0xCD, 0xEF, 0x12, 0x34, 0x56];
        let n = dp_aux_write(&mut io, 1, 0xBAD, &data).expect("aux write");
        assert_eq!(n, data.len());
        let base = NV_PMGR_DP_AUX_BASE + NV_PMGR_DP_AUX_STRIDE;
        assert_eq!(
            io.writes,
            vec![
                (base + DP_AUX_DATA_OUT_0, 0x12EF_CDAB),
                (base + DP_AUX_DATA_OUT_0 + 4, 0x0000_5634),
                (base + DP_AUX_ADDR, 0xBAD),
                (
                    base + DP_AUX_CTRL,
                    DP_AUX_CTRL_TRANSACTREQ | DP_AUX_CTRL_CMD_AUXWR | (5 << 16)
                ),
            ]
        );
    }
    // Non-ACK reply surfaces as Err (stat reply code 1 = NACK-ish).
    {
        let mut io = RecordingMmio {
            stat_reply: 1,
            ..Default::default()
        };
        let mut out = [0u8; 4];
        assert!(dp_aux_read(&mut io, 0, 0, &mut out).is_err());
    }
    // Timeout stat surfaces as Err.
    {
        let mut io = RecordingMmio {
            stat_reply: 1 << 24,
            ..Default::default()
        };
        let mut out = [0u8; 4];
        assert!(dp_aux_read(&mut io, 0, 0, &mut out).is_err());
    }
}

/// Recording fake MMIO for AUX ports: CTRL reads 0 (transaction
/// complete), STAT reads `stat_reply`, DATA_IN reads queued words.
/// Register offsets are the absolute port-window addresses.
#[derive(Default)]
struct RecordingMmio {
    writes: Vec<(u32, u32)>,
    stat_reply: u32,
    data_in: Vec<u32>,
}

impl nv_win_core::gpu::MmioAccess for RecordingMmio {
    fn read32(&self, offset: u32) -> u32 {
        use nv_win_core::gpu::display::dp_aux::{
            DP_AUX_CTRL, DP_AUX_DATA_IN_0, DP_AUX_STAT, NV_PMGR_DP_AUX_BASE, NV_PMGR_DP_AUX_STRIDE,
        };
        for port in 0..4u32 {
            let base = NV_PMGR_DP_AUX_BASE + port * NV_PMGR_DP_AUX_STRIDE;
            if offset == base + DP_AUX_CTRL {
                return 0; // TRANSACTREQ clear -> complete immediately
            }
            if offset == base + DP_AUX_STAT {
                return self.stat_reply;
            }
            if offset >= base + DP_AUX_DATA_IN_0 && offset < base + DP_AUX_DATA_IN_0 + 16 {
                let idx = ((offset - base - DP_AUX_DATA_IN_0) / 4) as usize;
                return self.data_in.get(idx).copied().unwrap_or(0);
            }
        }
        0
    }
    fn write32(&mut self, offset: u32, value: u32) {
        self.writes.push((offset, value));
    }
}

#[test]
fn fuzz_gsp_transport_ring_pages_and_controls_fill() {
    use nv_win_core::gpu::chip_arch::{ArchFamily, BootId};
    use nv_win_core::gpu::gsp_rpc::{Error, GspAbiVersion, MSG_PAGE_BYTES};
    use nv_win_core::gpu::gsp_transport::{read_ring_pages, write_ring_pages};
    use nv_win_core::gpu::ProbedIdentity;
    use nv_win_core::rmapi::controls::fill_gr_info_entries;

    // Oracle transcriptions of the ring page copy loops.
    fn oracle_write(
        ring: &mut [u8],
        ring_pages: u32,
        start_page: u32,
        bytes: &[u8],
    ) -> Result<u32, Error> {
        let total = (ring_pages as usize)
            .checked_mul(MSG_PAGE_BYTES)
            .ok_or(Error::BadLength)?;
        if ring.len() < total || ring_pages == 0 {
            return Err(Error::BufferTooSmall);
        }
        let pages = bytes.len().div_ceil(MSG_PAGE_BYTES) as u32;
        if pages == 0 || pages >= ring_pages {
            return Err(Error::QueueFull);
        }
        let mut rem = bytes;
        let mut page = start_page % ring_pages;
        while !rem.is_empty() {
            let base = (page as usize) * MSG_PAGE_BYTES;
            let chunk = rem.len().min(MSG_PAGE_BYTES);
            ring[base..base + chunk].copy_from_slice(&rem[..chunk]);
            for b in &mut ring[base + chunk..base + MSG_PAGE_BYTES] {
                *b = 0;
            }
            rem = &rem[chunk..];
            page = (page + 1) % ring_pages;
        }
        Ok((start_page + pages) % ring_pages)
    }
    fn oracle_read(
        ring: &[u8],
        ring_pages: u32,
        start_page: u32,
        pages: u32,
        out: &mut [u8],
    ) -> Result<usize, Error> {
        let total = (pages as usize)
            .checked_mul(MSG_PAGE_BYTES)
            .ok_or(Error::BadLength)?;
        if ring_pages == 0 || pages > ring_pages || out.len() < total {
            return Err(Error::BufferTooSmall);
        }
        let mut page = start_page % ring_pages;
        for i in 0..pages as usize {
            let src = page as usize * MSG_PAGE_BYTES;
            let dst = i * MSG_PAGE_BYTES;
            let src_page = ring
                .get(src..src + MSG_PAGE_BYTES)
                .ok_or(Error::BufferTooSmall)?;
            let dst_page = out
                .get_mut(dst..dst + MSG_PAGE_BYTES)
                .ok_or(Error::BufferTooSmall)?;
            dst_page.copy_from_slice(src_page);
            page = (page + 1) % ring_pages;
        }
        Ok(total)
    }

    let mut rng = XorShift::new(0xD0_001D);
    for _ in 0..512 {
        let ring_pages = [0u32, 1, 2, 3, 8, 64][rng.below(6)];
        let ring_len = match rng.below(3) {
            0 => ring_pages as usize * MSG_PAGE_BYTES,
            1 => ring_pages as usize * MSG_PAGE_BYTES + rng.below(MSG_PAGE_BYTES),
            _ => rng.below(2 * MSG_PAGE_BYTES),
        };
        let start_page = if ring_pages == 0 {
            rng.u32v()
        } else {
            rng.below(2 * ring_pages as usize) as u32
        };
        let data_len = rng.below(3 * MSG_PAGE_BYTES + 1);
        let data = rng.buffer(data_len);
        let base_ring = rng.buffer(ring_len);
        let mut a = base_ring.clone();
        let mut b = base_ring.clone();
        let got = write_ring_pages(&mut a, ring_pages, start_page, &data);
        let want = oracle_write(&mut b, ring_pages, start_page, &data);
        assert_eq!(
            got, want,
            "write rp={ring_pages} start={start_page} len={data_len} ring={ring_len}"
        );
        assert_eq!(a, b, "write contents rp={ring_pages} start={start_page}");

        // Read back from the written ring (oracle vs impl).
        let pages = [0u32, 1, 2, 3, 8, 65][rng.below(6)];
        let mut out_a = vec![0xEEu8; pages as usize * MSG_PAGE_BYTES + rng.below(3)];
        let mut out_b = out_a.clone();
        let got_r = read_ring_pages(&a, ring_pages, start_page, pages, &mut out_a);
        let want_r = oracle_read(&a, ring_pages, start_page, pages, &mut out_b);
        assert_eq!(got_r, want_r, "read rp={ring_pages} pages={pages}");
        assert_eq!(out_a, out_b);

        // Round-trip: write then read the same pages back.
        if got.is_ok() {
            let pages_written = data_len.div_ceil(MSG_PAGE_BYTES) as u32;
            let mut back = vec![0u8; pages_written as usize * MSG_PAGE_BYTES];
            let n = read_ring_pages(&a, ring_pages, start_page, pages_written, &mut back)
                .expect("round-trip read");
            assert_eq!(n, back.len());
            assert_eq!(&back[..data_len], &data[..]);
        }
    }

    // controls::fill_gr_info_entries contract: index words preserved,
    // value words filled per the spec table (specs-independent arms
    // asserted exactly; identity-dependent arms checked for
    // determinism), never panics on any length.
    let identities = [
        None,
        Some(ProbedIdentity {
            boot0: 0,
            boot42: 0,
            boot_id: BootId::decode(0, 0),
            arch_family: ArchFamily::Blackwell1,
            gsp_abi: GspAbiVersion::R620,
            gsp_firmware: None,
        }),
        Some(ProbedIdentity {
            boot0: 0x1234_5678,
            boot42: 0xABCD_EF01,
            boot_id: BootId::decode(0x1234_5678, 0xABCD_EF01),
            arch_family: ArchFamily::Ampere,
            gsp_abi: GspAbiVersion::R580,
            gsp_firmware: None,
        }),
    ];
    for _ in 0..256 {
        let identity = identities[rng.below(identities.len())];
        let len = rng.below(520);
        let mut a = rng.buffer(len);
        let idx_words: Vec<u32> = (0..len / 8)
            .map(|i| u32::from_le_bytes([a[i * 8], a[i * 8 + 1], a[i * 8 + 2], a[i * 8 + 3]]))
            .collect();
        let mut b = a.clone();
        fill_gr_info_entries(identity, &mut a);
        fill_gr_info_entries(identity, &mut b);
        assert_eq!(a, b, "fill must be deterministic");
        for (i, &idx) in idx_words.iter().enumerate() {
            let base = i * 8;
            let idx_after = u32::from_le_bytes([a[base], a[base + 1], a[base + 2], a[base + 3]]);
            assert_eq!(idx_after, idx, "index word {i} must be preserved");
            let val = u32::from_le_bytes([a[base + 4], a[base + 5], a[base + 6], a[base + 7]]);
            match idx {
                0x01 => assert_eq!(val, 32, "warp size is specs-independent"),
                0x0c | 0x10 => assert_eq!(val, 12),
                0x0d => assert_eq!(val, 8),
                0x17 | 0x1a => assert_eq!(val, 1),
                0xFF_FFFF => {}
                _ => {}
            }
        }
        // Unknown indices fill 0.
        let mut buf = vec![0u8; 16];
        buf[0..4].copy_from_slice(&0xDEAD_BEEFu32.to_le_bytes());
        fill_gr_info_entries(identity, &mut buf);
        assert_eq!(&buf[4..8], &0u32.to_le_bytes());
    }
}

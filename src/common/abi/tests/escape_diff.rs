//! Differential + fuzz tests for the pure decoders extracted from the
//! kernel admin/hw_exec paths into `nv_win_abi::{escape_params,
//! rpc_reply, user_range}` (P-Muse-16).
//!
//! Each `oracle_*` function is a faithful transcription of the former
//! inline kernel implementation (pre-extraction `admin.rs` /
//! `hw_exec.rs` / `nt.rs`). Extracted functions must agree with their
//! oracle on every input where the kernel code was defined (success
//! bytes identical), and must fail closed without panicking on
//! truncated/hostile inputs. One documented hardening: inputs where
//! the old kernel slicing would have panicked (escape buffers
//! shorter than the 12-byte ioctl header) now return `Err`.
//!
//! Evidence `[V]` offline only: fixed xorshift seeds, no external
//! crates, bounded work per case.

use nv_win_abi::escape_params::{
    build_bus_get_info_v2, classify_admin_ioctl, clk_freq_khz_for_domain, cmd_family_gsp_eligible,
    is_clk_get_info_escape, is_local_first_cmd, parse_admin_escape_id_sub,
    parse_alloc_reply_targets, parse_bus_get_info_params, parse_clk_get_info_params,
    parse_gr_get_info_params, parse_nv0000_name_ptr, parse_nv0000_string_ptrs,
    parse_nvos54_request, patch_bus_get_info_v2, write_clk_entry_freqs, AdminIoctlKind,
    AllocReplyTargets, Nv0000StringPtrs, PointerListParams, BUS_GET_INFO_V2_SIZE,
};
use nv_win_abi::le::{u32_at, u64_at};
use nv_win_abi::rpc_reply::{
    parse_channel_create_id, parse_gr_global_ctx_sizes, parse_work_submit_token, work_submit_ready,
    GrGlobalCtxSizes, GB202_SUBCTX_HEADER_BYTES, GR_GLOBAL_COUNT,
};
use nv_win_abi::user_range::{is_valid_user_range, USER_VA_MAX, USER_VA_MIN};
use nv_win_abi::wddm::{NvAdminIoctlHeader, NvlEscapeHeader, NVL_ESC_HEADER_BYTES};
use nv_win_abi::{NvStatus, RmControl, Wire};

/// Tiny deterministic xorshift64 PRNG (fixed seeds; mirrors fuzz_wire).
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

// ---------------------------------------------------------------------------
// Oracles: transcriptions of the former inline kernel implementations.
// ---------------------------------------------------------------------------

/// Kernel dispatch predicate: reject iff `(ioctl & 3) != 0` or the
/// code is outside the supported set. Returns true when accepted.
fn oracle_ioctl_supported(ioctl: u32) -> bool {
    let supported = ioctl == 0x08DE_0008
        || ioctl == 0x08DE_0004
        || ioctl == 0x08DE_00F0
        || ioctl == 0x08DE_00F4;
    (ioctl & 0x3) == 0 && supported
}

/// Kernel escape id/sub extraction (caller had already gated
/// `buf.len() >= 0x3c`; inside, length gates guard the sub reads).
fn oracle_escape_id_sub(buf: &[u8]) -> (u32, u32) {
    let eid = u32_at(buf, 0x1c).unwrap_or(0);
    let sub = match eid {
        0x0500_002b | 0x0500_0024 if buf.len() >= 0x48 => u32_at(buf, 0x44).unwrap_or(0),
        0x0500_0003 | 0x0500_0021 | 0x0500_002a if buf.len() >= 0x4c => {
            u32_at(buf, 0x48).unwrap_or(0)
        }
        _ => u32_at(buf, 0x0c).unwrap_or(0),
    };
    (eid, sub)
}

/// Kernel NVOS54 validation steps, in original order. Defined for
/// `buf.len() >= 12` (the first kernel slice); shorter inputs are the
/// documented hardening divergence (extracted returns `Err`).
fn oracle_nvos54(buf: &[u8]) -> Result<(usize, NvlEscapeHeader, RmControl), NvStatus> {
    let prefix = NvAdminIoctlHeader::decode(&buf[..NvAdminIoctlHeader::SIZE])
        .map_err(|_| NvStatus::INVALID_ARGUMENT)?;
    let esc_len = prefix.escape_size as usize;
    let total = NvAdminIoctlHeader::SIZE
        .checked_add(esc_len)
        .ok_or(NvStatus::INVALID_ARGUMENT)?;
    if esc_len < NVL_ESC_HEADER_BYTES + RmControl::SIZE || total > buf.len() {
        return Err(NvStatus::INVALID_ARGUMENT);
    }
    let hdr = NvlEscapeHeader::decode(
        &buf[NvAdminIoctlHeader::SIZE..NvAdminIoctlHeader::SIZE + NVL_ESC_HEADER_BYTES],
    )
    .map_err(|_| NvStatus::INVALID_ARGUMENT)?;
    if !hdr.is_valid_signature() {
        return Err(NvStatus::INVALID_ARGUMENT);
    }
    let payload_off = NvAdminIoctlHeader::SIZE + NVL_ESC_HEADER_BYTES;
    let req = RmControl::decode(&buf[payload_off..payload_off + RmControl::SIZE])
        .map_err(|_| NvStatus::INVALID_ARGUMENT)?;
    Ok((total, hdr, req))
}

fn oracle_pointer_list(
    params: &[u8],
    count_off: usize,
    max_count: usize,
) -> Option<PointerListParams> {
    let cnt = u32_at(params, count_off).unwrap_or(0) as usize;
    let ptr = u64_at(params, 0x08).unwrap_or(0);
    if cnt > 0 && cnt <= max_count && ptr != 0 {
        Some(PointerListParams { count: cnt, ptr })
    } else {
        None
    }
}

/// Kernel BUS V2 header build: zero the buffer, write count at +0.
fn oracle_build_bus(buf: &mut [u8], cnt: usize) {
    buf.fill(0);
    buf[0..4].copy_from_slice(&(cnt as u32).to_le_bytes());
}

/// Kernel bus-info patch loop (caller gated `len >= 12` and OK status).
fn oracle_patch_bus(buf: &mut [u8], pci_bus: u32) {
    let cnt = u32_at(buf, 0).unwrap_or(0) as usize;
    let max_items = (buf.len() - 4) / 8;
    for i in 0..cnt.min(max_items) {
        let base = 4 + i * 8;
        let (Some(idx), Some(val)) = (u32_at(buf, base), u32_at(buf, base + 4)) else {
            continue;
        };
        if idx == 0x0d && val == 0 {
            buf[base + 4..base + 8].copy_from_slice(&0x0001_0000u32.to_le_bytes());
        } else if idx == 0x0f && val == 0 {
            buf[base + 4..base + 8].copy_from_slice(&pci_bus.to_le_bytes());
        }
    }
}

fn oracle_clk_freq(dom: u32) -> u32 {
    match dom {
        0x0000_0020 | 0x0000_0040 => 14_000_000,
        0x0000_0001 | 0x0000_0080 | 0x0001_0000 => 2_407_000,
        _ => 1_500_000,
    }
}

/// Kernel GR global sizes block, verbatim (64-bit usize arithmetic;
/// inputs are u32-derived so `s + 0xfff` cannot overflow here).
fn oracle_gr_sizes(rpc_buf: &[u8]) -> GrGlobalCtxSizes {
    let rd_sz = |buf: &[u8], idx: usize| -> usize {
        let off = idx * 8;
        u32_at(buf, off).unwrap_or(0) as usize
    };
    let main_raw = rd_sz(rpc_buf, 0x00);
    let patch_raw = rd_sz(rpc_buf, 0x10);
    let global_indices: [usize; GR_GLOBAL_COUNT] = [0x11, 0x12, 0x13, 0x14, 0x15, 0x16, 0x18];
    let mut gsz = [0usize; GR_GLOBAL_COUNT];
    let mut i = 0usize;
    while i < GR_GLOBAL_COUNT {
        let s = rd_sz(rpc_buf, global_indices[i]);
        gsz[i] = if s > 0 { (s + 0xfff) & !0xfff } else { 0 };
        i += 1;
    }
    if gsz[4] == 0 {
        gsz[5] = 0;
    }
    GrGlobalCtxSizes {
        main_size: if main_raw > 0 {
            ((main_raw + 0xfff) & !0xfff) + GB202_SUBCTX_HEADER_BYTES
        } else {
            0
        },
        patch_size: if patch_raw > 0 {
            (patch_raw + 0xfff) & !0xfff
        } else {
            0
        },
        sizes: gsz,
    }
}

fn oracle_token_ready(tok: u32, r_tok: Result<NvStatus, NvStatus>) -> bool {
    tok != 0 && (matches!(r_tok, Ok(NvStatus::OK)) || matches!(r_tok, Ok(NvStatus(0x40))))
}

/// Former verbatim `nt.rs` user-range body.
fn oracle_user_range(user_va: u64, len: usize) -> bool {
    if len == 0 || user_va < USER_VA_MIN {
        return false;
    }
    match user_va.checked_add(len as u64) {
        Some(end) => end <= USER_VA_MAX,
        None => false,
    }
}

// ---------------------------------------------------------------------------
// Differential tests.
// ---------------------------------------------------------------------------

#[test]
fn diff_ioctl_classification() {
    let mut cases: Vec<u32> = vec![
        0x08DE_0008,
        0x08DE_0004,
        0x08DE_00F0,
        0x08DE_00F4,
        0x08DE_0009,
        0x08DE_000A,
        0x08DE_000B,
        0,
        1,
        2,
        3,
        u32::MAX,
        0x08DE_00F1,
        0x08DE_00F5,
    ];
    // Every low-bit variant of each supported code, plus neighbours.
    for base in [0x08DE_0008u32, 0x08DE_0004, 0x08DE_00F0, 0x08DE_00F4] {
        for d in 0..8u32 {
            cases.push(base + d);
            cases.push(base - d);
        }
    }
    let mut rng = XorShift::new(0xE5C1);
    for _ in 0..512 {
        cases.push(rng.u32v());
    }
    for ioctl in cases {
        assert_eq!(
            classify_admin_ioctl(ioctl).is_some(),
            oracle_ioctl_supported(ioctl),
            "ioctl={ioctl:#010x}"
        );
    }
    // Kind mapping is exact for the supported set.
    assert_eq!(
        classify_admin_ioctl(0x08DE_0008),
        Some(AdminIoctlKind::Escape)
    );
    assert_eq!(
        classify_admin_ioctl(0x08DE_0004),
        Some(AdminIoctlKind::EnumAdapters)
    );
    assert_eq!(
        classify_admin_ioctl(0x08DE_00F0),
        Some(AdminIoctlKind::ReadKlog)
    );
    assert_eq!(
        classify_admin_ioctl(0x08DE_00F4),
        Some(AdminIoctlKind::ClearKlog)
    );
}

#[test]
fn diff_escape_id_sub() {
    let mut rng = XorShift::new(0xE5C2);
    // Random buffers across the length gates.
    for _ in 0..512 {
        let len = rng.below(0x90);
        let buf = rng.buffer(len);
        if len >= 0x3c {
            assert_eq!(
                parse_admin_escape_id_sub(&buf),
                oracle_escape_id_sub(&buf),
                "len={len}"
            );
        } else {
            assert_eq!(parse_admin_escape_id_sub(&buf), (0, 0), "len={len}");
        }
    }
    // Structured: every dispatch id at +0x1c across gate lengths.
    for eid in [
        0x0500_0024u32,
        0x0500_002b,
        0x0500_0003,
        0x0500_0021,
        0x0500_002a,
        0x1234_5678,
        0,
    ] {
        for len in [0x3cu8, 0x47, 0x48, 0x4b, 0x4c, 0x80] {
            let mut buf = vec![0u8; len as usize];
            buf[0x1c..0x20].copy_from_slice(&eid.to_le_bytes());
            buf[0x0c..0x10].copy_from_slice(&0xAAAA_0001u32.to_le_bytes());
            if len as usize >= 0x48 {
                buf[0x44..0x48].copy_from_slice(&0xBBBB_0002u32.to_le_bytes());
            }
            if len as usize >= 0x4c {
                buf[0x48..0x4c].copy_from_slice(&0xCCCC_0003u32.to_le_bytes());
            }
            assert_eq!(
                parse_admin_escape_id_sub(&buf),
                oracle_escape_id_sub(&buf),
                "eid={eid:#x} len={len:#x}"
            );
        }
    }
}

fn valid_nvos54_buffer(escape_size: u32, sig_ok: bool) -> Vec<u8> {
    let mut buf = vec![0u8; 12 + escape_size as usize];
    let prefix = NvAdminIoctlHeader {
        adapter_id: 7,
        flags: 0,
        escape_size,
    };
    prefix.encode(&mut buf[..12]).expect("prefix encode");
    let hdr = NvlEscapeHeader {
        signature: if sig_ok { 0x4E56_4441 } else { 0xDEAD_BEEF },
        version: 0x0001_0002,
        size: escape_size,
        client_signature: 0x4E56_2A2A,
        escape_id: 0x0500_0024,
        reserved0: [1, 2, 3],
        context_id: 9,
        reserved1: [4, 5, 6],
    };
    hdr.encode(&mut buf[12..12 + NVL_ESC_HEADER_BYTES])
        .expect("hdr encode");
    let req = RmControl {
        h_client: 0xabc,
        h_object: 0xdef,
        cmd: 0x2080_1201,
        flags: 0,
        params: 0x1122_3344_5566_7788,
        params_size: 64,
        status: 0,
    };
    req.encode(&mut buf[12 + NVL_ESC_HEADER_BYTES..12 + NVL_ESC_HEADER_BYTES + RmControl::SIZE])
        .expect("req encode");
    buf
}

#[test]
fn diff_nvos54_request() {
    // Structured valids and field corruptions (len >= 12 domain).
    for escape_size in [0u32, 1, 0x30, 0x4f, 0x50, 0x51, 0x100, 0xFFFF_FFFF] {
        for sig_ok in [true, false] {
            let buf = valid_nvos54_buffer(escape_size.max(0x50), sig_ok);
            let mut crafted = buf.clone();
            if (crafted.len() as u32) >= 12 {
                crafted[8..12].copy_from_slice(&escape_size.to_le_bytes());
            }
            let got = parse_nvos54_request(&crafted);
            let want = oracle_nvos54(&crafted);
            match (got, want) {
                (Ok(g), Ok((total, hdr, req))) => {
                    assert_eq!(g.total, total);
                    assert_eq!(g.hdr, hdr);
                    assert_eq!(g.req, req);
                    assert_eq!(g.payload_off(), 12 + NVL_ESC_HEADER_BYTES);
                }
                (Err(g), Err(w)) => assert_eq!(g, w, "escape_size={escape_size:#x} sig={sig_ok}"),
                (g, w) => {
                    panic!("mismatch esc={escape_size:#x} sig={sig_ok}: got {g:?} want {w:?}")
                }
            }
        }
    }
    // Random buffers in the oracle-defined domain (len >= 12).
    let mut rng = XorShift::new(0xE5C3);
    for _ in 0..1024 {
        let len = 12 + rng.below(288);
        let buf = rng.buffer(len);
        let got = parse_nvos54_request(&buf);
        let want = oracle_nvos54(&buf);
        match (got, want) {
            (Ok(g), Ok((total, hdr, req))) => {
                assert_eq!((g.total, g.hdr, g.req), (total, hdr, req), "len={len}");
            }
            (Err(g), Err(w)) => assert_eq!(g, w, "len={len}"),
            (g, w) => panic!("mismatch len={len}: got {g:?} want {w:?}"),
        }
    }
    // Truncations of a valid buffer at EVERY length: never panics;
    // below 12 it is the documented hardening (Err, oracle undefined).
    let valid = valid_nvos54_buffer(0x60, true);
    for len in 0..=valid.len() {
        let piece = &valid[..len];
        match parse_nvos54_request(piece) {
            Ok(_) => assert!(len >= 0x4c, "unexpected Ok at len={len}"),
            Err(e) => assert_eq!(e, NvStatus::INVALID_ARGUMENT, "len={len}"),
        }
        if len >= 12 {
            let got = parse_nvos54_request(piece).map(|g| (g.total, g.hdr, g.req));
            assert_eq!(got, oracle_nvos54(piece), "truncation len={len}");
        }
    }
    // Overlong: trailing garbage past `total` is accepted exactly as
    // before (kernel only bounds-checks `total <= buf.len()`).
    let mut overlong = valid.clone();
    overlong.extend_from_slice(&[0xEE; 37]);
    let got = parse_nvos54_request(&overlong).expect("overlong ok");
    let want = oracle_nvos54(&overlong).expect("oracle overlong ok");
    assert_eq!((got.total, got.hdr, got.req), want);
}

#[test]
fn diff_pointer_list_params() {
    let counts = [0u32, 1, 2, 31, 32, 33, 51, 52, 53, 63, 64, 65, u32::MAX];
    let ptrs = [0u64, 1, 0x1000, 0x7FFF_FFFF_F000, u64::MAX];
    let lens = [0usize, 4, 8, 12, 16, 20, 64];
    for cnt in counts {
        for ptr in ptrs {
            for len in lens {
                let mut buf = vec![0xA5u8; len];
                if len >= 4 {
                    buf[0..4].copy_from_slice(&cnt.to_le_bytes());
                }
                if len >= 8 {
                    buf[4..8].copy_from_slice(&cnt.to_le_bytes());
                }
                if len >= 16 {
                    buf[8..16].copy_from_slice(&ptr.to_le_bytes());
                }
                assert_eq!(
                    parse_gr_get_info_params(&buf),
                    oracle_pointer_list(&buf, 0, 64),
                    "gr cnt={cnt} ptr={ptr:#x} len={len}"
                );
                assert_eq!(
                    parse_bus_get_info_params(&buf),
                    oracle_pointer_list(&buf, 0, 52),
                    "bus cnt={cnt} ptr={ptr:#x} len={len}"
                );
                assert_eq!(
                    parse_clk_get_info_params(&buf),
                    oracle_pointer_list(&buf, 4, 32),
                    "clk cnt={cnt} ptr={ptr:#x} len={len}"
                );
            }
        }
    }
    let mut rng = XorShift::new(0xE5C4);
    for _ in 0..512 {
        let blen = rng.below(72);
        let buf = rng.buffer(blen);
        assert_eq!(
            parse_gr_get_info_params(&buf),
            oracle_pointer_list(&buf, 0, 64)
        );
        assert_eq!(
            parse_bus_get_info_params(&buf),
            oracle_pointer_list(&buf, 0, 52)
        );
        assert_eq!(
            parse_clk_get_info_params(&buf),
            oracle_pointer_list(&buf, 4, 32)
        );
    }
}

#[test]
fn diff_bus_v2_build_and_patch() {
    assert_eq!(BUS_GET_INFO_V2_SIZE, 420);
    let mut rng = XorShift::new(0xE5C5);
    // Build: kernel defined for len >= 4 (fixed 420 in practice).
    for len in [4usize, 5, 12, 420, 512] {
        for cnt in [0usize, 1, 51, 52, usize::MAX] {
            let mut a = rng.buffer(len);
            let mut b = a.clone();
            oracle_build_bus(&mut a, cnt);
            assert!(build_bus_get_info_v2(&mut b, cnt as u32), "len={len}");
            assert_eq!(a, b, "len={len} cnt={cnt}");
        }
    }
    // Short buffers fail closed without writing.
    for len in [0usize, 1, 3] {
        let mut buf = vec![0xABu8; len];
        assert!(!build_bus_get_info_v2(&mut buf, 7));
        assert_eq!(buf, vec![0xABu8; len]);
    }
    // Patch: structured entry tables + random buffers (len >= 12).
    let entry_choices = [0x0du32, 0x0f, 0x01, 0xFFFF_FFFF];
    let val_choices = [0u32, 1, 0x0001_0000, 0x42];
    for cnt_field in [0u32, 1, 3, 10, 999, u32::MAX] {
        for len in [12usize, 20, 44, 420] {
            for trial in 0..8 {
                let mut buf = vec![0u8; len];
                buf[0..4].copy_from_slice(&cnt_field.to_le_bytes());
                let max_items = (len - 4) / 8;
                for i in 0..max_items {
                    let idx = entry_choices[(trial + i) % entry_choices.len()];
                    let val = val_choices[(trial * 3 + i) % val_choices.len()];
                    buf[4 + i * 8..8 + i * 8].copy_from_slice(&idx.to_le_bytes());
                    buf[8 + i * 8..12 + i * 8].copy_from_slice(&val.to_le_bytes());
                }
                let mut a = buf.clone();
                let mut b = buf.clone();
                oracle_patch_bus(&mut a, 0xA3);
                patch_bus_get_info_v2(&mut b, 0xA3);
                assert_eq!(a, b, "cnt={cnt_field} len={len} trial={trial}");
            }
        }
    }
    for _ in 0..256 {
        let len = 12 + rng.below(300);
        let mut a = rng.buffer(len);
        let mut b = a.clone();
        let pci_bus = rng.u32v();
        oracle_patch_bus(&mut a, pci_bus);
        patch_bus_get_info_v2(&mut b, pci_bus);
        assert_eq!(a, b, "random len={len}");
    }
    // Patch is total on tiny buffers (extracted-only domain).
    for len in [0usize, 1, 3, 4, 11] {
        let mut buf = rng.buffer(len);
        let before = buf.clone();
        patch_bus_get_info_v2(&mut buf, 9);
        assert_eq!(buf, before, "len={len} must be untouched");
    }
}

#[test]
fn diff_nv0000_ptrs_and_clk() {
    let mut rng = XorShift::new(0xE5C6);
    for _ in 0..512 {
        let blen = rng.below(48);
        let buf = rng.buffer(blen);
        let want = Nv0000StringPtrs {
            driver: u64_at(&buf, 0x08).unwrap_or(0),
            version: u64_at(&buf, 0x10).unwrap_or(0),
            title: u64_at(&buf, 0x18).unwrap_or(0),
        };
        assert_eq!(parse_nv0000_string_ptrs(&buf), want);
        assert_eq!(parse_nv0000_name_ptr(&buf), u64_at(&buf, 0x10).unwrap_or(0));
    }
    // Domain sweep: edges + random.
    let mut domains: Vec<u32> = vec![
        0x20,
        0x40,
        0x01,
        0x80,
        0x1_0000,
        0,
        0x21,
        0x41,
        0x02,
        0x81,
        0x2_0000,
        u32::MAX,
    ];
    for _ in 0..256 {
        domains.push(rng.u32v());
    }
    for dom in domains {
        assert_eq!(
            clk_freq_khz_for_domain(dom),
            oracle_clk_freq(dom),
            "dom={dom:#x}"
        );
    }
    // Entry freq writes across lengths (kernel entry is fixed 28B).
    for len in [0usize, 8, 12, 16, 28, 64] {
        let mut a = rng.buffer(len);
        let mut b = a.clone();
        let freq = rng.u32v();
        if len >= 12 {
            a[0x08..0x0c].copy_from_slice(&freq.to_le_bytes());
        }
        if len >= 16 {
            a[0x0c..0x10].copy_from_slice(&freq.to_le_bytes());
        }
        write_clk_entry_freqs(&mut b, freq);
        assert_eq!(a, b, "entry len={len}");
    }
}

#[test]
fn clk_get_info_escape_predicate_matches_only_rm_control_clk() {
    use nv_win_abi::wddm::{esc_id, NVL_ESC_SIGNATURE};
    fn packet(len: usize, sig: u32, eid: u32, cmd: u32) -> Vec<u8> {
        let mut buf = vec![0xAAu8; len];
        if len >= 4 {
            buf[0..4].copy_from_slice(&sig.to_le_bytes());
        }
        if len >= 0x14 {
            buf[0x10..0x14].copy_from_slice(&eid.to_le_bytes());
        }
        if len >= 0x3c {
            buf[0x38..0x3c].copy_from_slice(&cmd.to_le_bytes());
        }
        buf
    }
    // Both RM_CONTROL forms carrying CLK_GET_INFO are refused.
    for eid in [esc_id::RM_CONTROL, esc_id::RM_CONTROL_INLINE] {
        assert!(is_clk_get_info_escape(&packet(
            0x54,
            NVL_ESC_SIGNATURE,
            eid,
            0x2080_1002
        )));
    }
    // Other control IDs, other escape IDs, foreign signatures, and short
    // buffers are not classified as the CLK refusal.
    assert!(!is_clk_get_info_escape(&packet(
        0x54,
        NVL_ESC_SIGNATURE,
        esc_id::RM_CONTROL_INLINE,
        0x2080_1802
    )));
    assert!(!is_clk_get_info_escape(&packet(
        0x54,
        NVL_ESC_SIGNATURE,
        0x0100_0001,
        0x2080_1002
    )));
    assert!(!is_clk_get_info_escape(&packet(
        0x54,
        0x4E56_4458,
        esc_id::RM_CONTROL,
        0x2080_1002
    )));
    for len in 0..0x3c {
        assert!(!is_clk_get_info_escape(&packet(
            len,
            NVL_ESC_SIGNATURE,
            esc_id::RM_CONTROL,
            0x2080_1002
        )));
    }
    let mut rng = XorShift::new(0xE5C8);
    for len in 0..=128 {
        let buf = rng.buffer(len);
        let copy = buf.clone();
        let _ = is_clk_get_info_escape(&buf);
        assert_eq!(buf, copy, "predicate must be read-only");
    }
}

#[test]
fn diff_routing_and_alloc_targets() {
    let mut rng = XorShift::new(0xE5C7);
    let mut cmds: Vec<u32> = vec![
        0x2080_0406,
        0x0080_0289,
        0x2080_0142,
        0x2080_0405,
        0x2080_0407,
        0x0080_0288,
        0x2080_0143,
        0,
        u32::MAX,
    ];
    for hi in [0x0080u32, 0x2080, 0x0000, 0xFFFF, 0x2081] {
        for lo in [0u32, 1, 0xFFFF] {
            cmds.push((hi << 16) | lo);
        }
    }
    for _ in 0..256 {
        cmds.push(rng.u32v());
    }
    for cmd in cmds {
        assert_eq!(
            is_local_first_cmd(cmd),
            matches!(cmd, 0x2080_0406 | 0x0080_0289 | 0x2080_0142),
            "cmd={cmd:#x}"
        );
        assert_eq!(
            cmd_family_gsp_eligible(cmd),
            matches!(cmd >> 16, 0x0080 | 0x2080),
            "cmd={cmd:#x}"
        );
    }
    for _ in 0..512 {
        let blen = rng.below(96);
        let buf = rng.buffer(blen);
        let want = AllocReplyTargets {
            class_id: u32_at(&buf, 0x48).unwrap_or(0),
            h_new: u32_at(&buf, 0x44).unwrap_or(0),
            p_alloc: u64_at(&buf, 0x4c).unwrap_or(0),
        };
        assert_eq!(parse_alloc_reply_targets(&buf), want);
    }
}

#[test]
fn diff_gr_sizes_and_tokens() {
    let mut rng = XorShift::new(0xE5C8);
    for len in [0usize, 8, 0xC0, 0x680, 2048] {
        for _ in 0..64 {
            let buf = rng.buffer(len);
            assert_eq!(
                parse_gr_global_ctx_sizes(&buf),
                oracle_gr_sizes(&buf),
                "len={len}"
            );
            assert_eq!(
                parse_work_submit_token(&buf),
                u32_at(&buf, 0).unwrap_or(0),
                "len={len}"
            );
            assert_eq!(
                parse_channel_create_id(&buf),
                u32_at(&buf, 0x8c).unwrap_or(0),
                "len={len}"
            );
        }
    }
    // Structured size fields at every table index.
    let size_choices = [0u32, 1, 0x1000, 0x1001, 0x1FFF, 0x20_0000, u32::MAX];
    let indices = [0x00u32, 0x10, 0x11, 0x12, 0x13, 0x14, 0x15, 0x16, 0x18];
    for idx in indices {
        for size in size_choices {
            let mut buf = vec![0u8; 0x100];
            buf[(idx as usize) * 8..(idx as usize) * 8 + 4].copy_from_slice(&size.to_le_bytes());
            assert_eq!(
                parse_gr_global_ctx_sizes(&buf),
                oracle_gr_sizes(&buf),
                "idx={idx:#x} size={size:#x}"
            );
        }
    }
    // GFXP rule: [4]==0 zeroes [5] even when [5] field is nonzero.
    // sizes[4] reads reply index 0x15; sizes[5] reads reply index 0x16.
    {
        let mut buf = vec![0u8; 0xC0];
        buf[0x16 * 8..0x16 * 8 + 4].copy_from_slice(&0x9000u32.to_le_bytes());
        let got = parse_gr_global_ctx_sizes(&buf);
        assert_eq!(got.sizes[4], 0);
        assert_eq!(got.sizes[5], 0);
    }
    // Token readiness grid.
    let statuses = [
        Ok(NvStatus::OK),
        Ok(NvStatus(0x40)),
        Ok(NvStatus(0x41)),
        Ok(NvStatus::INVALID_ARGUMENT),
        Err(NvStatus::OK),
        Err(NvStatus(0x40)),
    ];
    for tok in [0u32, 1, 0xFFFF_FFFF] {
        for st in statuses {
            assert_eq!(
                work_submit_ready(tok, st),
                oracle_token_ready(tok, st),
                "tok={tok} st={st:?}"
            );
        }
    }
}

#[test]
fn diff_user_range() {
    let vas = [
        0u64,
        1,
        USER_VA_MIN - 1,
        USER_VA_MIN,
        USER_VA_MIN + 1,
        0x0000_7FFF_FFFE_F000,
        USER_VA_MAX - 1,
        USER_VA_MAX,
        USER_VA_MAX + 1,
        u64::MAX - 0x1000,
        u64::MAX,
    ];
    let lens = [0usize, 1, 0x1000, 0x2000, usize::MAX];
    for va in vas {
        for len in lens {
            assert_eq!(
                is_valid_user_range(va, len),
                oracle_user_range(va, len),
                "va={va:#x} len={len:#x}"
            );
        }
    }
    let mut rng = XorShift::new(0xE5C9);
    for _ in 0..512 {
        let va = rng.next_u64();
        let len = rng.below(0x1_0000_0000);
        assert_eq!(is_valid_user_range(va, len), oracle_user_range(va, len));
    }
}

// ---------------------------------------------------------------------------
// Fuzz-style hostility: every extracted decoder over arbitrary bytes
// of every length 0..=512 must not panic and must fail closed where
// the API has a rejection channel.
// ---------------------------------------------------------------------------

#[test]
fn fuzz_extracted_decoders_never_panic() {
    let mut rng = XorShift::new(0xE5CA);
    for len in (0..=512usize).step_by(1) {
        let buf = rng.buffer(len);
        let _ = classify_admin_ioctl(rng.u32v());
        let _ = parse_admin_escape_id_sub(&buf);
        let parsed = parse_nvos54_request(&buf);
        if len < 12 {
            assert!(parsed.is_err(), "len={len}");
        }
        let _ = parse_gr_get_info_params(&buf);
        let _ = parse_bus_get_info_params(&buf);
        let _ = parse_clk_get_info_params(&buf);
        let _ = parse_nv0000_string_ptrs(&buf);
        let _ = parse_nv0000_name_ptr(&buf);
        let _ = parse_alloc_reply_targets(&buf);
        let _ = parse_gr_global_ctx_sizes(&buf);
        let _ = parse_work_submit_token(&buf);
        let _ = parse_channel_create_id(&buf);
        let mut copy = buf.clone();
        patch_bus_get_info_v2(&mut copy, rng.u32v());
        let mut entry = buf.clone();
        write_clk_entry_freqs(&mut entry, rng.u32v());
        let mut bus = buf.clone();
        let _ = build_bus_get_info_v2(&mut bus, rng.u32v());
        let _ = clk_freq_khz_for_domain(rng.u32v());
        let _ = is_local_first_cmd(rng.u32v());
        let _ = cmd_family_gsp_eligible(rng.u32v());
        let _ = is_valid_user_range(rng.next_u64(), rng.below(0x1_0000_0000));
    }
    // Single-bit corruptions of a valid escape at every byte: no panic,
    // and Ok results must still decode through the oracle identically.
    let valid = valid_nvos54_buffer(0x60, true);
    for bit in 0..(valid.len() * 8) {
        let mut corrupted = valid.clone();
        corrupted[bit / 8] ^= 1u8 << (bit % 8);
        let got = parse_nvos54_request(&corrupted).map(|g| (g.total, g.hdr, g.req));
        assert_eq!(got, oracle_nvos54(&corrupted), "bit={bit}");
    }
}

/// P-Muse-17 gap closing: `wddm_args` layout differential. The kernel
/// reads these `#[repr(C)]` structs through raw pointers, so the
/// documented field offsets (Microsoft Learn layouts transcribed in
/// `wddm_args.rs`) are pinned here against `offset_of!`/`size_of` —
/// any drift breaks this test instead of silently corrupting reads.
#[test]
fn fuzz_wddm_args_layout_differential() {
    use core::mem::{offset_of, size_of};
    use nv_win_abi::wddm_args::{
        DxgkAdapterPerfData, DxgkArgCommitVidPn, DxgkArgQueryVidPnHwCapability,
        DxgkArgRecommendFunctionalVidPn, DxgkArgSetPalette, DxgkArgSetPointerPosition,
        DxgkArgSetPointerShape, DxgkChildStatus,
    };

    assert_eq!(size_of::<DxgkArgSetPalette>(), 24);
    assert_eq!(offset_of!(DxgkArgSetPalette, vid_pn_source_id), 0);
    assert_eq!(offset_of!(DxgkArgSetPalette, first_entry), 4);
    assert_eq!(offset_of!(DxgkArgSetPalette, num_entries), 8);
    assert_eq!(offset_of!(DxgkArgSetPalette, lookup_table), 16);

    assert_eq!(size_of::<DxgkArgSetPointerPosition>(), 16);
    assert_eq!(offset_of!(DxgkArgSetPointerPosition, vid_pn_source_id), 0);
    assert_eq!(offset_of!(DxgkArgSetPointerPosition, x), 4);
    assert_eq!(offset_of!(DxgkArgSetPointerPosition, y), 8);
    assert_eq!(offset_of!(DxgkArgSetPointerPosition, flags), 12);

    assert_eq!(size_of::<DxgkArgSetPointerShape>(), 40);
    assert_eq!(offset_of!(DxgkArgSetPointerShape, flags), 0);
    assert_eq!(offset_of!(DxgkArgSetPointerShape, width), 4);
    assert_eq!(offset_of!(DxgkArgSetPointerShape, height), 8);
    assert_eq!(offset_of!(DxgkArgSetPointerShape, pitch), 12);
    assert_eq!(offset_of!(DxgkArgSetPointerShape, vid_pn_source_id), 16);
    assert_eq!(offset_of!(DxgkArgSetPointerShape, pixels), 24);
    assert_eq!(offset_of!(DxgkArgSetPointerShape, x_hot), 32);
    assert_eq!(offset_of!(DxgkArgSetPointerShape, y_hot), 36);

    assert_eq!(size_of::<DxgkArgQueryVidPnHwCapability>(), 24);
    assert_eq!(
        offset_of!(DxgkArgQueryVidPnHwCapability, functional_vid_pn),
        0
    );
    assert_eq!(offset_of!(DxgkArgQueryVidPnHwCapability, source_id), 8);
    assert_eq!(offset_of!(DxgkArgQueryVidPnHwCapability, target_id), 12);
    assert_eq!(
        offset_of!(DxgkArgQueryVidPnHwCapability, vid_pn_hw_caps),
        16
    );

    assert_eq!(size_of::<DxgkArgRecommendFunctionalVidPn>(), 48);
    assert_eq!(
        offset_of!(DxgkArgRecommendFunctionalVidPn, number_of_targets),
        0
    );
    assert_eq!(
        offset_of!(
            DxgkArgRecommendFunctionalVidPn,
            target_prioritization_vector
        ),
        8
    );
    assert_eq!(
        offset_of!(DxgkArgRecommendFunctionalVidPn, recommended_vid_pn),
        16
    );
    assert_eq!(
        offset_of!(DxgkArgRecommendFunctionalVidPn, request_reason),
        24
    );
    assert_eq!(
        offset_of!(DxgkArgRecommendFunctionalVidPn, private_driver_data),
        32
    );
    assert_eq!(
        offset_of!(DxgkArgRecommendFunctionalVidPn, private_data_size),
        40
    );

    assert_eq!(size_of::<DxgkArgCommitVidPn>(), 32);
    assert_eq!(offset_of!(DxgkArgCommitVidPn, functional_vid_pn), 0);
    assert_eq!(offset_of!(DxgkArgCommitVidPn, affected_vid_pn_source_id), 8);
    assert_eq!(
        offset_of!(DxgkArgCommitVidPn, monitor_connectivity_checks),
        12
    );
    assert_eq!(offset_of!(DxgkArgCommitVidPn, primary_allocation), 16);
    assert_eq!(offset_of!(DxgkArgCommitVidPn, flags), 24);

    assert_eq!(size_of::<DxgkChildStatus>(), 12);
    assert_eq!(offset_of!(DxgkChildStatus, r#type), 0);
    assert_eq!(offset_of!(DxgkChildStatus, child_uid), 4);
    assert_eq!(offset_of!(DxgkChildStatus, value), 8);

    assert_eq!(size_of::<DxgkAdapterPerfData>(), 0x38);
    assert_eq!(offset_of!(DxgkAdapterPerfData, memory_frequency), 0);
    assert_eq!(offset_of!(DxgkAdapterPerfData, max_memory_frequency), 8);
    assert_eq!(offset_of!(DxgkAdapterPerfData, max_memory_frequency_oc), 16);
    assert_eq!(offset_of!(DxgkAdapterPerfData, memory_bandwidth), 24);
    assert_eq!(offset_of!(DxgkAdapterPerfData, pcie_bandwidth), 32);
    assert_eq!(offset_of!(DxgkAdapterPerfData, fan_rpm), 0x28);
    assert_eq!(offset_of!(DxgkAdapterPerfData, power), 0x2c);
    assert_eq!(offset_of!(DxgkAdapterPerfData, temperature), 0x30);
    assert_eq!(offset_of!(DxgkAdapterPerfData, power_state_override), 0x34);

    // Sentinel construction sanity: every field round-trips by name.
    let shape = DxgkArgSetPointerShape {
        flags: 0x1111_1111,
        width: 0x2222_2222,
        height: 0x3333_3333,
        pitch: 0x4444_4444,
        vid_pn_source_id: 0x5555_5555,
        _pad0: 0x6666_6666,
        pixels: 0x7777_7777_8888_8888,
        x_hot: 0x9999_9999,
        y_hot: 0xAAAA_AAAA,
    };
    assert_eq!(shape.pixels, 0x7777_7777_8888_8888);
    assert_eq!(shape.y_hot, 0xAAAA_AAAA);
}

/// P-Muse-20 audit evidence: `le::{u8,u16,u32,u64,i32}_at` must equal
/// the former kernel idiom `T::from_le_bytes(buf[off..off+N].try_into()
/// .unwrap())` at every offset where the old slicing was in-bounds
/// (`off + N <= buf.len()`), and must return `None` (never panic)
/// everywhere else. This is the equivalence the P-Muse-18 slice-1
/// dxgk.rs conversions rely on: guarded call sites therefore read
/// identical values; unguarded divergence would be old-code panic
/// vs new `None`/`unwrap_or(0)`.
#[test]
fn diff_le_helpers_equal_old_slicing() {
    use nv_win_abi::le::{i32_at, u16_at, u32_at, u64_at, u8_at};

    let mut rng = XorShift::new(0xE5D0);
    // Structured lengths incl. every slice-1 guard boundary.
    let mut lens: Vec<usize> = (0..=72).collect();
    lens.extend([0x100, 0x120, 0x290, 420, 512, 4096]);
    for len in lens {
        let buf = rng.buffer(len);
        for off in 0..=(len + 8) {
            // u8
            let want8 = buf.get(off).copied();
            assert_eq!(u8_at(&buf, off), want8, "u8 len={len} off={off}");
            // u16
            let want16 = if off + 2 <= len {
                Some(u16::from_le_bytes(buf[off..off + 2].try_into().unwrap()))
            } else {
                None
            };
            assert_eq!(u16_at(&buf, off), want16, "u16 len={len} off={off}");
            // u32
            let want32 = if off + 4 <= len {
                Some(u32::from_le_bytes(buf[off..off + 4].try_into().unwrap()))
            } else {
                None
            };
            assert_eq!(u32_at(&buf, off), want32, "u32 len={len} off={off}");
            // i32 (same bytes as u32)
            let wanti = want32.map(|v| v as i32);
            assert_eq!(i32_at(&buf, off), wanti, "i32 len={len} off={off}");
            // u64
            let want64 = if off + 8 <= len {
                Some(u64::from_le_bytes(buf[off..off + 8].try_into().unwrap()))
            } else {
                None
            };
            assert_eq!(u64_at(&buf, off), want64, "u64 len={len} off={off}");
        }
    }
    // Overflow offsets: checked_add path must yield None, never panic.
    let buf = [1u8; 16];
    for off in [usize::MAX, usize::MAX - 1, usize::MAX - 3, usize::MAX - 7] {
        assert_eq!(u32_at(&buf, off), None, "u32 off={off}");
        assert_eq!(u64_at(&buf, off), None, "u64 off={off}");
        assert_eq!(u16_at(&buf, off), None, "u16 off={off}");
    }
    // The exact slice-1 conversion shapes (variable starts included):
    // u32_at(v, base) == from_le_bytes(v[base..base+4]) in-bounds, and
    // the unwrap_or(0) fallback only fires out-of-bounds.
    for len in [0usize, 4, 8, 0x54, 420] {
        let buf = rng.buffer(len);
        for base in 0..=(len + 4) {
            let old: Option<u32> = if base + 4 <= len {
                Some(u32::from_le_bytes(buf[base..base + 4].try_into().unwrap()))
            } else {
                None
            };
            assert_eq!(u32_at(&buf, base).unwrap_or(0), old.unwrap_or(0));
        }
    }
}

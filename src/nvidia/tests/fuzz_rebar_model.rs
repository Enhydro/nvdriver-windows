//! Deterministic robustness fuzz for `gpu::rebar_model` (Resizable BAR
//! step 1 decoder), evidence `[V]` offline only: fixed xorshift seeds,
//! no external crates, bounded iterations. Asserts no panic, deterministic
//! replay, and geometry/translated-size invariants through public APIs.

use nv_win_core::gpu::rebar_model::{
    decode_bar1_rebar, size_bytes_for_code, RebarDecode, RebarError, BAR1_INDEX, EXT_CAP_START,
    REBAR_CAP_ID,
};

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

const TRANSLATED: u64 = 0x100_0000;

fn put(buf: &mut [u8], offset: usize, value: u32) {
    buf[offset..offset + 4].copy_from_slice(&value.to_le_bytes());
}

fn header(id: u32, next: u32) -> u32 {
    id | (next << 20)
}

fn ctrl(bar_idx: u32, nbars: u32, code: u32) -> u32 {
    bar_idx | (nbars << 5) | (code << 8)
}

fn check_invariants(cfg: &[u8]) {
    let decoded = decode_bar1_rebar(cfg);
    assert_eq!(
        decoded,
        decode_bar1_rebar(cfg),
        "replay must be deterministic"
    );
    match decoded {
        RebarDecode::Present(info) => {
            assert!(info.present);
            assert_eq!(info.bar_idx, BAR1_INDEX);
            assert!((1..=6).contains(&info.nbars));
            assert!(info.cap_offset + 12 <= cfg.len());
            assert_eq!(
                info.current_bytes,
                size_bytes_for_code(info.current_code).unwrap()
            );
            assert!(info.supports_size_code(info.current_code));
            assert!(info.max_bytes >= info.current_bytes);
            let header = u32::from_le_bytes(
                cfg[info.cap_offset..info.cap_offset + 4]
                    .try_into()
                    .unwrap(),
            );
            assert_eq!((header & 0xffff) as u16, REBAR_CAP_ID);
            let ctrl_off = info.cap_offset + 8 + 8 * usize::from(info.entry_index);
            let ctrl = u32::from_le_bytes(cfg[ctrl_off..ctrl_off + 4].try_into().unwrap());
            assert_eq!(
                ctrl & (1 << 13),
                0,
                "Present must not carry BAR_SIZE bit 13 (spec OPEN Q1)"
            );
            assert_eq!(
                decoded.bar1_size_or_translated(TRANSLATED),
                info.current_bytes
            );
        }
        RebarDecode::Absent | RebarDecode::Unknown(_) => {
            assert_eq!(decoded.bar1_size_or_translated(TRANSLATED), TRANSLATED);
        }
    }
}

#[test]
fn fuzz_rebar_model_random_buffers_never_panic() {
    let mut rng = XorShift::new(0x5245_4241_5200_0001);
    for len in 0..=0x420usize {
        let cfg = rng.buffer(len);
        check_invariants(&cfg);
    }
    for _ in 0..2048 {
        let len = rng.below(0x500);
        let cfg = rng.buffer(len);
        check_invariants(&cfg);
    }
}

#[test]
fn fuzz_rebar_model_valid_config_truncation_and_bit_flips() {
    let mut rng = XorShift::new(0x5245_4241_5200_0002);
    let mut cfg = vec![0u8; 0x200];
    put(&mut cfg, 0x100, header(0x0001, 0x140));
    put(&mut cfg, 0x140, header(REBAR_CAP_ID as u32, 0));
    put(&mut cfg, 0x144, (1u32 << (8 + 4)) | (1u32 << (15 + 4)));
    put(&mut cfg, 0x148, (2 << 5) | (8 << 8));
    put(&mut cfg, 0x14c, (1u32 << (15 + 4)) | (1u32 << 16));
    put(&mut cfg, 0x150, 1 | (2 << 5) | (15 << 8));
    assert!(matches!(decode_bar1_rebar(&cfg), RebarDecode::Present(_)));
    for len in 0..=cfg.len() {
        check_invariants(&cfg[..len]);
    }
    for _ in 0..512 {
        let mut corrupted = cfg.clone();
        let idx = rng.below(corrupted.len());
        corrupted[idx] ^= 1u8 << (rng.below(8) as u32);
        check_invariants(&corrupted);
    }
}

#[test]
fn fuzz_rebar_model_bar_size_bit13_always_unknown() {
    // OPEN Q1: bit 13 set in any control dword must never yield Present.
    for low_code in 0..32u32 {
        let mut cfg = vec![0u8; 0x120];
        put(&mut cfg, 0x100, header(REBAR_CAP_ID as u32, 0));
        put(&mut cfg, 0x104, 0xFFFF_FFF0);
        put(&mut cfg, 0x108, ctrl(1, 1, low_code) | (1 << 13));
        let decoded = decode_bar1_rebar(&cfg);
        assert_eq!(
            decoded,
            RebarDecode::Unknown(RebarError::BarSizeBit13Set),
            "low code {low_code}"
        );
        check_invariants(&cfg);
    }
}

#[test]
fn fuzz_rebar_model_structured_chains() {
    let mut rng = XorShift::new(0x5245_4241_5200_0003);
    for _ in 0..2048 {
        let len = 0x100 + 4 * rng.below(0x80);
        let mut cfg = vec![0u8; len];
        let mut off = EXT_CAP_START;
        let mut examined = 0usize;
        while examined < 64 && off + 4 <= len {
            let id = if rng.next_u64() & 7 == 0 {
                REBAR_CAP_ID as u32
            } else {
                rng.u32v() & 0xffff
            };
            let next = if rng.next_u64() & 7 == 0 {
                0
            } else if rng.next_u64() & 7 == 0 {
                // Hostile: unaligned, below-base, backward or self-loop.
                match rng.below(4) {
                    0 => 0x102,
                    1 => 0x40,
                    2 => off as u32,
                    _ => off.saturating_sub(4) as u32,
                }
            } else {
                (off + 4 + 4 * rng.below(8)) as u32
            };
            put(&mut cfg, off, header(id, next));
            if id == REBAR_CAP_ID as u32 {
                if off + 12 <= len {
                    put(&mut cfg, off + 4, rng.u32v());
                    let nbars = rng.u32v() % 8;
                    // Codes 32..63 set control bit 13 (OPEN Q1) so the
                    // invariant exercises the fail-closed path as well.
                    let code = rng.u32v() % 64;
                    let bar = rng.u32v() % 3;
                    put(&mut cfg, off + 8, bar | (nbars << 5) | (code << 8));
                }
                break;
            }
            let next_usize = next as usize;
            if next_usize < EXT_CAP_START || next_usize <= off || next_usize > len {
                break;
            }
            off = next_usize;
            examined += 1;
        }
        check_invariants(&cfg);
    }
}

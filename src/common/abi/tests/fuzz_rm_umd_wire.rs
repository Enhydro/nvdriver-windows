//! Deterministic robustness fuzz for the RM/UMD wire-codec paths that
//! had no fuzz target yet (evidence `[V]`, offline only):
//! `rm_display_ctrl::decode_get_active_reply` (16 B vs 20 B reply
//! dispatch), `umd_submit::checksum_of` (FNV-1a) against an
//! independent oracle, the `is_known_engine_type` / `is_known_format`
//! / `is_known_bind_flags` discriminant predicates, and the
//! NVDU/NVSA/NVSB/NVSC envelope builders' `build`+`verify` contract
//! (every single-bit corruption of a valid encoding must fail
//! verification).
//!
//! Style matches the other suites: fixed xorshift seeds, no external
//! crates, bounded iterations, public APIs only.

use nv_win_abi::rm_display_ctrl::{
    decode_get_active_reply, GetActiveReply, SystemGetActive, SystemGetActive16,
};
use nv_win_abi::umd_submit::{
    checksum_of, is_known_bind_flags, is_known_engine_type, is_known_format, UmdAllocParams,
    UmdAllocPrivate, UmdCapsBlob, UmdDevicePrivate, UmdSubmitDesc, BIND_CONSTANT_BUFFER,
    ENGINE_TYPE_3D, FORMAT_R8G8B8A8_UNORM, MAX_SUBMIT_ALLOCS, MAX_SUBMIT_CMD_BYTES,
    MAX_SUBMIT_PATCHES, SUBMIT_ABI_VERSION,
};
use nv_win_abi::{Wire, WireError};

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

fn rd32(b: &[u8], off: usize) -> u32 {
    u32::from_le_bytes([b[off], b[off + 1], b[off + 2], b[off + 3]])
}

/// Independent FNV-1a/32 oracle restated from the algorithm definition.
fn fnv1a(bytes: &[u8]) -> u32 {
    let mut h: u32 = 0x811c_9dc5;
    for &b in bytes {
        h = (h ^ u32::from(b)).wrapping_mul(0x0100_0193);
    }
    h
}

#[test]
fn fuzz_checksum_of_oracle() {
    assert_eq!(checksum_of(&[]), 0x811c_9dc5);
    let mut rng = XorShift::new(0xB1);
    for len in 0..=512usize {
        let buf = rng.buffer(len);
        assert_eq!(checksum_of(&buf), fnv1a(&buf), "len {len}");
    }
    // One-step extension property of FNV-1a.
    for _ in 0..128 {
        let blen = rng.below(64);
        let buf = rng.buffer(blen);
        let b = rng.byte();
        let mut extended = buf.clone();
        extended.push(b);
        let want = (checksum_of(&buf) ^ u32::from(b)).wrapping_mul(0x0100_0193);
        assert_eq!(checksum_of(&extended), want);
    }
}

#[test]
fn fuzz_known_discriminant_predicates_oracle() {
    // Engine types: {1,2,3,5,7}; formats: {0,28,87}; bind: nonzero subset of 0x7f.
    for v in 0..300u32 {
        assert_eq!(
            is_known_engine_type(v),
            matches!(v, 1 | 2 | 3 | 5 | 7),
            "engine {v}"
        );
        assert_eq!(is_known_format(v), matches!(v, 0 | 28 | 87), "format {v}");
    }
    for v in [u32::MAX, 0x8000_0000, 1 << 16] {
        assert!(!is_known_engine_type(v));
        assert!(!is_known_format(v));
    }
    for flags in 0..=0x1ffu32 {
        let want = flags != 0 && (flags & !0x7fu32) == 0;
        assert_eq!(is_known_bind_flags(flags), want, "bind {flags:#x}");
    }
    assert!(is_known_bind_flags(BIND_CONSTANT_BUFFER));
    assert!(is_known_engine_type(ENGINE_TYPE_3D));
    assert!(is_known_format(FORMAT_R8G8B8A8_UNORM));
    let mut rng = XorShift::new(0xB2);
    for _ in 0..256 {
        let v = rng.u32v();
        assert_eq!(is_known_bind_flags(v), v != 0 && (v & !0x7f) == 0);
    }
}

#[test]
fn fuzz_decode_get_active_reply_dispatch() {
    let mut rng = XorShift::new(0xB3);
    // Length dispatch oracle: 16 -> V16, 20 -> V20, else Length{expected:16}.
    for len in 0..=64usize {
        let buf = rng.buffer(len);
        match decode_get_active_reply(&buf) {
            Ok(GetActiveReply::V16(v)) => {
                assert_eq!(len, 16);
                assert_eq!(v.subdevice, rd32(&buf, 0));
                assert_eq!(v.head, rd32(&buf, 4));
                assert_eq!(v.flags, rd32(&buf, 8));
                assert_eq!(v.display_id, rd32(&buf, 12));
            }
            Ok(GetActiveReply::V20(v)) => {
                assert_eq!(len, 20);
                assert_eq!(v.subdevice, rd32(&buf, 0));
                assert_eq!(v.display_id, rd32(&buf, 12));
                assert_eq!(v.stale_sor, rd32(&buf, 16));
            }
            Err(e) => {
                assert!(len != 16 && len != 20, "len {len} must decode");
                assert_eq!(
                    e,
                    WireError::Length {
                        expected: 16,
                        actual: len
                    }
                );
            }
        }
    }
    // Round-trips through the Wire encoders of both generations, and
    // every truncation / bit flip never panics (Ok only at exact lens
    // with fields matching the surviving bytes).
    for _ in 0..32 {
        let v16 = SystemGetActive16 {
            subdevice: rng.u32v(),
            head: rng.u32v(),
            flags: rng.u32v(),
            display_id: rng.u32v(),
        };
        let mut buf = [0u8; 16];
        v16.encode(&mut buf).expect("encode16");
        assert_eq!(decode_get_active_reply(&buf), Ok(GetActiveReply::V16(v16)));
        let v20 = SystemGetActive {
            stale_sor: rng.u32v(),
            ..SystemGetActive {
                subdevice: v16.subdevice,
                head: v16.head,
                flags: v16.flags,
                display_id: v16.display_id,
                stale_sor: 0,
            }
        };
        let mut buf20 = [0u8; 20];
        v20.encode(&mut buf20).expect("encode20");
        assert_eq!(
            decode_get_active_reply(&buf20),
            Ok(GetActiveReply::V20(v20))
        );
        for len in 0..20usize {
            let _ = decode_get_active_reply(&buf20[..len]);
        }
        for i in 0..20usize {
            for bit in 0..8u32 {
                let mut c = buf20;
                c[i] ^= 1u8 << bit;
                let _ = decode_get_active_reply(&c);
            }
        }
    }
}

// Note: every single-bit flip of a valid envelope encoding must decode
// to a struct whose `verify()` is false (magic/version/size gates plus
// the FNV checksum: a one-bit change always changes the hash, since
// each FNV step is a bijection for a fixed suffix). Asserted inline
// per envelope in the test below.

#[test]
fn fuzz_umdenv_build_verify_roundtrip() {
    let mut rng = XorShift::new(0xB4);
    for _ in 0..48 {
        // NVDU
        let dev = UmdDevicePrivate::build(rng.u32v(), rng.u32v(), rng.u32v());
        assert!(dev.verify());
        assert_eq!(dev.magic, 0x5544_564e);
        assert_eq!(dev.version, SUBMIT_ABI_VERSION);
        let mut buf = [0u8; UmdDevicePrivate::SIZE];
        dev.encode(&mut buf).expect("nvdu encode");
        assert_eq!(
            rd32(&buf, 0x14),
            fnv1a(&buf[..0x14]),
            "nvdu checksum oracle"
        );
        assert_eq!(UmdDevicePrivate::decode(&buf), Ok(dev));
        for i in 0..buf.len() {
            for bit in 0..8u32 {
                let mut c = buf;
                c[i] ^= 1u8 << bit;
                let flipped = UmdDevicePrivate::decode(&c).expect("len ok");
                assert!(!flipped.verify(), "nvdu byte {i} bit {bit}");
            }
        }
        // NVSA: zero size refuses at build; nonzero round-trips size.
        assert_eq!(
            UmdAllocPrivate::build(UmdAllocParams {
                width: 1,
                height: 1,
                depth: 1,
                mip_levels: 1,
                format: 28,
                bind_flags: 0x20,
                tiling: 0,
                size_bytes: 0,
            }),
            None
        );
        let size = (rng.next_u64() % ((1u64) << 40)) + 1;
        let alloc = UmdAllocPrivate::build(UmdAllocParams {
            width: rng.u32v(),
            height: rng.u32v(),
            depth: rng.u32v(),
            mip_levels: 1 + rng.below(16) as u32,
            format: rng.u32v(),
            bind_flags: rng.u32v(),
            tiling: rng.u32v(),
            size_bytes: size,
        })
        .expect("nvsa build");
        assert!(alloc.verify());
        assert_eq!(alloc.size_bytes(), size);
        assert_eq!(alloc.magic, 0x4153_564e);
        let mut abuf = [0u8; UmdAllocPrivate::SIZE];
        alloc.encode(&mut abuf).expect("nvsa encode");
        assert_eq!(rd32(&abuf, 0x2c), fnv1a(&abuf[..0x2c]));
        assert_eq!(UmdAllocPrivate::decode(&abuf), Ok(alloc));
        for i in 0..abuf.len() {
            for bit in 0..8u32 {
                let mut c = abuf;
                c[i] ^= 1u8 << bit;
                assert!(
                    !UmdAllocPrivate::decode(&c).expect("len ok").verify(),
                    "nvsa {i}/{bit}"
                );
            }
        }
        // NVSB
        let sub = UmdSubmitDesc::build(
            rng.next_u64(),
            rng.u32v(),
            rng.u32v(),
            rng.u32v(),
            rng.u32v(),
            rng.u32v(),
        );
        assert!(sub.verify());
        assert_eq!(sub.reserved, 0);
        assert_eq!(sub.magic, 0x4253_564e);
        let mut sbuf = [0u8; UmdSubmitDesc::SIZE];
        sub.encode(&mut sbuf).expect("nvsb encode");
        assert_eq!(rd32(&sbuf, 0x28), fnv1a(&sbuf[..0x28]));
        assert_eq!(UmdSubmitDesc::decode(&sbuf), Ok(sub));
        for i in 0..sbuf.len() {
            for bit in 0..8u32 {
                let mut c = sbuf;
                c[i] ^= 1u8 << bit;
                assert!(
                    !UmdSubmitDesc::decode(&c).expect("len ok").verify(),
                    "nvsb {i}/{bit}"
                );
            }
        }
    }
    // NVSC reference blob: field constants restated + bit-flip refusal.
    let caps = UmdCapsBlob::reference();
    assert!(caps.verify());
    assert_eq!(caps.magic, 0x4353_564e);
    assert_eq!(caps.version, SUBMIT_ABI_VERSION);
    assert_eq!(caps.struct_size as usize, UmdCapsBlob::SIZE);
    assert_eq!(caps.max_allocs as usize, MAX_SUBMIT_ALLOCS);
    assert_eq!(caps.max_patches as usize, MAX_SUBMIT_PATCHES);
    assert_eq!(caps.max_cmd_bytes, MAX_SUBMIT_CMD_BYTES);
    let mut cbuf = [0u8; UmdCapsBlob::SIZE];
    caps.encode(&mut cbuf).expect("nvsc encode");
    assert_eq!(rd32(&cbuf, 0x1c), fnv1a(&cbuf[..0x1c]));
    assert_eq!(UmdCapsBlob::decode(&cbuf), Ok(caps));
    for i in 0..cbuf.len() {
        for bit in 0..8u32 {
            let mut c = cbuf;
            c[i] ^= 1u8 << bit;
            assert!(
                !UmdCapsBlob::decode(&c).expect("len ok").verify(),
                "nvsc {i}/{bit}"
            );
        }
    }
    // Random buffers decoded as envelopes: verify() must agree with a
    // fully independent oracle (magic/version[/size] + FNV of prefix).
    let mut rng = XorShift::new(0xB5);
    for _ in 0..256 {
        let buf = rng.buffer(UmdDevicePrivate::SIZE);
        let d = UmdDevicePrivate::decode(&buf).expect("len ok");
        let want = d.magic == 0x5544_564e
            && d.version == SUBMIT_ABI_VERSION
            && fnv1a(&buf[..UmdDevicePrivate::SIZE - 4]) == d.checksum;
        assert_eq!(d.verify(), want);
        let buf = rng.buffer(UmdCapsBlob::SIZE);
        let d = UmdCapsBlob::decode(&buf).expect("len ok");
        let want = d.magic == 0x4353_564e
            && d.version == SUBMIT_ABI_VERSION
            && d.struct_size as usize == UmdCapsBlob::SIZE
            && fnv1a(&buf[..UmdCapsBlob::SIZE - 4]) == d.checksum;
        assert_eq!(d.verify(), want);
    }
}

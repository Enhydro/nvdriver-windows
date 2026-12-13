//! Deterministic seeded sweeps for the GMMU root-install codec
//! (roadmap §11.7 Item 2(b)). Evidence `[V]` offline only:
//! random params roundtrip exactly, random bytes decode without
//! panic (Ok implies re-encode == input), short/long buffers are
//! typed errors.

use nv_win_core::gpu::display::gmmu_root_install::{
    SetPageDirectoryParams, UnsetPageDirectoryParams,
};
use nv_win_core::gpu::display::rm_link_transport::RmLinkError;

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
    fn below(&mut self, bound: usize) -> usize {
        (self.next_u64() % bound as u64) as usize
    }
    fn u32v(&mut self) -> u32 {
        (self.next_u64() >> 32) as u32
    }
    fn u64v(&mut self) -> u64 {
        self.next_u64()
    }
}

#[test]
fn fuzz_set_random_params_roundtrip_exact() {
    let mut r = XorShift::new(0x8018);
    for _ in 0..4096 {
        let p = SetPageDirectoryParams {
            phys_address: r.u64v(),
            num_entries: r.u32v(),
            flags: r.u32v(),
            h_vaspace: r.u32v(),
            ch_id: r.u32v(),
            sub_device_id: r.u32v(),
            pasid: r.u32v(),
        };
        let mut out = [0u8; 32];
        assert_eq!(p.encode_to(&mut out), Ok(32));
        assert_eq!(SetPageDirectoryParams::decode_from(&out), Ok(p));
    }
}

#[test]
fn fuzz_set_random_bytes_never_panic_reencode_identity() {
    let mut r = XorShift::new(0x5eed);
    for _ in 0..4096 {
        let mut buf = [0u8; 32];
        for b in &mut buf {
            *b = r.byte();
        }
        let p = SetPageDirectoryParams::decode_from(&buf).unwrap();
        let mut out = [0u8; 32];
        assert_eq!(p.encode_to(&mut out), Ok(32));
        assert_eq!(out, buf);
        // Random lengths: typed error unless exactly 32.
        let len = r.below(48);
        let mut slice = vec![0u8; len];
        for b in &mut slice {
            *b = r.byte();
        }
        let res = SetPageDirectoryParams::decode_from(&slice);
        if len == 32 {
            assert!(res.is_ok());
        } else {
            assert_eq!(
                res,
                Err(RmLinkError::BufferTooSmall {
                    needed: 32,
                    have: len
                })
            );
        }
    }
}

#[test]
fn fuzz_unset_random_roundtrip_and_lengths() {
    let mut r = XorShift::new(0x14);
    for _ in 0..2048 {
        let p = UnsetPageDirectoryParams {
            h_vaspace: r.u32v(),
            sub_device_id: r.u32v(),
        };
        let mut out = [0u8; 8];
        assert_eq!(p.encode_to(&mut out), Ok(8));
        assert_eq!(UnsetPageDirectoryParams::decode_from(&out), Ok(p));
        let len = r.below(20);
        let mut slice = vec![0u8; len];
        for b in &mut slice {
            *b = r.byte();
        }
        let res = UnsetPageDirectoryParams::decode_from(&slice);
        if len == 8 {
            assert!(res.is_ok());
        } else {
            assert_eq!(
                res,
                Err(RmLinkError::BufferTooSmall {
                    needed: 8,
                    have: len
                })
            );
        }
    }
}

#[test]
fn fuzz_encode_short_buffer_never_partial_panics() {
    let mut r = XorShift::new(0xbeef);
    for _ in 0..1024 {
        let p = SetPageDirectoryParams::for_root(r.u64v(), r.u32v(), r.u32v(), r.u32v(), r.u32v());
        let dlen = r.below(40);
        let mut out = vec![0u8; dlen];
        let res = p.encode_to(&mut out);
        if dlen >= 32 {
            assert_eq!(res, Ok(32));
            assert_eq!(SetPageDirectoryParams::decode_from(&out[..32]), Ok(p));
        } else {
            assert_eq!(
                res,
                Err(RmLinkError::BufferTooSmall {
                    needed: 32,
                    have: dlen
                })
            );
        }
    }
}

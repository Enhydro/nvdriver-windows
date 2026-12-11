//! Host tests `[V]` for the UMD<->KMD submission validator. Offline only:
//! no hardware, no VM, no heap, deterministic seeds.

use super::*;
use nv_win_abi::umd_submit::{
    UmdAllocParams, BIND_SHADER_RESOURCE, ENGINE_TYPE_3D, ENGINE_TYPE_COMPUTE,
    FORMAT_B8G8R8A8_UNORM, FORMAT_R8G8B8A8_UNORM, FORMAT_UNKNOWN,
};

fn reference_alloc() -> UmdAllocPrivate {
    UmdAllocPrivate::build(UmdAllocParams {
        width: 64,
        height: 64,
        depth: 1,
        mip_levels: 1,
        format: FORMAT_B8G8R8A8_UNORM,
        bind_flags: BIND_RENDER_TARGET,
        tiling: TILING_TILED,
        size_bytes: 16384,
    })
    .unwrap()
}

fn reference_submit(fence: u32) -> (UmdSubmitDesc, [UmdAllocHandle; 2], [UmdPatchEntry; 1]) {
    let desc = UmdSubmitDesc::build(0x1_0000_1000, 64, fence, 2, 1, 0);
    let allocs = [
        UmdAllocHandle {
            handle: 11,
            flags: 0,
        },
        UmdAllocHandle {
            handle: 22,
            flags: 1,
        },
    ];
    let patches = [UmdPatchEntry {
        patch_offset: 16,
        alloc_slot: 1,
    }];
    (desc, allocs, patches)
}

fn registered() -> SubmitValidator {
    let mut v = SubmitValidator::with_reference_caps();
    v.register_alloc(11).unwrap();
    v.register_alloc(22).unwrap();
    v
}

#[test]
fn golden_device_alloc_caps_submit_flow() {
    let v = registered();
    let dev = UmdDevicePrivate::build(3, ENGINE_TYPE_3D, 0);
    assert_eq!(v.validate_device(&dev), Ok(()));
    assert_eq!(v.validate_alloc(&reference_alloc()), Ok(()));

    let caps = UmdCapsBlob::reference();
    assert_eq!(validate_caps(&caps), Ok(()));

    let mut v = v;
    let (desc, allocs, patches) = reference_submit(1);
    assert_eq!(v.validate_submit(&desc, &allocs, &patches), Ok(()));
    assert_eq!(v.last_fence(), Some(1));
    // Fence advances strictly.
    let (desc2, _, _) = reference_submit(2);
    assert_eq!(v.validate_submit(&desc2, &allocs, &patches), Ok(()));
    assert_eq!(v.last_fence(), Some(2));
}

#[test]
fn device_rejections_are_fail_closed() {
    let v = registered();
    let good = UmdDevicePrivate::build(0, ENGINE_TYPE_COMPUTE, 0);

    let mut bad = good;
    bad.magic = 0xdead_beef;
    assert_eq!(v.validate_device(&bad), Err(SubmitAbiError::BadMagic));

    let mut bad = good;
    bad.version = 2;
    assert_eq!(v.validate_device(&bad), Err(SubmitAbiError::BadVersion));

    let mut bad = good;
    bad.checksum ^= 0x01;
    assert_eq!(v.validate_device(&bad), Err(SubmitAbiError::BadChecksum));

    let bad = UmdDevicePrivate::build(0, 4, 0);
    assert_eq!(v.validate_device(&bad), Err(SubmitAbiError::BadEngine));

    let bad = UmdDevicePrivate::build(8, ENGINE_TYPE_3D, 0);
    assert_eq!(v.validate_device(&bad), Err(SubmitAbiError::BadNode));
}

#[test]
fn alloc_rejections_are_fail_closed() {
    let v = registered();
    let good = reference_alloc();

    let mut bad = good;
    bad.magic = 1;
    assert_eq!(v.validate_alloc(&bad), Err(SubmitAbiError::BadMagic));

    let mut bad = good;
    bad.version = 9;
    assert_eq!(v.validate_alloc(&bad), Err(SubmitAbiError::BadVersion));

    let mut bad = good;
    bad.width ^= 0x10;
    assert_eq!(v.validate_alloc(&bad), Err(SubmitAbiError::BadChecksum));

    for (w, h, d) in [(0, 64, 1), (64, 0, 1), (64, 64, 0), (16385, 64, 1)] {
        let mut bad = good;
        bad.width = w;
        bad.height = h;
        bad.depth = d;
        // Re-stamp so the failure is the dims check, not the checksum.
        let mut buf = [0u8; UmdAllocPrivate::SIZE];
        bad.checksum = 0;
        bad.encode(&mut buf).unwrap();
        bad.checksum = nv_win_abi::umd_submit::checksum_of(&buf[..UmdAllocPrivate::SIZE - 4]);
        assert_eq!(
            v.validate_alloc(&bad),
            Err(SubmitAbiError::BadDims),
            "dims {w}x{h}x{d}"
        );
    }

    let mut bad = good;
    bad.mip_levels = 0;
    let mut buf = [0u8; UmdAllocPrivate::SIZE];
    bad.checksum = 0;
    bad.encode(&mut buf).unwrap();
    bad.checksum = nv_win_abi::umd_submit::checksum_of(&buf[..UmdAllocPrivate::SIZE - 4]);
    assert_eq!(v.validate_alloc(&bad), Err(SubmitAbiError::BadMips));

    let mut bad = good;
    bad.mip_levels = 17;
    let mut buf = [0u8; UmdAllocPrivate::SIZE];
    bad.checksum = 0;
    bad.encode(&mut buf).unwrap();
    bad.checksum = nv_win_abi::umd_submit::checksum_of(&buf[..UmdAllocPrivate::SIZE - 4]);
    assert_eq!(v.validate_alloc(&bad), Err(SubmitAbiError::BadMips));

    let mut bad = good;
    bad.format = 29;
    let mut buf = [0u8; UmdAllocPrivate::SIZE];
    bad.checksum = 0;
    bad.encode(&mut buf).unwrap();
    bad.checksum = nv_win_abi::umd_submit::checksum_of(&buf[..UmdAllocPrivate::SIZE - 4]);
    assert_eq!(v.validate_alloc(&bad), Err(SubmitAbiError::BadFormat));

    let mut bad = good;
    bad.bind_flags = 0x80;
    let mut buf = [0u8; UmdAllocPrivate::SIZE];
    bad.checksum = 0;
    bad.encode(&mut buf).unwrap();
    bad.checksum = nv_win_abi::umd_submit::checksum_of(&buf[..UmdAllocPrivate::SIZE - 4]);
    assert_eq!(v.validate_alloc(&bad), Err(SubmitAbiError::BadBindFlags));

    let mut bad = good;
    bad.tiling = 3;
    let mut buf = [0u8; UmdAllocPrivate::SIZE];
    bad.checksum = 0;
    bad.encode(&mut buf).unwrap();
    bad.checksum = nv_win_abi::umd_submit::checksum_of(&buf[..UmdAllocPrivate::SIZE - 4]);
    assert_eq!(v.validate_alloc(&bad), Err(SubmitAbiError::BadTiling));

    // Render-target binding with an UNKNOWN format fails closed.
    let rt_unknown = UmdAllocPrivate::build(UmdAllocParams {
        width: 16,
        height: 16,
        depth: 1,
        mip_levels: 1,
        format: FORMAT_UNKNOWN,
        bind_flags: BIND_RENDER_TARGET,
        tiling: TILING_LINEAR,
        size_bytes: 1024,
    })
    .unwrap();
    assert_eq!(
        v.validate_alloc(&rt_unknown),
        Err(SubmitAbiError::RenderTargetNeedsColorBind)
    );

    // A shader-resource surface in the other color format is accepted.
    let other = UmdAllocPrivate::build(UmdAllocParams {
        width: 16,
        height: 16,
        depth: 1,
        mip_levels: 1,
        format: FORMAT_R8G8B8A8_UNORM,
        bind_flags: BIND_SHADER_RESOURCE,
        tiling: TILING_LINEAR,
        size_bytes: 1024,
    })
    .unwrap();
    assert_eq!(v.validate_alloc(&other), Ok(()));
}

#[test]
fn caps_rejections_are_fail_closed() {
    let good = UmdCapsBlob::reference();

    let mut bad = good;
    bad.magic = 0;
    assert_eq!(validate_caps(&bad), Err(SubmitAbiError::BadMagic));

    let mut bad = good;
    bad.struct_size = 0x10;
    assert_eq!(validate_caps(&bad), Err(SubmitAbiError::BadCapsSize));

    let mut bad = good;
    bad.checksum ^= 0xff;
    assert_eq!(validate_caps(&bad), Err(SubmitAbiError::BadChecksum));

    let mut bad = good;
    bad.max_cmd_bytes = 3;
    let mut buf = [0u8; UmdCapsBlob::SIZE];
    bad.checksum = 0;
    bad.encode(&mut buf).unwrap();
    bad.checksum = nv_win_abi::umd_submit::checksum_of(&buf[..UmdCapsBlob::SIZE - 4]);
    assert_eq!(validate_caps(&bad), Err(SubmitAbiError::CapsTooSmall));

    let mut bad = good;
    bad.max_allocs = 17;
    let mut buf = [0u8; UmdCapsBlob::SIZE];
    bad.checksum = 0;
    bad.encode(&mut buf).unwrap();
    bad.checksum = nv_win_abi::umd_submit::checksum_of(&buf[..UmdCapsBlob::SIZE - 4]);
    assert_eq!(validate_caps(&bad), Err(SubmitAbiError::CapsTooLarge));

    assert!(SubmitValidator::new(&good).is_ok());
    let mut bad = good;
    bad.max_patches = 0;
    let mut buf = [0u8; UmdCapsBlob::SIZE];
    bad.checksum = 0;
    bad.encode(&mut buf).unwrap();
    bad.checksum = nv_win_abi::umd_submit::checksum_of(&buf[..UmdCapsBlob::SIZE - 4]);
    assert!(SubmitValidator::new(&bad).is_err());
}

#[test]
fn submit_header_rejections_are_fail_closed() {
    let mut v = registered();
    let (good, allocs, patches) = reference_submit(1);

    let mut bad = good;
    bad.magic = 0;
    assert_eq!(
        v.validate_submit(&bad, &allocs, &patches),
        Err(SubmitAbiError::BadMagic)
    );

    let mut bad = good;
    bad.reserved = 1;
    // Re-stamp so the failure is the reserved check, not the checksum.
    let mut buf = [0u8; UmdSubmitDesc::SIZE];
    bad.checksum = 0;
    bad.encode(&mut buf).unwrap();
    bad.checksum = nv_win_abi::umd_submit::checksum_of(&buf[..UmdSubmitDesc::SIZE - 4]);
    assert_eq!(
        v.validate_submit(&bad, &allocs, &patches),
        Err(SubmitAbiError::ReservedNonZero)
    );

    let mut bad = good;
    bad.flags = 2;
    let mut buf = [0u8; UmdSubmitDesc::SIZE];
    bad.checksum = 0;
    bad.encode(&mut buf).unwrap();
    bad.checksum = nv_win_abi::umd_submit::checksum_of(&buf[..UmdSubmitDesc::SIZE - 4]);
    assert_eq!(
        v.validate_submit(&bad, &allocs, &patches),
        Err(SubmitAbiError::BadPresentFlag)
    );

    // Present flag 1 is accepted on its own merits.
    let present = UmdSubmitDesc::build(0x1_0000_1000, 64, 1, 2, 1, 1);
    assert_eq!(v.validate_submit(&present, &allocs, &patches), Ok(()));

    let mut v2 = registered();
    let (zero, _, _) = reference_submit(0);
    let _ = zero;
    let zero_fence = UmdSubmitDesc::build(0x1_0000_1000, 64, 0, 2, 1, 0);
    assert_eq!(
        v2.validate_submit(&zero_fence, &allocs, &patches),
        Err(SubmitAbiError::FenceNotMonotonic)
    );

    let (ok1, _, _) = reference_submit(5);
    v2.validate_submit(&ok1, &allocs, &patches).unwrap();
    let (replay, _, _) = reference_submit(5);
    assert_eq!(
        v2.validate_submit(&replay, &allocs, &patches),
        Err(SubmitAbiError::FenceNotMonotonic)
    );
    let (older, _, _) = reference_submit(4);
    assert_eq!(
        v2.validate_submit(&older, &allocs, &patches),
        Err(SubmitAbiError::FenceNotMonotonic)
    );
    // A failed submit never advances the fence.
    assert_eq!(v2.last_fence(), Some(5));

    // Command-buffer shape failures.
    for (va, len, expect) in [
        (0x1_0000_1000, 0, SubmitAbiError::ZeroCmdLength),
        (
            0x1_0000_1000,
            4 * 1024 * 1024 + 4,
            SubmitAbiError::CmdTooLarge,
        ),
        (0x1_0000_1000, 65, SubmitAbiError::CmdNotDwordMultiple),
        (0, 64, SubmitAbiError::CmdVaZero),
        (0x1_0000_1001, 64, SubmitAbiError::CmdVaUnaligned),
    ] {
        let bad = UmdSubmitDesc::build(va, len, 9, 2, 1, 0);
        assert_eq!(v.validate_submit(&bad, &allocs, &patches), Err(expect));
    }
    let _ = good;
}

#[test]
fn submit_list_rejections_are_fail_closed() {
    let mut v = registered();
    let (desc, allocs, patches) = reference_submit(10);

    // Unknown handle.
    let unknown = [
        UmdAllocHandle {
            handle: 11,
            flags: 0,
        },
        UmdAllocHandle {
            handle: 99,
            flags: 0,
        },
    ];
    assert_eq!(
        v.validate_submit(&desc, &unknown, &patches),
        Err(SubmitAbiError::UnknownAllocHandle)
    );

    // Zero handle and reserved handle-flag bits.
    let zero = [
        UmdAllocHandle {
            handle: 0,
            flags: 0,
        },
        UmdAllocHandle {
            handle: 22,
            flags: 0,
        },
    ];
    assert_eq!(
        v.validate_submit(&desc, &zero, &patches),
        Err(SubmitAbiError::ZeroHandle)
    );
    let badflags = [
        UmdAllocHandle {
            handle: 11,
            flags: 2,
        },
        UmdAllocHandle {
            handle: 22,
            flags: 0,
        },
    ];
    assert_eq!(
        v.validate_submit(&desc, &badflags, &patches),
        Err(SubmitAbiError::BadHandleFlags)
    );

    // Count mismatches against the header.
    assert_eq!(
        v.validate_submit(&desc, &allocs[..1], &patches),
        Err(SubmitAbiError::CountMismatch)
    );
    assert_eq!(
        v.validate_submit(&desc, &allocs, &[]),
        Err(SubmitAbiError::CountMismatch)
    );

    // Patch failures: slot OOB, unaligned offset, write past cmd_len.
    let bad_slot = [UmdPatchEntry {
        patch_offset: 16,
        alloc_slot: 2,
    }];
    assert_eq!(
        v.validate_submit(&desc, &allocs, &bad_slot),
        Err(SubmitAbiError::PatchSlotOutOfRange)
    );
    let unaligned = [UmdPatchEntry {
        patch_offset: 17,
        alloc_slot: 0,
    }];
    assert_eq!(
        v.validate_submit(&desc, &allocs, &unaligned),
        Err(SubmitAbiError::PatchUnaligned)
    );
    let past_end = [UmdPatchEntry {
        patch_offset: 60,
        alloc_slot: 0,
    }];
    assert_eq!(
        v.validate_submit(&desc, &allocs, &past_end),
        Err(SubmitAbiError::PatchOutOfRange)
    );
    // Offset 56 + 8-byte patch == cmd_len 64 is exactly in range.
    let edge = [UmdPatchEntry {
        patch_offset: 56,
        alloc_slot: 0,
    }];
    let (edge_desc, _, _) = reference_submit(11);
    assert_eq!(v.validate_submit(&edge_desc, &allocs, &edge), Ok(()));

    // Registration errors.
    assert_eq!(v.register_alloc(0), Err(SubmitAbiError::ZeroHandle));
    assert_eq!(v.register_alloc(11), Ok(())); // idempotent duplicate
}

#[test]
fn byte_entry_points_reject_truncation() {
    let v = registered();
    let dev = UmdDevicePrivate::build(1, ENGINE_TYPE_3D, 0);
    let mut buf = [0u8; UmdDevicePrivate::SIZE];
    dev.encode(&mut buf).unwrap();
    assert_eq!(validate_device_bytes(&v, &buf), Ok(()));
    assert_eq!(
        validate_device_bytes(&v, &buf[..8]),
        Err(SubmitAbiError::BadLength)
    );
    assert_eq!(
        validate_device_bytes(&v, &[]),
        Err(SubmitAbiError::BadLength)
    );

    let alloc = reference_alloc();
    let mut abuf = [0u8; UmdAllocPrivate::SIZE];
    alloc.encode(&mut abuf).unwrap();
    assert_eq!(validate_alloc_bytes(&v, &abuf), Ok(()));
    assert_eq!(
        validate_alloc_bytes(&v, &abuf[..16]),
        Err(SubmitAbiError::BadLength)
    );

    // Trailing-list length mismatches fail closed before any decode.
    let mut v = registered();
    let (desc, allocs, patches) = reference_submit(20);
    let mut hbuf = [0u8; UmdSubmitDesc::SIZE];
    desc.encode(&mut hbuf).unwrap();
    let mut alist = [0u8; 16];
    for (i, a) in allocs.iter().enumerate() {
        let mut tmp = [0u8; 8];
        a.encode(&mut tmp).unwrap();
        alist[i * 8..i * 8 + 8].copy_from_slice(&tmp);
    }
    let mut plist = [0u8; 8];
    {
        let mut tmp = [0u8; 8];
        patches[0].encode(&mut tmp).unwrap();
        plist.copy_from_slice(&tmp);
    }
    assert_eq!(validate_submit_bytes(&mut v, &hbuf, &alist, &plist), Ok(()));
    assert_eq!(
        validate_submit_bytes(&mut v, &hbuf[..10], &alist, &plist),
        Err(SubmitAbiError::BadLength)
    );
    assert_eq!(
        validate_submit_bytes(&mut v, &hbuf, &alist[..8], &plist),
        Err(SubmitAbiError::CountMismatch)
    );
    assert_eq!(
        validate_submit_bytes(&mut v, &hbuf, &alist, &[]),
        Err(SubmitAbiError::CountMismatch)
    );
}

/// Tiny deterministic xorshift64 (fixed seeds; no external crates).
struct XorShift(u64);

impl XorShift {
    fn new(seed: u64) -> Self {
        Self(seed | 1)
    }
    fn next(&mut self) -> u64 {
        let mut x = self.0;
        x ^= x << 13;
        x ^= x >> 7;
        x ^= x << 17;
        self.0 = x;
        x
    }
    fn byte(&mut self) -> u8 {
        (self.next() >> 32) as u8
    }
}

#[test]
fn fuzz_bytes_never_panic() {
    let v = registered();
    let mut rng = XorShift::new(0x5eed_0001);
    // Arbitrary lengths around every header size plus a wider sweep.
    for i in 0..6000 {
        let len = (rng.next() % 80) as usize;
        let mut buf = [0u8; 80];
        for b in buf.iter_mut().take(len) {
            *b = rng.byte();
        }
        let _ = validate_device_bytes(&v, &buf[..len]);
        let _ = validate_alloc_bytes(&v, &buf[..len]);
        let _ = UmdCapsBlob::decode(&buf[..len.min(UmdCapsBlob::SIZE)]);
        let _ = i;
    }

    // Structured submit fuzz: random header bytes with trailing lists
    // sized both correctly and incorrectly must never panic.
    let mut v = registered();
    let mut rng = XorShift::new(0x5eed_0002);
    for _ in 0..6000 {
        let mut hbuf = [0u8; UmdSubmitDesc::SIZE];
        for b in hbuf.iter_mut() {
            *b = rng.byte();
        }
        let header_ok = UmdSubmitDesc::decode(&hbuf).is_ok();
        let (an, pn) = if header_ok {
            let d = UmdSubmitDesc::decode(&hbuf).unwrap();
            // Clamp wild counts so the test stays bounded; the validator
            // must still reject the mismatch fail-closed.
            (
                (d.alloc_count as usize).min(20),
                (d.patch_count as usize).min(36),
            )
        } else {
            ((rng.next() % 20) as usize, (rng.next() % 36) as usize)
        };
        let mut alist = [0u8; 20 * 8];
        let mut plist = [0u8; 36 * 8];
        for b in alist.iter_mut().take(an * 8) {
            *b = rng.byte();
        }
        for b in plist.iter_mut().take(pn * 8) {
            *b = rng.byte();
        }
        let _ = validate_submit_bytes(&mut v, &hbuf, &alist[..an * 8], &plist[..pn * 8]);
        // Fence state must survive hostile input: a valid submit still works.
        let _ = v.last_fence();
    }
    let (desc, allocs, patches) = reference_submit(0x7fff_fff0);
    assert_eq!(v.validate_submit(&desc, &allocs, &patches), Ok(()));
}

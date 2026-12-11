//! Tests for `mst_topology_model` (`[A]` hand-built vectors, no VM/H).
use super::super::dp_link_model::LinkRate;
use super::*;

fn rad_of(nibs: &[u8]) -> Rad {
    let mut r = Rad::direct();
    r.len = nibs.len();
    let mut i = 0;
    while i < nibs.len() && i < MAX_RAD_NIBBLES {
        r.nibbles[i] = nibs[i];
        i += 1;
    }
    r
}

#[test]
fn rad_round_trip() {
    let cases: [&[u8]; 4] = [&[1], &[2, 5], &[7, 0, 3], &[15, 15, 15, 1, 2, 3, 4]];
    let mut c = 0;
    while c < cases.len() {
        let r = rad_of(cases[c]);
        let mut buf = [0u8; 8];
        let n = encode_rad(&r, &mut buf).unwrap();
        let (back, m) = decode_rad(&buf[..n]).unwrap();
        assert_eq!((back, m), (r, n));
        c += 1;
    }
    assert_eq!(decode_rad(&[]), Err(SbError::Truncated));
    let mut bad = [0u8; 8];
    bad[0] = (MAX_RAD_NIBBLES + 1) as u8;
    assert_eq!(decode_rad(&bad), Err(SbError::BadRad));
    assert_eq!(encode_rad(&rad_of(&[16]), &mut bad), Err(SbError::BadRad));
}

#[test]
fn framing_round_trip_and_crc() {
    let body = [0x11u8, 0x22, 0x33, 0x44];
    let pkt = pack_message(SbRequest::EnumPathResources, &body).unwrap();
    let (req, start, len) = unpack_message(&pkt).unwrap();
    assert_eq!((req, start, len), (SbRequest::EnumPathResources, 4, 4));
    // Corrupt one body byte: CRC must fail, never panic.
    let mut bad = pkt;
    bad.bytes[5] ^= 0xff;
    assert_eq!(unpack_message(&bad), Err(SbError::BadCrc));
    // Corrupt the header CRC nibble.
    let mut badh = pkt;
    badh.bytes[2] ^= 0x0f;
    assert_eq!(unpack_message(&badh), Err(SbError::BadCrc));
    assert!(pack_message(SbRequest::LinkAddress, &[0u8; 65]).is_err());
}

#[test]
fn message_bodies_round_trip() {
    let port = SbPort {
        port_number: 3,
        peer_mst_capable: true,
        ddps: false,
        guid: [1, 2, 3, 4, 5, 6, 7, 8],
    };
    let mut buf = [0u8; 16];
    assert_eq!(encode_sb_port(&port, &mut buf), Ok(11));
    assert_eq!(decode_sb_port(&buf[..11]).unwrap(), port);
    assert!(decode_sb_port(&buf[..5]).is_err());
    let pr = PathResources {
        full_pbn: 640,
        avail_pbn: 512,
    };
    let mut pb = [0u8; 4];
    assert_eq!(encode_path_resources(&pr, &mut pb), Ok(4));
    assert_eq!(decode_path_resources(&pb).unwrap(), pr);
    let ap = AllocatePayloadReq {
        port: 2,
        vcpi: 5,
        pbn: 300,
    };
    let mut ab = [0u8; 4];
    assert_eq!(encode_allocate_payload(&ap, &mut ab), Ok(4));
    assert_eq!(decode_allocate_payload(&ab).unwrap(), ap);
    assert!(decode_allocate_payload(&[1, 0, 0, 0]).is_err());
    let cs = ConnStatusNotify {
        guid: [9u8; 8],
        port: 1,
        connected: true,
        legacy: false,
    };
    let mut cb = [0u8; 10];
    assert_eq!(encode_conn_status(&cs, &mut cb), Ok(10));
    assert_eq!(decode_conn_status(&cb).unwrap(), cs);
    assert!(decode_conn_status(&cb[..9]).is_err());
}

#[test]
fn vcpi_alloc_free_compact() {
    let mut t = VcpiTable::new();
    let a = t.allocate(1, 10).unwrap();
    assert_eq!((a.start, a.len), (1, 10));
    let b = t.allocate(2, 5).unwrap();
    assert_eq!((b.start, b.len), (11, 5));
    // Free the first: the hole is reused (compaction by reuse).
    t.free(a.vcpi).unwrap();
    let c = t.allocate(3, 8).unwrap();
    assert_eq!((c.start, c.len), (1, 8));
    assert_eq!(t.used_slots(), 13);
    // Oversize and overflow fail closed.
    assert_eq!(t.allocate(4, 64), Err(MstError::SlotsExhausted));
    assert_eq!(t.allocate(4, 0), Err(MstError::SlotsExhausted));
    assert_eq!(t.free(99), Err(MstError::UnknownVcpi));
}

#[test]
fn vcpi_exhaustion() {
    let mut t = VcpiTable::new();
    // Fill all 63 slots with one stream, then fail the next.
    t.allocate(1, 63).unwrap();
    assert_eq!(t.allocate(2, 1), Err(MstError::SlotsExhausted));
    // Too many streams also fails even with free slots.
    let mut t2 = VcpiTable::new();
    let mut k = 0u8;
    while k < MAX_VCPI_ALLOCS as u8 {
        t2.allocate(k, 1).unwrap();
        k += 1;
    }
    assert_eq!(t2.allocate(9, 1), Err(MstError::TooManyStreams));
}

#[test]
fn pbn_math_spot_checks() {
    // 1080p60 over HBR2 x4 fits in a handful of slots (< 63).
    let pbn = stream_pbn(148_500, 24, LinkRate::Hbr2, 4, false);
    assert!((1..=63).contains(&pbn));
    // 4K60 needs substantially more than 1080p60 on the same link.
    let pbn4k = stream_pbn(594_000, 24, LinkRate::Hbr2, 4, false);
    assert!(pbn4k > pbn && pbn4k <= 63);
    // FEC costs a little extra (UNVERIFIED factor, monotonic property).
    let pbn_fec = stream_pbn(148_500, 24, LinkRate::Hbr2, 4, true);
    assert!(pbn_fec >= pbn);
    // Zero-lane links have no payload.
    assert_eq!(stream_pbn(148_500, 24, LinkRate::Hbr2, 0, false), u64::MAX);
}

#[test]
fn route_four_heads_sst() {
    let eps = [
        Endpoint {
            id: 0,
            rad: Rad::direct(),
            sor: 0,
            present: true,
        },
        Endpoint {
            id: 1,
            rad: Rad::direct(),
            sor: 1,
            present: true,
        },
        Endpoint {
            id: 2,
            rad: Rad::direct(),
            sor: 2,
            present: true,
        },
        Endpoint {
            id: 3,
            rad: Rad::direct(),
            sor: 3,
            present: true,
        },
    ];
    let reqs = [
        HeadRequest {
            head: 0,
            endpoint: 0,
            pixel_clock_khz: 148_500,
            bpp: 24,
        },
        HeadRequest {
            head: 1,
            endpoint: 1,
            pixel_clock_khz: 148_500,
            bpp: 24,
        },
        HeadRequest {
            head: 2,
            endpoint: 2,
            pixel_clock_khz: 74_250,
            bpp: 24,
        },
        HeadRequest {
            head: 3,
            endpoint: 3,
            pixel_clock_khz: 74_250,
            bpp: 24,
        },
    ];
    let mut t = VcpiTable::new();
    let plan = plan_routes(&reqs, &eps, &mut t, LinkRate::Hbr2, 4, false).unwrap();
    assert_eq!(plan.len, 4);
    // Distinct SORs, non-overlapping slots.
    let mut mask = [false; 64];
    let mut i = 0;
    while i < plan.len {
        let r = plan.routes[i].unwrap();
        let mut k = 0;
        while k < r.slot_len {
            let idx = r.slot_start + k;
            assert!((1..=63).contains(&idx));
            assert!(!mask[idx as usize]);
            mask[idx as usize] = true;
            k += 1;
        }
        i += 1;
    }
}

#[test]
fn mst_two_streams_share_branch_sor() {
    // Two MST leaves behind one branch port share the branch SOR? No:
    // single-owner SOR per head means distinct SORs; same-SOR streams
    // conflict. Two leaves with distinct SORs get distinct VCPI slots.
    let eps = [
        Endpoint {
            id: 0,
            rad: rad_of(&[1]),
            sor: 0,
            present: true,
        },
        Endpoint {
            id: 1,
            rad: rad_of(&[2]),
            sor: 1,
            present: true,
        },
    ];
    let reqs = [
        HeadRequest {
            head: 0,
            endpoint: 0,
            pixel_clock_khz: 148_500,
            bpp: 24,
        },
        HeadRequest {
            head: 1,
            endpoint: 1,
            pixel_clock_khz: 148_500,
            bpp: 24,
        },
    ];
    let mut t = VcpiTable::new();
    let plan = plan_routes(&reqs, &eps, &mut t, LinkRate::Hbr2, 4, false).unwrap();
    assert_eq!(plan.len, 2);
    let a = plan.routes[0].unwrap();
    let b = plan.routes[1].unwrap();
    assert!(a.vcpi != b.vcpi);
    // Same SOR twice is a conflict.
    let eps2 = [
        Endpoint {
            id: 0,
            rad: rad_of(&[1]),
            sor: 0,
            present: true,
        },
        Endpoint {
            id: 1,
            rad: rad_of(&[2]),
            sor: 0,
            present: true,
        },
    ];
    let mut t2 = VcpiTable::new();
    assert_eq!(
        plan_routes(&reqs, &eps2, &mut t2, LinkRate::Hbr2, 4, false),
        Err(MstError::SorConflict)
    );
    // Fifth head rejected; unknown endpoint rejected.
    let mut reqs5 = [reqs[0]; 5];
    reqs5[4] = HeadRequest {
        head: 4,
        endpoint: 0,
        pixel_clock_khz: 148_500,
        bpp: 24,
    };
    let mut t3 = VcpiTable::new();
    assert_eq!(
        plan_routes(&reqs5, &eps, &mut t3, LinkRate::Hbr2, 4, false),
        Err(MstError::TooManyHeads)
    );
    let bad = [HeadRequest {
        head: 0,
        endpoint: 9,
        pixel_clock_khz: 148_500,
        bpp: 24,
    }];
    let mut t4 = VcpiTable::new();
    assert_eq!(
        plan_routes(&bad, &eps, &mut t4, LinkRate::Hbr2, 4, false),
        Err(MstError::UnknownEndpoint)
    );
}

#[test]
fn branch_unplug_frees_everything() {
    let eps = [
        Endpoint {
            id: 0,
            rad: rad_of(&[1]),
            sor: 0,
            present: true,
        },
        Endpoint {
            id: 1,
            rad: rad_of(&[2]),
            sor: 1,
            present: true,
        },
    ];
    let reqs = [
        HeadRequest {
            head: 0,
            endpoint: 0,
            pixel_clock_khz: 148_500,
            bpp: 24,
        },
        HeadRequest {
            head: 1,
            endpoint: 1,
            pixel_clock_khz: 74_250,
            bpp: 24,
        },
    ];
    let mut t = VcpiTable::new();
    let before = t.used_slots();
    let _ = plan_routes(&reqs, &eps, &mut t, LinkRate::Hbr2, 4, false).unwrap();
    assert!(t.used_slots() > before);
    // Hot-unplug of endpoint 0 frees its slots; endpoint 1 keeps its own.
    let mut freed = [0u8; 8];
    let n = release_endpoint(&mut t, 0, &mut freed);
    assert_eq!(n, 1);
    let mut freed2 = [0u8; 8];
    let m = release_endpoint(&mut t, 9, &mut freed2);
    assert_eq!(m, 0);
    // Freed slots are reusable for a fresh stream.
    let a = t.allocate(2, 10).unwrap();
    assert_eq!(a.start, 1);
}

#[test]
fn determinism_byte_identical() {
    let eps = [
        Endpoint {
            id: 0,
            rad: rad_of(&[1]),
            sor: 0,
            present: true,
        },
        Endpoint {
            id: 1,
            rad: rad_of(&[2]),
            sor: 1,
            present: true,
        },
    ];
    let reqs = [
        HeadRequest {
            head: 0,
            endpoint: 0,
            pixel_clock_khz: 148_500,
            bpp: 24,
        },
        HeadRequest {
            head: 1,
            endpoint: 1,
            pixel_clock_khz: 74_250,
            bpp: 24,
        },
    ];
    let mut t1 = VcpiTable::new();
    let mut t2 = VcpiTable::new();
    let p1 = plan_routes(&reqs, &eps, &mut t1, LinkRate::Hbr2, 4, false).unwrap();
    let p2 = plan_routes(&reqs, &eps, &mut t2, LinkRate::Hbr2, 4, false).unwrap();
    assert_eq!(p1, p2);
    let mut e1 = [0u8; 128];
    let mut e2 = [0u8; 128];
    let n1 = encode_plan(&p1, &mut e1);
    let n2 = encode_plan(&p2, &mut e2);
    assert_eq!(n1, n2);
    assert_eq!(&e1[..n1], &e2[..n2]);
}

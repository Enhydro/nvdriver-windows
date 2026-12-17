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
    // Two MST leaves behind one branch port do not share the branch SOR:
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

fn lcg_nibbles(seed: u8, n: usize) -> Rad {
    let mut r = Rad::direct();
    r.len = n;
    let mut s = seed;
    let mut i = 0;
    while i < n && i < MAX_RAD_NIBBLES {
        s = s.wrapping_mul(31).wrapping_add(17);
        r.nibbles[i] = (s >> 4) & 0x0f;
        i += 1;
    }
    r
}

#[test]
fn request_code_table_round_trip() {
    // [A] All ten model request codes are sequential 1..=10 and
    // round-trip; codes outside the table are unknown.
    let all = [
        SbRequest::LinkAddress,
        SbRequest::EnumPathResources,
        SbRequest::AllocatePayload,
        SbRequest::QueryPayload,
        SbRequest::ClearPayloadTable,
        SbRequest::ConnStatusNotify,
        SbRequest::RemoteDpcdRead,
        SbRequest::RemoteDpcdWrite,
        SbRequest::PowerUpPhy,
        SbRequest::PowerDownPhy,
    ];
    let mut i = 0;
    while i < all.len() {
        assert_eq!(all[i].code(), (i + 1) as u8);
        assert_eq!(SbRequest::from_code(all[i].code()), Some(all[i]));
        i += 1;
    }
    for bad in [0u8, 0x0b, 0x40, 0xff] {
        assert_eq!(SbRequest::from_code(bad), None);
    }
}

#[test]
fn rad_property_round_trip_and_truncation() {
    // [A] Every RAD length 0..=7 round-trips (deterministic nibble
    // sweep); a short output buffer or truncated input fails with
    // its own class; odd lengths zero-pad the low nibble.
    let mut n = 0usize;
    while n <= MAX_RAD_NIBBLES {
        let r = lcg_nibbles(0x5a, n);
        let mut buf = [0u8; 8];
        let used = encode_rad(&r, &mut buf).unwrap();
        assert_eq!(used, 1 + n.div_ceil(2));
        if n % 2 == 1 {
            assert_eq!(buf[used - 1] & 0x0f, 0, "pad nibble for n={n}");
        }
        let (back, consumed) = decode_rad(&buf[..used]).unwrap();
        assert_eq!((back, consumed), (r, used));
        // One byte short of the encoded form is truncated.
        if used > 1 {
            assert_eq!(decode_rad(&buf[..used - 1]), Err(SbError::Truncated));
        }
        // Output buffer one byte too small is BadLength.
        assert_eq!(
            encode_rad(&r, &mut buf[..used - 1]),
            Err(SbError::BadLength)
        );
        n += 1;
    }
    // Direct (empty) RAD encodes to the bare count byte.
    let mut one = [0u8; 1];
    assert_eq!(encode_rad(&Rad::direct(), &mut one), Ok(1));
    assert_eq!(one[0], 0);
}

#[test]
fn crc_properties() {
    // [A] CRC-8/SMBUS check value for "123456789" is 0xF4; appending
    // the CRC to a message folds back to zero residue; CRC-4 stays
    // in its nibble and is zero on empty input.
    assert_eq!(crc8_smbus(b"123456789"), 0xf4);
    assert_eq!(crc8_smbus(&[]), 0);
    assert_eq!(crc4_itu(&[]), 0);
    let cases: [&[u8]; 4] = [
        b"a",
        b"hello",
        &[0xff, 0x00, 0x7f],
        &[1, 2, 3, 4, 5, 6, 7, 8, 9, 10],
    ];
    let mut ci = 0;
    while ci < cases.len() {
        let data = cases[ci];
        let c8 = crc8_smbus(data);
        let mut extended = [0u8; 16];
        extended[..data.len()].copy_from_slice(data);
        extended[data.len()] = c8;
        assert_eq!(crc8_smbus(&extended[..data.len() + 1]), 0, "case {ci}");
        assert!(crc4_itu(data) < 16);
        ci += 1;
    }
}

#[test]
fn pack_unpack_boundaries() {
    // [A] Empty and maximum bodies round-trip for every request;
    // length-field tampering is BadLength, header tampering BadCrc,
    // and an unknown request code (CRC repaired) is UnknownRequest.
    let all = [
        SbRequest::LinkAddress,
        SbRequest::EnumPathResources,
        SbRequest::AllocatePayload,
        SbRequest::QueryPayload,
        SbRequest::ClearPayloadTable,
        SbRequest::ConnStatusNotify,
        SbRequest::RemoteDpcdRead,
        SbRequest::RemoteDpcdWrite,
        SbRequest::PowerUpPhy,
        SbRequest::PowerDownPhy,
    ];
    let mut i = 0;
    while i < all.len() {
        let pkt = pack_message(all[i], &[]).unwrap();
        assert_eq!(pkt.len, 5);
        assert_eq!(unpack_message(&pkt), Ok((all[i], 4, 0)));
        i += 1;
    }
    let big = [0xabu8; MAX_SB_BODY];
    let pkt = pack_message(SbRequest::AllocatePayload, &big).unwrap();
    assert_eq!(pkt.len, 4 + MAX_SB_BODY + 1);
    assert_eq!(
        unpack_message(&pkt),
        Ok((SbRequest::AllocatePayload, 4, MAX_SB_BODY))
    );
    // Length-field tampering (declared vs actual) is BadLength.
    let mut short = pkt;
    short.len -= 1;
    assert_eq!(unpack_message(&short), Err(SbError::BadLength));
    let mut tiny = pkt;
    tiny.len = 4;
    assert_eq!(unpack_message(&tiny), Err(SbError::BadLength));
    // Header byte tamper breaks the header CRC.
    let mut badh = pkt;
    badh.bytes[0] ^= 0x01;
    assert_eq!(unpack_message(&badh), Err(SbError::BadCrc));
    // Unknown request code with the body CRC repaired.
    let mut unk = pack_message(SbRequest::LinkAddress, &[1, 2, 3]).unwrap();
    unk.bytes[3] = 0x7f;
    let end = 4 + 3;
    unk.bytes[end] = crc8_smbus(&unk.bytes[3..end]);
    assert_eq!(unpack_message(&unk), Err(SbError::UnknownRequest));
}

#[test]
fn codec_truncation_boundaries() {
    // [A] Every decoder fails Truncated below its exact size and
    // every encoder fails BadLength into a short buffer; flag bits
    // outside the defined masks are ignored on decode.
    let port = SbPort {
        port_number: 0xff,
        peer_mst_capable: true,
        ddps: true,
        guid: [9u8; 8],
    };
    let mut pb = [0u8; 16];
    assert_eq!(
        encode_sb_port(&port, &mut pb[..10]),
        Err(SbError::BadLength)
    );
    assert_eq!(encode_sb_port(&port, &mut pb), Ok(11));
    let mut len = 0usize;
    while len < 11 {
        assert_eq!(decode_sb_port(&pb[..len]), Err(SbError::Truncated));
        len += 1;
    }
    let mut dirty_flags = pb;
    dirty_flags[1] = 0xff;
    let decoded = decode_sb_port(&dirty_flags[..11]).unwrap();
    assert!(decoded.peer_mst_capable && decoded.ddps);
    let pr = PathResources {
        full_pbn: 0xffff,
        avail_pbn: 0,
    };
    let mut b4 = [0u8; 4];
    assert_eq!(
        encode_path_resources(&pr, &mut b4[..3]),
        Err(SbError::BadLength)
    );
    assert_eq!(encode_path_resources(&pr, &mut b4), Ok(4));
    assert_eq!(decode_path_resources(&b4[..3]), Err(SbError::Truncated));
    assert_eq!(decode_path_resources(&b4).unwrap(), pr);
    let ap = AllocatePayloadReq {
        port: 2,
        vcpi: 0,
        pbn: 1,
    };
    assert_eq!(
        encode_allocate_payload(&ap, &mut b4),
        Err(SbError::BadLength)
    );
    assert_eq!(decode_allocate_payload(&b4[..3]), Err(SbError::Truncated));
    let cs = ConnStatusNotify {
        guid: [3u8; 8],
        port: 7,
        connected: false,
        legacy: true,
    };
    let mut b10 = [0u8; 10];
    assert_eq!(
        encode_conn_status(&cs, &mut b10[..9]),
        Err(SbError::BadLength)
    );
    assert_eq!(decode_conn_status(&b10[..9]), Err(SbError::Truncated));
    assert_eq!(encode_conn_status(&cs, &mut b10), Ok(10));
    assert_eq!(decode_conn_status(&b10).unwrap(), cs);
    // Undefined flag bits in the notify byte are ignored.
    let mut dirty = b10;
    dirty[9] |= 0xfc;
    assert_eq!(decode_conn_status(&dirty).unwrap(), cs);
}

#[test]
fn stream_pbn_exact_and_monotonic() {
    // [A] PBN = ceil(need*64/avail): 1080p60 on HBR2x4 is exactly 14,
    // 4K60 exactly 53; a zero-need stream floors to 1; PBN never
    // decreases as pixel clock grows.
    assert_eq!(stream_pbn(148_500, 24, LinkRate::Hbr2, 4, false), 14);
    assert_eq!(stream_pbn(594_000, 24, LinkRate::Hbr2, 4, false), 53);
    assert_eq!(stream_pbn(1, 1, LinkRate::Rbr, 1, false), 1);
    assert_eq!(stream_pbn(0, 24, LinkRate::Hbr2, 4, false), 1);
    let mut prev = 0u64;
    let mut pclk = 0u32;
    while pclk <= 594_000 {
        let pbn = stream_pbn(pclk, 24, LinkRate::Hbr2, 4, false);
        assert!(pbn >= prev, "pclk {pclk}: {pbn} < {prev}");
        prev = pbn;
        pclk += 74_250;
    }
}

#[test]
fn vcpi_allocator_boundaries() {
    // [A] Error ordering (bad PBN before stream-count), VCPI ids are
    // monotonic and never reused after free, double-free fails, and
    // first-fit skips holes that are too small.
    let mut t = VcpiTable::new();
    let a = t.allocate(1, 10).unwrap();
    let b = t.allocate(1, 10).unwrap();
    assert_eq!((a.vcpi, b.vcpi), (1, 2));
    t.free(a.vcpi).unwrap();
    assert_eq!(t.free(a.vcpi), Err(MstError::UnknownVcpi));
    assert_eq!(t.free(0), Err(MstError::UnknownVcpi));
    // Hole of 10 at slot 1..11 cannot fit 15: first-fit lands at 21.
    let c = t.allocate(1, 15).unwrap();
    assert_eq!(c.start, 21);
    assert_eq!(c.vcpi, 3, "vcpi ids never reuse a freed id");
    // Fill the stream table, then bad-PBN still reports SlotsExhausted.
    let mut full = VcpiTable::new();
    let mut k = 0u8;
    while k < MAX_VCPI_ALLOCS as u8 {
        full.allocate(k, 1).unwrap();
        k += 1;
    }
    assert_eq!(full.allocate(9, 0), Err(MstError::SlotsExhausted));
    assert_eq!(full.allocate(9, 64), Err(MstError::SlotsExhausted));
    assert_eq!(full.allocate(9, 1), Err(MstError::TooManyStreams));
    // Exact-fit allocation of all 63 slots.
    let mut exact = VcpiTable::new();
    let whole = exact.allocate(1, 63).unwrap();
    assert_eq!((whole.start, whole.len), (1, 63));
    assert_eq!(exact.used_slots(), 63);
    assert_eq!(exact.allocate(2, 1), Err(MstError::SlotsExhausted));
}

#[test]
fn plan_routes_validation_order() {
    // [A] Checks run in order: head count, head id, endpoint
    // presence, RAD depth — each before any allocation for that
    // request. Absent endpoints and over-deep RADs fail closed.
    let eps = [Endpoint {
        id: 0,
        rad: Rad::direct(),
        sor: 0,
        present: true,
    }];
    let good = HeadRequest {
        head: 0,
        endpoint: 0,
        pixel_clock_khz: 148_500,
        bpp: 24,
    };
    // Five requests: TooManyHeads beats the bad endpoint inside.
    let bad_ep = HeadRequest {
        endpoint: 9,
        ..good
    };
    let five = [bad_ep, good, good, good, good];
    let mut t = VcpiTable::new();
    assert_eq!(
        plan_routes(&five, &eps, &mut t, LinkRate::Hbr2, 4, false),
        Err(MstError::TooManyHeads)
    );
    assert_eq!(t.used_slots(), 0);
    // Head id out of range.
    let head4 = [HeadRequest { head: 4, ..good }];
    assert_eq!(
        plan_routes(&head4, &eps, &mut t, LinkRate::Hbr2, 4, false),
        Err(MstError::TooManyHeads)
    );
    // Endpoint present=false is unknown, not routable.
    let absent = [Endpoint {
        id: 0,
        rad: Rad::direct(),
        sor: 0,
        present: false,
    }];
    assert_eq!(
        plan_routes(&[good], &absent, &mut t, LinkRate::Hbr2, 4, false),
        Err(MstError::UnknownEndpoint)
    );
    assert_eq!(t.used_slots(), 0);
    // RAD deeper than the model bound.
    let mut deep_rad = Rad::direct();
    deep_rad.len = MAX_RAD_NIBBLES + 1;
    let deep = [Endpoint {
        id: 0,
        rad: deep_rad,
        sor: 0,
        present: true,
    }];
    assert_eq!(
        plan_routes(&[good], &deep, &mut t, LinkRate::Hbr2, 4, false),
        Err(MstError::DepthExceeded)
    );
    assert_eq!(t.used_slots(), 0);
}

#[test]
fn release_endpoint_multiple_and_short_freed_buf() {
    // [A] Release frees every allocation of the endpoint; a freed-id
    // buffer shorter than the id list truncates the report (not the
    // freeing); released slots are reusable from slot 1.
    let mut t = VcpiTable::new();
    let a = t.allocate(5, 5).unwrap();
    let b = t.allocate(5, 7).unwrap();
    let _other = t.allocate(6, 3).unwrap();
    let mut freed = [0u8; 8];
    let n = release_endpoint(&mut t, 5, &mut freed);
    assert_eq!(n, 2);
    assert_eq!(&freed[..n], &[a.vcpi, b.vcpi]);
    assert_eq!(t.used_slots(), 3);
    let again = t.allocate(5, 5).unwrap();
    assert_eq!(again.start, 1);
    // Short report buffer: both ids freed, only one reported.
    let mut t2 = VcpiTable::new();
    t2.allocate(5, 5).unwrap();
    t2.allocate(5, 5).unwrap();
    let mut one = [0u8; 1];
    assert_eq!(release_endpoint(&mut t2, 5, &mut one), 1);
    assert_eq!(t2.used_slots(), 0);
    assert_eq!(t2.alloc_len, 0);
}

#[test]
fn encode_sb_port_reserved_byte_zero_on_dirty_buffer() {
    // Regression (BUG-2): byte 2 is reserved and must be 0. Encoding into a
    // buffer pre-filled with garbage must not leave the reserved byte stale.
    let port = SbPort {
        port_number: 3,
        peer_mst_capable: true,
        ddps: false,
        guid: [1, 2, 3, 4, 5, 6, 7, 8],
    };
    let mut buf = [0xffu8; LINK_ADDRESS_PORT_STRIDE];
    assert_eq!(
        encode_sb_port(&port, &mut buf),
        Ok(LINK_ADDRESS_PORT_STRIDE)
    );
    assert_eq!(buf[2], 0);
    assert_eq!(buf, [3, 0x02, 0, 1, 2, 3, 4, 5, 6, 7, 8]);
    assert_eq!(decode_sb_port(&buf).unwrap(), port);
}

#[test]
fn plan_routes_failure_leaves_table_untouched() {
    // Regression (BUG-3): a failed plan must commit nothing — the first
    // request's allocation must not leak when a later request fails.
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
            sor: 0,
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
    let before = t;
    assert_eq!(
        plan_routes(&reqs, &eps, &mut t, LinkRate::Hbr2, 4, false),
        Err(MstError::SorConflict)
    );
    assert_eq!(t, before);
    assert_eq!(t.used_slots(), 0);
    assert_eq!(t.alloc_len, 0);
    // The failed plan consumed no VCPI id: the next good plan starts at 1.
    let good = [reqs[0]];
    let plan = plan_routes(&good, &eps, &mut t, LinkRate::Hbr2, 4, false).unwrap();
    let r = plan.routes[0].unwrap();
    assert_eq!((r.vcpi, r.slot_start), (1, 1));
    // A later unknown-endpoint failure is atomic too.
    let mut t2 = VcpiTable::new();
    let before2 = t2;
    let bad = [
        reqs[0],
        HeadRequest {
            head: 1,
            endpoint: 9,
            pixel_clock_khz: 148_500,
            bpp: 24,
        },
    ];
    assert_eq!(
        plan_routes(&bad, &eps, &mut t2, LinkRate::Hbr2, 4, false),
        Err(MstError::UnknownEndpoint)
    );
    assert_eq!(t2, before2);
}

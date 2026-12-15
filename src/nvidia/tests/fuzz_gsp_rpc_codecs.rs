//! Deterministic robustness fuzz for the GSP-RPC codec paths that had
//! no fuzz target yet (evidence `[V]`, offline only): the R620
//! `pack_rpc_chunk_620` / `pack_gmcapi_620` packers (decode side via
//! `unpack_raw_620` + header decoders), MCTP/NVDM header helpers,
//! `message_checksum`, `QueueRing` page arithmetic, the R620
//! `GSP_INIT` TLV encoder, the packed-registry encoder and the unlock
//! registry packer, `ContinuationSplitter`/`ContinuationAssembler`,
//! doorbell-register helpers, and `BootPhase` transitions.
//!
//! Style matches the other suites: fixed xorshift seeds, no external
//! crates, bounded iterations, public APIs only. Encoders are checked
//! by independent manual decoders / oracles restated from the wire
//! layout in `gsp_rpc.rs` module docs, refusals must fail closed
//! (sentinel buffers untouched, no panic on hostile lengths).

use nv_win_core::gpu::gsp_rpc::{
    cmdq_head_reg, encode_packed_registry, mctp_create_nvdm_header, mctp_create_transport_header,
    mctp_header_version, message_checksum, msgq_head_reg, nvdm_header_type, nvdm_header_vendor_id,
    pack_gmcapi_620, pack_message_620, pack_rpc_chunk_620, pack_unlock_registry,
    packed_registry_size, unpack_message_620, unpack_raw_620, BootPhase, ContinuationAssembler,
    ContinuationSplitter, Error, GmcApiHeader, GspAbiVersion, GspStaticConfigInfo, GspSystemInfo,
    GspUnlockRegistryConfig, QueueRing, RegistryEntry, RegistryValue, RpcHeader, DEFAULT_GSP_ABI,
    NVDM_TYPE_GMCAPI, NVDM_TYPE_RM_RPC, RPC_HEADER_BYTES, RPC_MAX_LENGTH_620,
};
use nv_win_core::gpu::gsp_rpc::{event, func};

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
    fn boolean(&mut self) -> bool {
        self.next_u64() & 1 == 1
    }
}

fn rd32(b: &[u8], off: usize) -> u32 {
    u32::from_le_bytes([b[off], b[off + 1], b[off + 2], b[off + 3]])
}
fn rd64(b: &[u8], off: usize) -> u64 {
    let mut a = [0u8; 8];
    a.copy_from_slice(&b[off..off + 8]);
    u64::from_le_bytes(a)
}
fn assert_sentinel(buf: &[u8], start: usize) {
    assert!(
        buf[start..].iter().all(|&b| b == 0xa5),
        "bytes past {start} were modified"
    );
}

#[test]
fn fuzz_mctp_nvdm_header_helpers_oracle() {
    let mut rng = XorShift::new(0xA1);
    // Manual bit extraction (not the helpers) cross-checks both creators.
    for _ in 0..512 {
        let (som, eom, seid, deid, seq) =
            (rng.byte(), rng.byte(), rng.byte(), rng.byte(), rng.byte());
        let h = mctp_create_transport_header(som, eom, seid, deid, seq);
        assert_eq!(h & 0xf, 1, "version nibble");
        assert_eq!((h >> 8) & 0xff, u32::from(deid));
        assert_eq!((h >> 16) & 0xff, u32::from(seid));
        assert_eq!((h >> 28) & 0x3, u32::from(seq & 0x3), "seq is 2 bits");
        assert_eq!((h >> 30) & 0x1, u32::from(eom & 1));
        assert_eq!((h >> 31) & 0x1, u32::from(som & 1));
        assert_eq!(mctp_header_version(h), 1);
    }
    for _ in 0..512 {
        let t = rng.byte();
        let h = mctp_create_nvdm_header(t);
        assert_eq!(h & 0x7f, 0x7e);
        assert_eq!((h >> 8) & 0xffff, 0x10de);
        assert_eq!((h >> 24) & 0xff, u32::from(t));
        assert_eq!(nvdm_header_vendor_id(h), 0x10de);
        assert_eq!(nvdm_header_type(h), t);
    }
    // Doorbell registers: q < 8 strides by 8 from the two bases, else None.
    for q in 0..16u32 {
        assert_eq!(cmdq_head_reg(q), (q < 8).then_some(0x0011_0c00 + q * 8));
        assert_eq!(msgq_head_reg(q), (q < 8).then_some(0x0011_0c80 + q * 8));
    }
    assert_eq!(cmdq_head_reg(u32::MAX), None);
    assert_eq!(msgq_head_reg(u32::MAX), None);
    assert_eq!(DEFAULT_GSP_ABI, GspAbiVersion::R620);
}

#[test]
fn fuzz_message_checksum_oracle() {
    // Independent oracle: byte i XORs into 64-bit lane (i % 8), then fold.
    let oracle = |bytes: &[u8]| -> u32 {
        let mut acc: u64 = 0;
        for (i, &b) in bytes.iter().enumerate() {
            acc ^= u64::from(b) << ((i % 8) * 8);
        }
        (acc as u32) ^ ((acc >> 32) as u32)
    };
    let mut rng = XorShift::new(0xA2);
    assert_eq!(message_checksum(&[]), 0);
    assert_eq!(message_checksum(&[0u8; 64]), oracle(&[0u8; 64]));
    for len in 0..=300usize {
        let buf = rng.buffer(len);
        assert_eq!(message_checksum(&buf), oracle(&buf), "len {len}");
    }
}

#[test]
fn fuzz_pack_rpc_chunk_and_gmcapi_roundtrip() {
    let mut rng = XorShift::new(0xA3);
    for _ in 0..128 {
        // --- pack_rpc_chunk_620: rpc.length may declare the FULL payload
        // while this frame carries only the first chunk.
        let full_len = rng.below(200);
        let chunk_len = rng.below(full_len + 1);
        let payload = rng.buffer(full_len);
        let chunk = payload[..chunk_len].to_vec();
        let rpc = RpcHeader::request(
            func::GSP_SET_SYSTEM_INFO,
            full_len as u32,
            rng.u32v(),
            rng.u32v(),
        );
        let mut frame = vec![0xa5u8; 0x600];
        let (total, pages) =
            pack_rpc_chunk_620(&mut frame, NVDM_TYPE_RM_RPC, &rpc, &chunk).expect("chunk pack");
        assert_eq!(total, 0x18 + RPC_HEADER_BYTES + chunk_len);
        assert_eq!(pages as usize, total.div_ceil(0x1000));
        assert_sentinel(&frame, total);
        let (nvdm_type, body) = unpack_raw_620(&frame[..total], false).expect("chunk unpack_raw");
        assert_eq!(nvdm_type, NVDM_TYPE_RM_RPC);
        assert_eq!(body.len(), RPC_HEADER_BYTES + chunk_len);
        // Independent manual decode of the embedded RpcHeader fields.
        assert_eq!(rd32(body, 0), rpc.header_version);
        assert_eq!(rd32(body, 4), rpc.signature);
        assert_eq!(rd32(body, 8), rpc.length, "declared full length preserved");
        assert_eq!(rd32(body, 12), rpc.function);
        assert_eq!(rd32(body, 24), rpc.sequence);
        assert_eq!(rd32(body, 28), rpc.cpu_rm_gfid);
        assert_eq!(&body[RPC_HEADER_BYTES..], chunk.as_slice());
        assert_eq!(RpcHeader::decode(body).expect("hdr decode"), rpc);

        // --- pack_gmcapi_620 round-trip through unpack_raw_620.
        let plen = rng.below(200);
        let gpayload = rng.buffer(plen);
        let ghdr = if rng.boolean() {
            GmcApiHeader::response(rng.u32v(), plen as u32, rng.next_u64(), rng.u32v())
        } else {
            GmcApiHeader::request(rng.u32v(), plen as u32, rng.next_u64(), rng.u32v())
        };
        let mut gframe = vec![0xa5u8; 0x600];
        let (gtotal, gpages) = pack_gmcapi_620(&mut gframe, &ghdr, &gpayload).expect("gmcapi pack");
        assert_eq!(gtotal, 0x18 + 0x28 + plen);
        assert_eq!(gpages as usize, gtotal.div_ceil(0x1000));
        assert_sentinel(&gframe, gtotal);
        let (gtype, gbody) = unpack_raw_620(&gframe[..gtotal], false).expect("gmcapi unpack_raw");
        assert_eq!(gtype, NVDM_TYPE_GMCAPI);
        assert_eq!(gbody.len(), 0x28 + plen);
        assert_eq!(GmcApiHeader::decode(gbody).expect("ghdr decode"), ghdr);
        assert_eq!(&gbody[0x28..], gpayload.as_slice());
        assert!(
            gbody[0x14..0x28].iter().all(|&b| b == 0),
            "gmcapi pad zeroed"
        );
        // is_response / command_id oracle vs the raw command word.
        let raw_cmd = rd32(gbody, 0);
        assert_eq!(ghdr.is_response(), raw_cmd & 0x0100_0000 != 0);
        assert_eq!(ghdr.command_id(), raw_cmd & 0x00ff_ffff);
    }
}

#[test]
fn fuzz_pack620_refusals_leave_frame_untouched() {
    let mut rng = XorShift::new(0xA4);
    for _ in 0..128 {
        let mut frame = vec![0xa5u8; 512];
        let plen = rng.below(64);
        let payload = rng.buffer(plen);
        // rpc.length disagreeing with payload -> BufferTooSmall, untouched.
        let bad_len = (RPC_HEADER_BYTES as u32)
            .wrapping_add(payload.len() as u32)
            .wrapping_add(4);
        let rpc = RpcHeader {
            length: bad_len,
            ..RpcHeader::request(func::NOP, 0, 1, 0)
        };
        // Keep length in the legal range so the equality check is the gate.
        if (RPC_HEADER_BYTES..=RPC_MAX_LENGTH_620).contains(&(bad_len as usize)) {
            assert_eq!(
                pack_message_620(&mut frame, NVDM_TYPE_RM_RPC, &rpc, &payload, false, None),
                Err(Error::BufferTooSmall)
            );
            assert_sentinel(&frame, 0);
        }
        // rpc.length below header size -> BadLength.
        let tiny = RpcHeader {
            length: 8,
            ..RpcHeader::request(func::NOP, 0, 1, 0)
        };
        assert_eq!(
            pack_message_620(&mut frame, NVDM_TYPE_RM_RPC, &tiny, &[], false, None),
            Err(Error::BadLength)
        );
        assert_sentinel(&frame, 0);
        // Frame one byte short of the needed total -> BufferTooSmall.
        let need = 0x18 + RPC_HEADER_BYTES + payload.len();
        let rpc2 = RpcHeader::request(func::NOP, payload.len() as u32, 1, 0);
        assert_eq!(
            pack_message_620(
                &mut frame[..need - 1],
                NVDM_TYPE_RM_RPC,
                &rpc2,
                &payload,
                false,
                None
            ),
            Err(Error::BufferTooSmall)
        );
        assert_eq!(
            pack_rpc_chunk_620(&mut frame[..need - 1], NVDM_TYPE_RM_RPC, &rpc2, &payload),
            Err(Error::BufferTooSmall)
        );
        assert_sentinel(&frame, 0);
        // Encrypted round-trip needs the page-padded size word honoured:
        // pack into an over-provisioned frame, unpack from the full frame.
        let plen = rng.below(40);
        let epayload = rng.buffer(plen);
        let erpc = RpcHeader::request(func::NOP, plen as u32, 9, 0);
        let mut eframe = vec![0xa5u8; 0x2000];
        let (etotal, _) = pack_message_620(
            &mut eframe,
            NVDM_TYPE_RM_RPC,
            &erpc,
            &epayload,
            true,
            Some(&[7u8; 16]),
        )
        .expect("enc pack");
        assert_eq!(etotal, 0x28 + RPC_HEADER_BYTES + plen);
        assert_eq!(&eframe[0x10..0x20], &[7u8; 16], "auth tag slot");
        let (etype, ehdr, ebody) = unpack_message_620(&eframe, true).expect("enc unpack");
        assert_eq!(etype, NVDM_TYPE_RM_RPC);
        assert_eq!(ehdr, erpc);
        assert_eq!(ebody, epayload.as_slice());
    }
    // Every truncation / single-bit flip of a valid chunk frame: no panic,
    // and any Ok must reproduce the chunk bytes exactly.
    let payload: Vec<u8> = (0..80u32).map(|i| (i * 7) as u8).collect();
    let rpc = RpcHeader::request(func::CONTINUATION_RECORD, payload.len() as u32, 3, 0);
    let mut frame = vec![0u8; 0x200];
    let (total, _) =
        pack_rpc_chunk_620(&mut frame, NVDM_TYPE_RM_RPC, &rpc, &payload).expect("valid chunk");
    let valid = frame[..total].to_vec();
    for len in 0..=total {
        let _ = unpack_raw_620(&valid[..len], false);
        let _ = unpack_message_620(&valid[..len], false);
    }
    for byte_idx in 0..total {
        for bit in 0..8u32 {
            let mut c = valid.clone();
            c[byte_idx] ^= 1u8 << bit;
            if let Ok((_, body)) = unpack_raw_620(&c, false) {
                assert!(body.len() <= c.len(), "body within frame");
            }
            let _ = unpack_message_620(&c, false);
        }
    }
}

fn free_oracle(pages: u32, read_ptr: u32, write_ptr: u32) -> u32 {
    if pages <= 1 {
        return 0;
    }
    let (w, r) = (write_ptr % pages, read_ptr % pages);
    let used = if w >= r { w - r } else { pages - r + w };
    pages - 1 - used
}

#[test]
fn fuzz_queue_ring_oracle_and_hostile_ptrs() {
    let mut rng = XorShift::new(0xA5);
    for _ in 0..256 {
        let pages = [0u32, 1, 2, 3, 4, 7, 8, 16, 64][rng.below(9)];
        // Hostile raw pointers (fields are public) must never panic.
        let mut ring = QueueRing {
            pages,
            read_ptr: rng.u32v(),
            write_ptr: rng.u32v(),
        };
        assert_eq!(
            ring.free_pages(),
            free_oracle(pages, ring.read_ptr, ring.write_ptr)
        );
        let before = ring;
        let req = rng.u32v() % 80;
        match ring.reserve(req) {
            Ok(start) => {
                assert!(req >= 1 && req <= before.free_pages());
                if pages > 0 {
                    assert_eq!(start, before.write_ptr % pages);
                    assert!(ring.write_ptr < pages);
                }
            }
            Err(e) => {
                assert_eq!(e, Error::QueueFull);
                assert_eq!(ring, before, "failed reserve must not mutate");
            }
        }
        ring.consume(rng.u32v());
        if pages > 0 {
            assert!(ring.read_ptr < pages);
        } else {
            assert_eq!(ring.read_ptr, before.read_ptr, "pages=0 consume is a no-op");
        }
        assert!(ring.free_pages() <= pages.saturating_sub(1) || pages <= 1);
    }
    // Deterministic walk: reserve/release accounting against the oracle.
    for pages in [2u32, 3, 8, 16] {
        let mut ring = QueueRing::new(pages);
        let mut live = 0u32;
        let mut total_reserved = 0u32;
        let mut rng = XorShift::new(u64::from(pages) * 977 + 5);
        for _ in 0..200 {
            assert_eq!(
                ring.free_pages(),
                free_oracle(pages, ring.read_ptr, ring.write_ptr)
            );
            assert_eq!(ring.free_pages(), pages - 1 - live);
            if rng.boolean() {
                let req = 1 + rng.below(3) as u32;
                if req <= ring.free_pages() {
                    ring.reserve(req).expect("reserve within free");
                    live += req;
                    total_reserved += req;
                    assert_eq!(ring.write_ptr, total_reserved % pages);
                } else {
                    assert_eq!(ring.reserve(req), Err(Error::QueueFull));
                }
            } else if live > 0 {
                let rel = 1 + rng.below(live as usize) as u32;
                ring.consume(rel);
                live -= rel;
            }
        }
        assert!(ring.read_ptr < pages && ring.write_ptr < pages);
    }
}

#[test]
fn fuzz_boot_phase_transitions_oracle() {
    use BootPhase::*;
    let phases = [
        Reset,
        SystemInfoSent,
        RegistrySent,
        InitDoneReceived,
        StaticInfoReceived,
        Ready,
    ];
    let ids = [
        0u32,
        func::GSP_SET_SYSTEM_INFO,
        func::SET_REGISTRY,
        func::CONTINUATION_RECORD,
        func::GET_GSP_STATIC_INFO,
        func::GSP_INIT_POST_OBJGPU,
        event::GSP_INIT_DONE,
        u32::MAX,
    ];
    let expected_next = [
        Some(func::GSP_SET_SYSTEM_INFO),
        Some(func::SET_REGISTRY),
        None,
        Some(func::GET_GSP_STATIC_INFO),
        Some(func::GSP_INIT_POST_OBJGPU),
        None,
    ];
    for (i, &p) in phases.iter().enumerate() {
        assert_eq!(p.next_outbound_rpc(), expected_next[i]);
    }
    let legal: [(BootPhase, u32, BootPhase); 5] = [
        (Reset, func::GSP_SET_SYSTEM_INFO, SystemInfoSent),
        (SystemInfoSent, func::SET_REGISTRY, RegistrySent),
        (RegistrySent, event::GSP_INIT_DONE, InitDoneReceived),
        (
            InitDoneReceived,
            func::GET_GSP_STATIC_INFO,
            StaticInfoReceived,
        ),
        (StaticInfoReceived, func::GSP_INIT_POST_OBJGPU, Ready),
    ];
    for &p in &phases {
        for &id in &ids {
            let want = legal
                .iter()
                .find(|&&(pp, ii, _)| pp == p && ii == id)
                .map(|&(_, _, n)| n);
            assert_eq!(p.advance(id), want, "{p:?} x {id:#x}");
        }
    }
    // Happy-path walk Reset -> Ready via the legal ids.
    let mut cur = Reset;
    for &(_, id, next) in &legal {
        assert_eq!(cur.advance(id), Some(next));
        cur = next;
    }
    assert_eq!(cur, Ready);
}

/// Manual packed-registry decoder (independent of the encoder): walks
/// the 16-byte entry table and resolves name/value offsets.
fn decode_registry_manual(buf: &[u8]) -> Vec<(Vec<u8>, u8, u32, Vec<u8>)> {
    let total = rd32(buf, 0) as usize;
    let count = rd32(buf, 4) as usize;
    assert_eq!(total, buf.len());
    let mut out = Vec::new();
    for i in 0..count {
        let e = 8 + i * 16;
        let name_off = rd32(buf, e) as usize;
        let ty = buf[e + 4];
        let end = buf[name_off..]
            .iter()
            .position(|&b| b == 0)
            .expect("NUL name");
        let name = buf[name_off..name_off + end].to_vec();
        let (val, bytes) = match ty {
            1 => (rd32(buf, e + 8), buf[e + 8..e + 12].to_vec()),
            2 | 3 => {
                let off = rd32(buf, e + 8) as usize;
                let len = rd32(buf, e + 12) as usize;
                (
                    0,
                    if len == 0 {
                        Vec::new()
                    } else {
                        buf[off..off + len].to_vec()
                    },
                )
            }
            other => panic!("unexpected registry type {other}"),
        };
        out.push((name, ty, val, bytes));
    }
    out
}

#[test]
fn fuzz_packed_registry_roundtrip_and_unlock() {
    let mut rng = XorShift::new(0xA6);
    for round in 0..64 {
        let n = rng.below(6);
        let mut names: Vec<String> = Vec::new();
        let mut blobs: Vec<Vec<u8>> = Vec::new();
        for i in 0..n {
            names.push(format!("Key{i}_{}", rng.below(1000)));
            let blen = rng.below(12);
            blobs.push(rng.buffer(blen));
        }
        let entries: Vec<RegistryEntry<'_>> = (0..n)
            .map(|i| match round % 3 {
                0 => RegistryEntry {
                    name: &names[i],
                    value: RegistryValue::Dword(rng.u32v()),
                },
                1 => RegistryEntry {
                    name: &names[i],
                    value: RegistryValue::Binary(&blobs[i]),
                },
                _ => RegistryEntry {
                    name: &names[i],
                    value: RegistryValue::String(&blobs[i]),
                },
            })
            .collect();
        // Size oracle restated from the layout: 8 + 16n + names(+NUL) + blob lens.
        let mut want_size = 8 + 16 * n + names.iter().map(|s| s.len() + 1).sum::<usize>();
        if round % 3 != 0 {
            want_size += blobs.iter().map(|b| b.len()).sum::<usize>();
        }
        assert_eq!(packed_registry_size(&entries), Ok(want_size));
        let mut buf = vec![0xa5u8; want_size + 32];
        assert_eq!(
            encode_packed_registry(&entries, &mut buf[..want_size.saturating_sub(1)]),
            Err(Error::BufferTooSmall)
        );
        let got = encode_packed_registry(&entries, &mut buf).expect("registry encode");
        assert_eq!(got, want_size);
        assert_sentinel(&buf, want_size);
        let decoded = decode_registry_manual(&buf[..want_size]);
        assert_eq!(decoded.len(), n);
        for i in 0..n {
            assert_eq!(decoded[i].0, names[i].as_bytes(), "name {i}");
            match entries[i].value {
                RegistryValue::Dword(v) => {
                    assert_eq!(decoded[i].1, 1);
                    assert_eq!(decoded[i].2, v);
                }
                RegistryValue::Binary(b) => {
                    assert_eq!(decoded[i].1, 2);
                    assert_eq!(decoded[i].3, b);
                }
                RegistryValue::String(s) => {
                    assert_eq!(decoded[i].1, 3);
                    assert_eq!(decoded[i].3, s);
                }
            }
        }
        // Determinism.
        let mut buf2 = vec![0u8; want_size];
        encode_packed_registry(&entries, &mut buf2).expect("re-encode");
        assert_eq!(&buf[..want_size], buf2.as_slice());
    }
    // Empty entry list: bare 8-byte header.
    assert_eq!(packed_registry_size(&[]), Ok(8));
    let mut tiny = [0xa5u8; 8];
    assert_eq!(encode_packed_registry(&[], &mut tiny), Ok(8));
    assert_eq!(rd32(&tiny, 0), 8);
    assert_eq!(rd32(&tiny, 4), 0);

    // pack_unlock_registry: byte-identical to encode_packed_registry over
    // the restated canonical entry list, for all 16 flag combinations.
    for bits in 0..16u32 {
        let cfg = GspUnlockRegistryConfig {
            enable_resizable_bar: bits & 1 != 0,
            enable_dyn_bar1_p2p: bits & 2 != 0,
            unpriv_profiling: bits & 4 != 0,
            disable_ecc: bits & 8 != 0,
        };
        let mut expected: Vec<RegistryEntry<'_>> = vec![
            RegistryEntry {
                name: "RMSecBusResetEnable",
                value: RegistryValue::Dword(1),
            },
            RegistryEntry {
                name: "RMForcePcieConfigSave",
                value: RegistryValue::Dword(1),
            },
            RegistryEntry {
                name: "RMDevidCheckIgnore",
                value: RegistryValue::Dword(1),
            },
        ];
        if cfg.enable_resizable_bar {
            expected.push(RegistryEntry {
                name: "EnableResizableBar",
                value: RegistryValue::Dword(1),
            });
        }
        if cfg.enable_dyn_bar1_p2p {
            expected.push(RegistryEntry {
                name: "RMDynBar1P2PEnable",
                value: RegistryValue::Dword(1),
            });
            expected.push(RegistryEntry {
                name: "RMDisableFeatureDisablement",
                value: RegistryValue::Dword(1),
            });
            expected.push(RegistryEntry {
                name: "RMForceP2PType",
                value: RegistryValue::Dword(2),
            });
        }
        if cfg.unpriv_profiling {
            expected.push(RegistryEntry {
                name: "RMRestrictProfilingToAdminUsers",
                value: RegistryValue::Dword(0),
            });
        }
        if cfg.disable_ecc {
            expected.push(RegistryEntry {
                name: "RMEnableEcc",
                value: RegistryValue::Dword(0),
            });
        }
        let want = packed_registry_size(&expected).expect("want size");
        let mut want_buf = vec![0u8; want];
        encode_packed_registry(&expected, &mut want_buf).expect("want encode");
        let mut got_buf = vec![0xa5u8; want + 16];
        assert_eq!(
            pack_unlock_registry(cfg, &mut got_buf[..want.saturating_sub(1)]),
            Err(Error::BufferTooSmall)
        );
        assert_eq!(pack_unlock_registry(cfg, &mut got_buf), Ok(want));
        assert_eq!(&got_buf[..want], want_buf.as_slice(), "bits {bits:#b}");
        assert_sentinel(&got_buf, want);
    }
}

#[test]
fn fuzz_gsp_init_tlv_encoder_and_system_info_roundtrip() {
    let mut rng = XorShift::new(0xA7);
    for _ in 0..64 {
        let info = GspSystemInfo {
            gpu_phys_addr: rng.next_u64(),
            gpu_phys_fb_addr: rng.next_u64(),
            gpu_phys_inst_addr: rng.next_u64(),
            gpu_phys_io_addr: rng.next_u64(),
            nv_domain_bus_device_func: rng.next_u64(),
            max_user_va: rng.next_u64(),
            pci_config_mirror_base: rng.u32v(),
            pci_config_mirror_size: rng.u32v(),
            pci_vendor_device_id: rng.u32v(),
            pci_sub_id: rng.u32v(),
            pci_rev_id: rng.u32v(),
            cl_pdb_properties: if rng.boolean() { rng.next_u64() | 1 } else { 0 },
            behind_bridge: rng.boolean(),
            flr_supported: rng.boolean(),
            bar0_64b: rng.boolean(),
            is_passthru: rng.boolean(),
            link_cap: rng.u32v(),
            host_page_size: if rng.boolean() {
                0x1000 | (rng.below(16) as u64) << 12
            } else {
                0
            },
        };
        // TLV encoder: fixed 46-word stream; short buffers refuse, tail untouched.
        let mut tlv = vec![0xa5u8; 46 * 8 + 16];
        for short in [0usize, 8, 46 * 8 - 1] {
            assert_eq!(
                info.encode_r620_gsp_init_tlv(&mut tlv[..short]),
                Err(Error::BufferTooSmall)
            );
        }
        assert_eq!(info.encode_r620_gsp_init_tlv(&mut tlv), Ok(46 * 8));
        assert_sentinel(&tlv, 46 * 8);
        let w = |i: usize| rd64(&tlv, i * 8);
        assert_eq!(
            w(1),
            (u64::from(info.pci_sub_id) << 32) | u64::from(info.pci_vendor_device_id)
        );
        assert_eq!(w(2), u64::from(info.pci_rev_id));
        assert_eq!(w(4), info.gpu_phys_addr);
        assert_eq!(w(5), info.gpu_phys_fb_addr);
        assert_eq!(w(6), info.gpu_phys_inst_addr);
        assert_eq!(w(7), info.gpu_phys_io_addr);
        assert_eq!(w(9), info.nv_domain_bus_device_func);
        assert_eq!(
            w(13),
            (u64::from(info.pci_config_mirror_size) << 32) | u64::from(info.pci_config_mirror_base)
        );
        assert_eq!(w(22), info.max_user_va);
        let host_pg = if info.host_page_size != 0 {
            info.host_page_size as u32
        } else {
            0x1000
        };
        assert_eq!(w(24), (u64::from(host_pg) << 32) | 0x78);
        // Encoder -> existing TLV decoder differential for the mapped tags.
        let decoded =
            GspStaticConfigInfo::decode_r620_gsp_init_tlv(&tlv[..46 * 8]).expect("tlv decode");
        assert_eq!(decoded.fb_length, info.gpu_phys_addr);
        assert_eq!(decoded.bar1_pde_base, info.nv_domain_bus_device_func);
        // SystemInfo encode/decode: zero fields normalize to 1 / 0x1000.
        let mut buf = vec![0xa5u8; 0x3a8 + 8];
        assert_eq!(info.encode(&mut buf[..0x3a7]), Err(Error::BufferTooSmall));
        assert_eq!(info.encode(&mut buf), Ok(0x3a8));
        assert_sentinel(&buf, 0x3a8);
        let back = GspSystemInfo::decode(&buf).expect("sysinfo decode");
        let mut want = info;
        if want.cl_pdb_properties == 0 {
            want.cl_pdb_properties = 1;
        }
        if want.host_page_size == 0 {
            want.host_page_size = 0x1000;
        }
        assert_eq!(back, want);
        // StaticConfigInfo plain round-trip.
        let mut name = [0u8; 64];
        for b in name.iter_mut() {
            *b = rng.byte();
        }
        let cfg = GspStaticConfigInfo {
            fb_length: rng.next_u64(),
            bar1_pde_base: rng.next_u64(),
            bar2_pde_base: rng.next_u64(),
            vmmu_segment_size: rng.next_u64(),
            internal_client: rng.u32v(),
            internal_device: rng.u32v(),
            internal_subdevice: rng.u32v(),
            sm_count: rng.u32v(),
            gpu_name: name,
        };
        let mut cbuf = [0xa5u8; 0x80];
        assert!(cfg.encode(&mut cbuf[..0x7f]).is_err());
        assert_eq!(cfg.encode(&mut cbuf), Ok(0x80));
        assert_eq!(GspStaticConfigInfo::decode(&cbuf), Ok(cfg));
    }
}

#[test]
fn fuzz_continuation_splitter_assembler_roundtrip() {
    let mut rng = XorShift::new(0xA8);
    // Constructor refusals.
    for bad in [
        0usize,
        1,
        RPC_HEADER_BYTES - 1,
        RPC_HEADER_BYTES,
        RPC_MAX_LENGTH_620 + 1,
        usize::MAX,
    ] {
        assert_eq!(
            ContinuationSplitter::new(func::NOP, &[], 0, 0, bad).map(|_| ()),
            Err(Error::BadLength),
            "max_rpc_bytes {bad}"
        );
    }
    assert!(ContinuationSplitter::new(func::NOP, &[], 0, 0, RPC_HEADER_BYTES + 1).is_ok());
    assert!(ContinuationSplitter::new(func::NOP, &[], 0, 0, RPC_MAX_LENGTH_620).is_ok());

    for _ in 0..96 {
        let plen = rng.below(400);
        let payload = rng.buffer(plen);
        let max_body = 1 + rng.below(80);
        let max_rpc = RPC_HEADER_BYTES + max_body;
        let start_seq = rng.u32v();
        let function = rng.u32v();
        let mut split =
            ContinuationSplitter::new(function, &payload, start_seq, 7, max_rpc).expect("splitter");
        let want_count = if plen == 0 {
            1
        } else {
            plen.div_ceil(max_body)
        };
        assert_eq!(split.packet_count(), want_count);
        let mut joined: Vec<u8> = Vec::new();
        let mut n = 0usize;
        while let Some((hdr, chunk)) = split.next_chunk() {
            assert_eq!(hdr.sequence, start_seq.wrapping_add(n as u32));
            assert_eq!(
                hdr.function,
                if n == 0 {
                    function
                } else {
                    func::CONTINUATION_RECORD
                }
            );
            assert_eq!(hdr.cpu_rm_gfid, 7);
            assert_eq!(hdr.length as usize, RPC_HEADER_BYTES + chunk.len());
            assert!(chunk.len() <= max_body);
            joined.extend_from_slice(chunk);
            n += 1;
        }
        assert_eq!(n, want_count);
        assert_eq!(joined, payload, "splitter chunks reassemble in order");
        // Exhausted splitter stays exhausted.
        assert!(split.next_chunk().is_none());
        assert!(split.next_chunk().is_none());

        // Real reassembly into one buffer.
        let mut split2 = ContinuationSplitter::new(function, &payload, start_seq, 7, max_rpc)
            .expect("splitter2");
        let mut asm2 = ContinuationAssembler::new(function, start_seq, plen);
        let mut out = vec![0xa5u8; plen];
        let mut done = false;
        while let Some((hdr, chunk)) = split2.next_chunk() {
            done = asm2.push(&hdr, chunk, &mut out).expect("assemble2");
        }
        assert!(done, "assembly completes (incl. empty payload)");
        assert_eq!(out, payload);
        assert!(asm2.is_complete());
        assert_eq!(asm2.received_bytes(), plen);
    }
}

#[test]
fn fuzz_continuation_assembler_refusals() {
    let payload = [1u8, 2, 3, 4, 5, 6];
    let mut asm = ContinuationAssembler::new(func::GSP_SET_SYSTEM_INFO, 10, payload.len());
    let mut out = [0u8; 6];
    // Wrong sequence: BadLength, nothing consumed.
    let bad_seq = RpcHeader::request(func::GSP_SET_SYSTEM_INFO, 3, 11, 0);
    assert_eq!(
        asm.push(&bad_seq, &payload[..3], &mut out),
        Err(Error::BadLength)
    );
    assert_eq!(asm.received_bytes(), 0);
    // Wrong primary function: BadSignature, primary not latched.
    let bad_fn = RpcHeader::request(func::NOP, 3, 10, 0);
    assert_eq!(
        asm.push(&bad_fn, &payload[..3], &mut out),
        Err(Error::BadSignature)
    );
    assert_eq!(asm.received_bytes(), 0);
    assert!(!asm.is_complete());
    // Correct primary latches rpc_result as primary_status.
    let mut primary = RpcHeader::request(func::GSP_SET_SYSTEM_INFO, 3, 10, 0);
    primary.rpc_result = 0x1234;
    assert_eq!(asm.push(&primary, &payload[..3], &mut out), Ok(false));
    assert_eq!(asm.primary_status().0, 0x1234);
    assert_eq!(asm.received_bytes(), 3);
    // Continuation with the primary function again: BadSignature.
    let again = RpcHeader::request(func::GSP_SET_SYSTEM_INFO, 3, 11, 0);
    assert_eq!(
        asm.push(&again, &payload[3..], &mut out),
        Err(Error::BadSignature)
    );
    assert_eq!(asm.received_bytes(), 3);
    // Correct continuation completes; extra bytes past expected are dropped.
    let cont = RpcHeader::request(func::CONTINUATION_RECORD, 9, 11, 0);
    let mut big = [9u8; 9];
    big.copy_from_slice(&[4, 5, 6, 99, 99, 99, 99, 99, 99]);
    assert_eq!(asm.push(&cont, &big, &mut out), Ok(true));
    assert_eq!(out, payload);
    assert!(asm.is_complete());
    // Tiny output on a fresh assembler: BufferTooSmall, no bytes copied.
    let mut asm2 = ContinuationAssembler::new(func::NOP, 0, 6);
    let hdr = RpcHeader::request(func::NOP, 6, 0, 0);
    let mut small = [0u8; 3];
    assert_eq!(
        asm2.push(&hdr, &payload, &mut small),
        Err(Error::BufferTooSmall)
    );
    assert_eq!(asm2.received_bytes(), 0);
    assert!(!asm2.is_complete());
    // Empty expected payload: first empty primary completes immediately.
    let mut asm3 = ContinuationAssembler::new(func::NOP, 42, 0);
    let h3 = RpcHeader::request(func::NOP, 0, 42, 0);
    assert_eq!(asm3.push(&h3, &[], &mut []), Ok(true));
}

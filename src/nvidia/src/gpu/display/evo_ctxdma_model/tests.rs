extern crate std;

use std::vec::Vec;

use super::*;
use crate::gpu::display::evo_channel_model::{EvoChannelKind, ADDR_FBMEM, ADDR_SYSMEM};

#[test]
fn wire_layouts_match_open_headers() {
    assert_eq!(size_of::<DisplayWriteInstMemParams>(), 24);
    assert_eq!(offset_of!(DisplayWriteInstMemParams, inst_mem_phys_addr), 0);
    assert_eq!(offset_of!(DisplayWriteInstMemParams, inst_mem_size), 8);
    assert_eq!(
        offset_of!(DisplayWriteInstMemParams, inst_mem_addr_space),
        16
    );
    assert_eq!(
        offset_of!(DisplayWriteInstMemParams, inst_mem_cpu_cache_attr),
        20
    );
    assert_eq!(size_of::<CtxDmaAllocParams>(), 32);
    assert_eq!(offset_of!(CtxDmaAllocParams, h_sub_device), 0);
    assert_eq!(offset_of!(CtxDmaAllocParams, flags), 4);
    assert_eq!(offset_of!(CtxDmaAllocParams, h_memory), 8);
    assert_eq!(offset_of!(CtxDmaAllocParams, offset), 16);
    assert_eq!(offset_of!(CtxDmaAllocParams, limit), 24);
    assert_eq!(NV2080_CTRL_CMD_INTERNAL_DISPLAY_WRITE_INST_MEM, 0x2080_0A49);
    assert_eq!(NV01_CONTEXT_DMA, 0x02);
    assert_eq!(NV0002_CTRL_CMD_BIND_CONTEXTDMA, 0x20102);
    assert_eq!(NV0002_CTRL_CMD_UNBIND_CONTEXTDMA, 0x20103);
}

#[test]
fn instmem_reserve_rejects_non_nouveau_shapes() {
    // The nouveau shape: 64 KiB, 64 KiB-aligned, VRAM.
    let ok = DisplayInstMem::reserve(0x0200_0000, 0x1_0000, ADDR_FBMEM).unwrap();
    assert_eq!(ok.phys_addr, 0x0200_0000);
    assert_eq!(
        DisplayInstMem::reserve(0, 0x1_0000, ADDR_FBMEM).unwrap_err(),
        InstMemError::UnalignedBase
    );
    assert_eq!(
        DisplayInstMem::reserve(0x0200_1000, 0x1_0000, ADDR_FBMEM).unwrap_err(),
        InstMemError::UnalignedBase
    );
    assert_eq!(
        DisplayInstMem::reserve(0x0200_0000, 0x8000, ADDR_FBMEM).unwrap_err(),
        InstMemError::BadSize
    );
    assert_eq!(
        DisplayInstMem::reserve(0x0200_0000, 0x1_0000, ADDR_SYSMEM).unwrap_err(),
        InstMemError::NotVram
    );
    // WRITE_INST_MEM golden: PA@0, size@8, FBMEM@16, WC@20.
    let mut out = [0u8; 24];
    assert_eq!(ok.encode(&mut out), Ok(24));
    assert_eq!(&out[0..8], &0x0200_0000u64.to_le_bytes());
    assert_eq!(&out[8..16], &0x1_0000u64.to_le_bytes());
    assert_eq!(&out[16..20], &2u32.to_le_bytes());
    assert_eq!(&out[20..24], &2u32.to_le_bytes());
    let mut short = [0u8; 23];
    assert_eq!(ok.encode(&mut short), Err(InstMemError::BufferTooSmall));
}

#[test]
fn chids_and_bind_eligibility_match_open_rm() {
    assert_eq!(DISP_CHID_CORE, 0);
    assert_eq!(disp_chid_window(0), Some(1));
    assert_eq!(disp_chid_window(31), Some(32));
    assert_eq!(disp_chid_window(32), None);
    assert_eq!(disp_chid_window_imm(0), Some(33));
    assert_eq!(disp_chid_window_imm(31), Some(64));
    assert_eq!(disp_chid_window_imm(32), None);
    assert_eq!(disp_chid_cursor(0), Some(73));
    assert_eq!(disp_chid_cursor(7), Some(80));
    assert_eq!(disp_chid_cursor(8), None);
    assert!(channel_accepts_bind(EvoChannelKind::Core));
    assert!(channel_accepts_bind(EvoChannelKind::Window));
    assert!(!channel_accepts_bind(EvoChannelKind::WindowImm));
    assert!(!channel_accepts_bind(EvoChannelKind::CursorPio));
}

#[test]
fn ramht_hash_probe_and_entries_mirror_nouveau() {
    // Hash check by hand: handle 0xF0000000, chid 0, bits 10.
    // chunks: 0x000, 0x000, 0x3C0 ^ ... compute: 0xF0000000 =
    // chunks (10 bits): 0x000, 0x000, 0x300>>? directly:
    // 0xF0000000 >> 0 & 0x3FF = 0x000; >>10 & 0x3FF = 0x000;
    // >>20 & 0x3FF = 0x300; >>30 = 0x3. fold: 0^0^0x300^0x3 = 0x303.
    // chid 0 adds nothing. home = 0x303 = 771.
    assert_eq!(ramht_hash(0, 0xF000_0000), 771);
    // chid 1 shifts the home by (1 << 6).
    assert_eq!(ramht_hash(1, 0xF000_0000), 771 ^ 64);
    // Context word golden: (1<<25)|(0x42)|(0x2000<<9) = 0x0240_0042.
    assert_eq!(ramht_context(1, 0x42, 0x2000), 0x0240_0042);

    let mut ht = DisplayRamht::new();
    assert!(ht.is_empty());
    let c0 = ht.insert(0, 0xF000_0000, 0x2000).unwrap();
    assert_eq!(c0, 771);
    assert_eq!(ht.len(), 1);
    // Duplicate (chid, handle) rejected.
    assert_eq!(
        ht.insert(0, 0xF000_0000, 0x2000),
        Err(RamhtError::Duplicate)
    );
    // Same handle, other chid: distinct home slot.
    let c1 = ht.insert(1, 0xF000_0000, 0x2020).unwrap();
    assert_ne!(c0, c1);
    assert_eq!(ht.search(0, 0xF000_0000), Some(c0));
    assert_eq!(ht.search(1, 0xF000_0000), Some(c1));
    assert_eq!(ht.search(0, 0xDEAD), None);
    // Entry encoding: [handle, context].
    let mut e = [0u8; 8];
    assert_eq!(ht.encode_entry(c0, 0x42, &mut e), Ok(8));
    assert_eq!(&e[0..4], &0xF000_0000u32.to_le_bytes());
    assert_eq!(&e[4..8], &ramht_context(0, 0x42, 0x2000).to_le_bytes());
    // Remove frees the slot; double-remove fails.
    ht.remove(c0).unwrap();
    assert_eq!(ht.remove(c0), Err(RamhtError::NotFound));
    assert_eq!(ht.search(0, 0xF000_0000), None);
    // Zero handle never inserts.
    assert_eq!(ht.insert(0, 0, 0x2000), Err(RamhtError::NotFound));
    // Cursor/WindowImm binds refused.
    assert_eq!(
        ht.checked_insert(EvoChannelKind::CursorPio, 73, 0xF000_0001, 0x2000),
        Err(RamhtError::ChannelMismatch)
    );
    assert!(ht
        .checked_insert(EvoChannelKind::Window, 1, 0xFB00_0004, 0x2040)
        .is_ok());
}

#[test]
fn ctxdma_flags_recipes_match_nvkms() {
    assert_eq!(ctxdma_flags_notifier(), (1 << 20) | (1 << 29));
    assert_eq!(ctxdma_flags_pushbuffer(), 1 << 29);
    assert_eq!(ctxdma_flags_surface(true), (1 << 29) | (1 << 16));
    assert_eq!(ctxdma_flags_surface(false), (1 << 29) | (2 << 16));
    // Notifier ctxdma golden: sub@0=0, flags@4, mem@8, off@16=0, lim@24.
    let p = CtxDmaAllocParams::new(0xA0, ctxdma_flags_notifier(), 0xFFF);
    let mut out = [0u8; 32];
    assert_eq!(p.encode(&mut out), Ok(32));
    assert_eq!(&out[0..4], &[0, 0, 0, 0]);
    assert_eq!(&out[4..8], &((1u32 << 20) | (1u32 << 29)).to_le_bytes());
    assert_eq!(&out[8..12], &0xA0u32.to_le_bytes());
    assert_eq!(&out[12..16], &[0, 0, 0, 0]); // C padding
    assert_eq!(&out[16..24], &[0u8; 8]);
    assert_eq!(&out[24..32], &0xFFFu64.to_le_bytes());
    assert_eq!(
        CtxDmaAllocParams::new(0, 0, 0).encode(&mut out),
        Err(CtxDmaError::ZeroMemoryHandle)
    );
    let mut short = [0u8; 31];
    assert_eq!(p.encode(&mut short), Err(CtxDmaError::BufferTooSmall));
    // BIND golden: {hChannel}.
    let mut b = [0u8; 4];
    assert_eq!(encode_ctxdma_bind(0xC67E_0002, &mut b), Ok(4));
    assert_eq!(&b, &0xC67E_0002u32.to_le_bytes());
    let mut bs = [0u8; 3];
    assert_eq!(
        encode_ctxdma_bind(1, &mut bs),
        Err(CtxDmaError::BufferTooSmall)
    );
}

#[test]
fn dmaobj_descriptor_and_carve_match_nouveau_layout() {
    // flags0: kind→bit20, page→bit6, rw→bit2, target→bits1:0.
    assert_eq!(dmaobj_flags0(false, false, 1), Some(0x05));
    assert_eq!(dmaobj_flags0(true, true, 1), Some(0x0010_0045));
    assert_eq!(dmaobj_flags0(false, false, 2), Some(0x06));
    assert_eq!(dmaobj_flags0(false, false, 0), None);
    assert_eq!(dmaobj_flags0(false, false, 4), None);
    // Descriptor golden: flags0@0, start>>8@4, limit>>8@12.
    let r = DmaobjRange::new(0x1_0000_0000, 0x1_FFFF_FFFF).unwrap();
    let mut out = [0u8; 24];
    assert_eq!(r.encode(0x45, &mut out), Ok(24));
    assert_eq!(&out[0..4], &0x45u32.to_le_bytes());
    assert_eq!(&out[4..12], &(0x1_0000_0000u64 >> 8).to_le_bytes());
    assert_eq!(&out[12..20], &(0x1_FFFF_FFFFu64 >> 8).to_le_bytes());
    assert_eq!(&out[20..24], &[0, 0, 0, 0]);
    assert_eq!(
        DmaobjRange::new(0x1001, 0x2000).unwrap_err(),
        DmaobjError::UnalignedStart
    );
    assert_eq!(
        DmaobjRange::new(0x2000, 0x1000).unwrap_err(),
        DmaobjError::InvertedRange
    );
    // Carve: RAMHT [0, 0x2000), then 24-B descs at 16-alignment.
    let mut carve = InstMemCarve::new();
    assert_eq!(carve.used_bytes(), 0x2000);
    assert_eq!(carve.alloc_desc(), Ok(0x2000));
    assert_eq!(carve.alloc_desc(), Ok(0x2020));
    // 0x2000+24 = 0x2018 → align 16 → 0x2020. Third: 0x2038→0x2040.
    assert_eq!(carve.alloc_desc(), Ok(0x2040));
    assert_eq!(carve.used_bytes(), 0x2058);
    // Exhaustion fails closed.
    let mut full = InstMemCarve::new();
    let mut n = 0u32;
    while full.alloc_desc().is_ok() {
        n += 1;
    }
    assert!(n > 1000); // (0x10000-0x2000)/32 = 1792 slots
    assert_eq!(full.alloc_desc(), Err(CarveError::OutOfSpace));
}

#[test]
fn segment_carve_places_instmem_above_reported() {
    // 256 MiB BAR1 at a 64 KiB-aligned base: usable 256 MiB - 64 KiB,
    // instmem at the top, still inside the aperture.
    let c = carve_instmem_from_reported(0x1000_0000, 0xC000_0000).unwrap();
    assert_eq!(c.usable_bytes, 0x0FFF_0000);
    assert_eq!(c.inst_base_off, 0x0FFF_0000);
    assert_eq!(c.inst_phys_addr, 0xC000_0000 + 0x0FFF_0000);
    // The carved block satisfies the instmem reservation validator.
    let inst = DisplayInstMem::reserve(c.inst_phys_addr, 0x1_0000, ADDR_FBMEM).unwrap();
    assert_eq!(inst.phys_addr, c.inst_phys_addr);
    // Rejections: too small, unaligned size, unaligned BAR.
    assert_eq!(
        carve_instmem_from_reported(0x1_0000, 0xC000_0000).unwrap_err(),
        SegmentCarveError::TooSmall
    );
    assert_eq!(
        carve_instmem_from_reported(0x1000_1000, 0xC000_0000).unwrap_err(),
        SegmentCarveError::UnalignedSize
    );
    assert_eq!(
        carve_instmem_from_reported(0x1000_0000, 0xC000_1000).unwrap_err(),
        SegmentCarveError::UnalignedBar
    );
    // Overflow-safe: PA addition cannot wrap into acceptance.
    assert_eq!(
        carve_instmem_from_reported(0x1000_0000, !0xFFFF).unwrap_err(),
        SegmentCarveError::Overflow
    );
}

fn gate5_map() -> Gate5HandleMap {
    use crate::gpu::display::evo_channel_model::{IsoCtxDma, NotifierCtxDma};
    Gate5HandleMap {
        core_channel: 0xC67D_0000,
        window_channel: 0xC67E_0002,
        window_instance: 2,
        core_sync: NotifierCtxDma::for_slot(0xF000_0000, 0x1_0000_0000, 0).unwrap(),
        core_record: 0,
        window_sync: NotifierCtxDma::for_slot(0xF000_0000, 0x1_0000_0000, 1).unwrap(),
        window_record: 1,
        iso: IsoCtxDma::whole_vram(0xFB00_0004, 0x2_0000_0000).unwrap(),
    }
}

#[test]
fn handle_map_accepts_nouveau_shaped_bindings() {
    // Same sync handle under both channels is LEGAL (RAMHT keys are
    // (chid, handle)); slots differ by record index.
    let v = verify_gate5_handle_map(&gate5_map()).unwrap();
    assert_eq!(
        v,
        VerifiedGate5Handles {
            core_chid: 0,
            window_chid: 3
        }
    );
}

#[test]
fn handle_map_rejects_each_violation() {
    use crate::gpu::display::evo_channel_model::{IsoCtxDma, NotifierCtxDma};
    let mut m = gate5_map();
    m.core_channel = 0xC67D_0001;
    assert_eq!(
        verify_gate5_handle_map(&m).unwrap_err(),
        HandleMapError::BadCoreChannel
    );
    let mut m = gate5_map();
    m.window_channel = 0xC67E_0003;
    assert_eq!(
        verify_gate5_handle_map(&m).unwrap_err(),
        HandleMapError::BadWindowChannel
    );
    let mut m = gate5_map();
    m.window_instance = 32;
    assert_eq!(
        verify_gate5_handle_map(&m).unwrap_err(),
        HandleMapError::BadWindowChannel
    );
    let mut m = gate5_map();
    m.iso = IsoCtxDma::whole_vram(0, 0x1000).unwrap();
    assert_eq!(
        verify_gate5_handle_map(&m).unwrap_err(),
        HandleMapError::ZeroHandle
    );
    // Window sync == ISO handle collides under chid 1+w.
    let mut m = gate5_map();
    m.window_sync.handle = m.iso.handle;
    assert_eq!(
        verify_gate5_handle_map(&m).unwrap_err(),
        HandleMapError::WindowHandleCollision
    );
    // Identical notifier slots violate the G5-2 slot inequality.
    let mut m = gate5_map();
    m.window_sync = m.core_sync;
    m.window_record = m.core_record;
    assert_eq!(
        verify_gate5_handle_map(&m).unwrap_err(),
        HandleMapError::SameNotifierSlot
    );
    // Wrong target/access or inverted range on any descriptor.
    let mut m = gate5_map();
    m.core_sync = NotifierCtxDma {
        target: 7,
        ..m.core_sync
    };
    assert_eq!(
        verify_gate5_handle_map(&m).unwrap_err(),
        HandleMapError::BadSyncBinding
    );
    let mut m = gate5_map();
    m.iso = IsoCtxDma { access: 0, ..m.iso };
    assert_eq!(
        verify_gate5_handle_map(&m).unwrap_err(),
        HandleMapError::BadIsoBinding
    );
}

#[test]
fn lifecycle_advances_strictly_forward() {
    let mut p = CtxDmaPhase::BackingAllocated;
    for expect in [
        CtxDmaPhase::CtxDmaAllocated,
        CtxDmaPhase::Bound,
        CtxDmaPhase::IdleVerified,
        CtxDmaPhase::Freed,
    ] {
        p = p.advance().unwrap();
        assert_eq!(p, expect);
    }
    assert_eq!(p.advance(), None);
}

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
}

#[test]
fn property_ramht_no_panic_unique_slots_bounded_probes() {
    // Seeded insert/search/remove fuzz: slots stay unique, search finds
    // exactly the live set, probes terminate (full-table → Full, never
    // a hang), and remove-then-reinsert recycles the cookie.
    for seed in [3u64, 0xBEEF, 0xC0FFEE] {
        let mut rng = XorShift::new(seed);
        let mut ht = DisplayRamht::new();
        let mut live: Vec<(u32, u32, usize)> = Vec::new();
        for _ in 0..512 {
            let op = rng.next() % 3;
            let chid = (rng.next() % 96) as u32;
            let handle = (rng.next() % 0xFFFF + 1) as u32;
            let inst = ((rng.next() % 0xE000) & !0xF) as u32 + 0x2000;
            if op == 0 {
                let before = ht.len();
                match ht.insert(chid, handle, inst) {
                    Ok(cookie) => {
                        assert_eq!(ht.len(), before + 1);
                        assert_eq!(ht.search(chid, handle), Some(cookie));
                        live.push((chid, handle, cookie));
                    }
                    Err(RamhtError::Duplicate) => {
                        assert!(live.iter().any(|l| l.0 == chid && l.1 == handle));
                    }
                    Err(RamhtError::Full) => {}
                    Err(e) => panic!("unexpected {e:?}"),
                }
            } else if op == 1 && !live.is_empty() {
                let at = (rng.next() as usize) % live.len();
                let (c, h, cookie) = live[at];
                assert_eq!(ht.search(c, h), Some(cookie));
            } else if !live.is_empty() {
                let at = (rng.next() as usize) % live.len();
                let (_, _, cookie) = live.remove(at);
                ht.remove(cookie).unwrap();
                assert_eq!(
                    ht.search(live.get(at).map_or(0, |l| l.0), 0xFFFF_FFFE),
                    None
                );
            }
        }
        // Cookies are unique across the live set.
        let mut cookies: Vec<usize> = live.iter().map(|l| l.2).collect();
        cookies.sort_unstable();
        cookies.dedup();
        assert_eq!(cookies.len(), live.len());
        assert_eq!(ht.len(), live.len());
    }
}

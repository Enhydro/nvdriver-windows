//! Deterministic differential fuzz coverage for the pure MDL/ADL -> SG
//! adapter (DMA wiring spec step 3).
//!
//! Random fragmented/contiguous PFN arrays are mapped through the adapter
//! and checked page-by-page against a direct `PFN * 4 KiB` oracle, with
//! MDL/non-contiguous-ADL/contiguous-ADL equivalence and exact coverage.

use nv_win_core::gpu::chip_arch::ArchFamily;
use nv_win_core::gpu::dma_sg_iommu_model::{
    adapter::{
        map_adl_into_gmmu, map_mdl_pfns_into_gmmu, AdlDescriptor, AdlPages, DmaMapParams,
        MdlPfnArray,
    },
    lookup_sg_va, DmaMask, PAGE_4K,
};
use nv_win_core::gpu::gmmu_ga10x::{EntryWrite, PageTableBuilder, PdeAperture};

const ARENA_WORDS: usize = 64 * 512;
const WRITE_SLOTS: usize = 512;
const ADAPTER_VA: u64 = 0x8000_0000;
const MAX_TEST_PAGES: usize = 80;

struct XorShift(u64);

impl XorShift {
    fn new(seed: u64) -> Self {
        Self(seed)
    }

    fn next(&mut self) -> u64 {
        let mut value = self.0;
        value ^= value << 13;
        value ^= value >> 7;
        value ^= value << 17;
        self.0 = value;
        value
    }

    fn below(&mut self, bound: usize) -> usize {
        (self.next() as usize) % bound
    }
}

fn empty_writes() -> [EntryWrite; WRITE_SLOTS] {
    [EntryWrite {
        offset: 0,
        value: 0,
    }; WRITE_SLOTS]
}

fn builder(arena: &mut [u64]) -> PageTableBuilder<'_> {
    PageTableBuilder::new(arena, 0x1_0000_0000, PdeAperture::SystemCoherent).expect("arena")
}

fn fill_random_pfns(rng: &mut XorShift, pfns: &mut [u64]) {
    let base = 0x1_0000 + rng.below(0x1000) as u64;
    let mut previous = 0u64;
    for (index, pfn) in pfns.iter_mut().enumerate() {
        if index > 0 && rng.below(3) != 0 {
            *pfn = previous + 1;
        } else {
            *pfn = base + (index as u64) * 0x2000 + rng.below(0x10) as u64;
        }
        previous = *pfn;
    }
}

fn assert_page_oracle(pfns: &[u64], builder: &PageTableBuilder<'_>) {
    let byte_count = (pfns.len() as u64) * PAGE_4K;
    for (index, pfn) in pfns.iter().enumerate() {
        let va = ADAPTER_VA + (index as u64) * PAGE_4K;
        let (pa, remaining) = lookup_sg_va(builder, va).expect("mapped page");
        assert_eq!(pa, pfn * PAGE_4K);
        assert!(remaining >= PAGE_4K);
    }
    let (last_pa, _) = lookup_sg_va(builder, ADAPTER_VA + byte_count - 1).expect("mapped tail");
    assert_eq!(last_pa, pfns[pfns.len() - 1] * PAGE_4K + PAGE_4K - 1);
}

#[test]
fn fuzz_dma_adapter_pfn_page_oracles() {
    let mut rng = XorShift::new(0xD0_00AD_0003);
    let params = DmaMapParams {
        family: ArchFamily::Ampere,
        sysmem: true,
        mask: DmaMask::from_bits(48).expect("mask"),
        coherent: true,
    };

    for iteration in 0..48 {
        let count = 1 + rng.below(MAX_TEST_PAGES);
        let mut pfns = [0u64; MAX_TEST_PAGES];
        fill_random_pfns(&mut rng, &mut pfns[..count]);
        let byte_count = (count as u64) * PAGE_4K;

        let mut arena_mdl = vec![0u64; ARENA_WORDS];
        let mut arena_adl = vec![0u64; ARENA_WORDS];
        let mut writes_mdl = empty_writes();
        let mut writes_adl = empty_writes();

        let mdl = MdlPfnArray {
            pfns: &pfns[..count],
            byte_offset: 0,
            byte_count,
        };
        let mut mdl_builder = builder(&mut arena_mdl);
        let mapped_mdl =
            map_mdl_pfns_into_gmmu(mdl, params, &mut mdl_builder, ADAPTER_VA, &mut writes_mdl)
                .expect("mdl map");
        assert_eq!(mapped_mdl.total_bytes, byte_count);
        assert_page_oracle(&pfns[..count], &mdl_builder);

        let adl = AdlDescriptor {
            page_count: count as u32,
            pages: AdlPages::NonContiguous {
                pages: &pfns[..count],
            },
        };
        let mut adl_builder = builder(&mut arena_adl);
        let mapped_adl =
            map_adl_into_gmmu(adl, params, &mut adl_builder, ADAPTER_VA, &mut writes_adl)
                .expect("adl map");
        assert_eq!(mapped_mdl, mapped_adl, "iteration {iteration}");
        assert_eq!(
            writes_mdl[..mapped_mdl.write_count],
            writes_adl[..mapped_adl.write_count]
        );
        assert_page_oracle(&pfns[..count], &adl_builder);
    }

    // Contiguous ADL form must match the MDL form across 2 MiB boundaries.
    for pages in [17usize, 64, 513, 528] {
        let mut pfns = [0u64; 528];
        for (index, pfn) in pfns[..pages].iter_mut().enumerate() {
            *pfn = 0x4_0000 + index as u64;
        }
        let byte_count = (pages as u64) * PAGE_4K;
        let mut arena_mdl = vec![0u64; ARENA_WORDS];
        let mut arena_adl = vec![0u64; ARENA_WORDS];
        let mut writes_mdl = empty_writes();
        let mut writes_adl = empty_writes();
        let mut mdl_builder = builder(&mut arena_mdl);
        let mapped_mdl = map_mdl_pfns_into_gmmu(
            MdlPfnArray {
                pfns: &pfns[..pages],
                byte_offset: 0,
                byte_count,
            },
            params,
            &mut mdl_builder,
            ADAPTER_VA,
            &mut writes_mdl,
        )
        .expect("contiguous mdl map");
        let mut adl_builder = builder(&mut arena_adl);
        let mapped_adl = map_adl_into_gmmu(
            AdlDescriptor {
                page_count: pages as u32,
                pages: AdlPages::Contiguous {
                    base_page_number: pfns[0],
                },
            },
            params,
            &mut adl_builder,
            ADAPTER_VA,
            &mut writes_adl,
        )
        .expect("contiguous adl map");
        assert_eq!(mapped_mdl, mapped_adl);
        assert_eq!(
            writes_mdl[..mapped_mdl.write_count],
            writes_adl[..mapped_adl.write_count]
        );
    }
}

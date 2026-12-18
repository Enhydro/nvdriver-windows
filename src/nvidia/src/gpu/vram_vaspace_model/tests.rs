use super::*;
use crate::gpu::gmmu_ga10x::{EntryWrite, PageTableBuilder, PdeAperture};
use crate::gpu::vidmm_model::SegmentKind as VidMmKind;

include!("tests/segment_allocator.rs");
include!("tests/scanout_surface.rs");
include!("tests/reservations.rs");
include!("tests/reserve_sets.rs");

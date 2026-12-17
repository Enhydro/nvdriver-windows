//! Registration planner pin: format, alignment, null address, and range
//! refusals (`[V]` host/core only).

use super::support::*;
use nv_win_core::gpu::display::flip_chain_model::FlipChainError;
use nv_win_core::gpu::display::present_model::PresentFormat;
use nv_win_core::gpu::display::scanout_presenter::{PresenterError, ScanoutPresenter};
use nv_win_core::gpu::vram_vaspace_model::{
    AllocError, AllocationHandle, PhysicalSegmentKind, ScanoutAlloc, ScanoutArch, ScanoutGeometry,
    ScanoutLayout,
};

fn registration_alloc() -> ScanoutAlloc {
    let geometry = ScanoutGeometry {
        width: 1920,
        height: 1080,
        bytes_per_pixel: 4,
        pitch_bytes: PITCH,
        layout: ScanoutLayout::Pitch,
    };
    let handle = AllocationHandle {
        id: 1,
        kind: PhysicalSegmentKind::VramInvisible,
        base: buf_pa(0),
        size: FRAME,
        pinned: true,
        evictable: false,
    };
    ScanoutAlloc::bind(ScanoutArch::Ampere, &handle, geometry).unwrap()
}

#[test]
fn registration_planner_enforces_format_alignment_and_range() {
    let alloc = registration_alloc();
    assert_eq!(
        ScanoutPresenter::plan_registration_backing(
            &alloc,
            buf_pa(0),
            buf_va(0),
            PresentFormat::X8R8G8B8,
        )
        .unwrap_err(),
        PresenterError::Chain(FlipChainError::UnsupportedFormat)
    );
    assert_eq!(
        ScanoutPresenter::plan_registration_backing(
            &alloc,
            buf_pa(0),
            buf_va(0) + 512,
            PresentFormat::B8G8R8A8,
        )
        .unwrap_err(),
        PresenterError::Alloc(AllocError::InvalidAlignment)
    );
    assert_eq!(
        ScanoutPresenter::plan_registration_backing(&alloc, buf_pa(0), 0, PresentFormat::B8G8R8A8,)
            .unwrap_err(),
        PresenterError::Chain(FlipChainError::NullAddress)
    );
    assert_eq!(
        ScanoutPresenter::plan_registration_backing(
            &alloc,
            buf_pa(0) + 1024,
            buf_va(0),
            PresentFormat::B8G8R8A8,
        )
        .unwrap_err(),
        PresenterError::Alloc(AllocError::OutOfRange)
    );
    assert!(ScanoutPresenter::plan_registration_backing(
        &alloc,
        buf_pa(0),
        buf_va(0),
        PresentFormat::B8G8R8A8,
    )
    .is_ok());
}

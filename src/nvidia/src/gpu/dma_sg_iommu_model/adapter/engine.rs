//! Streaming extent chunking and coalesced GMMU mapping for the MDL/ADL
//! adapter (DMA wiring spec step 3).
//!
//! Pages are grouped into contiguous physical runs and pushed through
//! [`ScatterGatherList::push`] in `<= MAX_SG_EXTENTS` chunks, coalesced with
//! [`coalesce_sg_runs`], and mapped via [`map_sg_into_gmmu`]. A validation
//! pass runs before any builder mutation so mask/range/page errors fail
//! closed.

use super::super::{
    coalesce_sg_runs, map_sg_into_gmmu, CoalescedSpan, DmaError, EntryWrite, MappedSg, PageSize,
    PageTableBuilder, ScatterGatherList, GPU_VA_WINDOW, MAX_COALESCED_SPANS, MAX_SEG_BYTES,
    MAX_SG_EXTENTS, PAGE_4K, SPAN_2M, SPAN_64K,
};
use super::DmaMapParams;

const _: () = assert!(SPAN_2M <= MAX_SEG_BYTES);

fn validate_va_window(page_count: u64, va_base: u64) -> Result<u64, DmaError> {
    if page_count == 0 {
        return Err(DmaError::ZeroLength);
    }
    let total_bytes = page_count
        .checked_mul(PAGE_4K)
        .ok_or(DmaError::AddressOverflow)?;
    if (va_base & (PAGE_4K - 1)) != 0 {
        return Err(DmaError::Misaligned);
    }
    let va_end = va_base
        .checked_add(total_bytes)
        .ok_or(DmaError::AddressOverflow)?;
    if va_end > GPU_VA_WINDOW {
        return Err(DmaError::ExceedsDmaMask);
    }
    Ok(total_bytes)
}

fn flush_chunk<C>(sg: &mut ScatterGatherList, on_chunk: &mut C) -> Result<(), DmaError>
where
    C: FnMut(&mut ScatterGatherList) -> Result<(), DmaError>,
{
    if !sg.is_empty() {
        on_chunk(sg)?;
        *sg = ScatterGatherList::empty();
    }
    Ok(())
}

fn push_and_flush_extent<C>(
    sg: &mut ScatterGatherList,
    base: u64,
    len: u64,
    params: DmaMapParams,
    on_chunk: &mut C,
) -> Result<(), DmaError>
where
    C: FnMut(&mut ScatterGatherList) -> Result<(), DmaError>,
{
    sg.push(base, len, params.family, params.sysmem, params.mask)?;
    flush_chunk(sg, on_chunk)
}

/// Split one contiguous run at 2 MiB alignment boundaries. Each chunk then
/// coalesces to at most `MAX_COALESCED_SPANS` spans: sub-2 MiB head/tail
/// pieces are flushed alone (<= 60 low-level spans), while full 2 MiB pieces
/// are grouped up to `MAX_SG_EXTENTS` per chunk (one M2 span each).
fn push_contiguous_run<C>(
    sg: &mut ScatterGatherList,
    mut base: u64,
    mut remaining: u64,
    params: DmaMapParams,
    on_chunk: &mut C,
) -> Result<(), DmaError>
where
    C: FnMut(&mut ScatterGatherList) -> Result<(), DmaError>,
{
    let offset = base & (SPAN_2M - 1);
    if offset != 0 {
        let head = remaining.min(SPAN_2M - offset);
        push_and_flush_extent(sg, base, head, params, on_chunk)?;
        base += head;
        remaining -= head;
    }
    while remaining >= SPAN_2M {
        if sg.len() == MAX_SG_EXTENTS {
            flush_chunk(sg, on_chunk)?;
        }
        sg.push(base, SPAN_2M, params.family, params.sysmem, params.mask)?;
        base += SPAN_2M;
        remaining -= SPAN_2M;
    }
    flush_chunk(sg, on_chunk)?;
    if remaining > 0 {
        push_and_flush_extent(sg, base, remaining, params, on_chunk)?;
    }
    Ok(())
}

/// Walk `page_count` 4 KiB pages via `phys_of`, coalescing adjacent PFNs into
/// contiguous runs and feeding bounded [`ScatterGatherList`] chunks to
/// `on_chunk`.
fn stream_extent_chunks<F, C>(
    page_count: u64,
    params: DmaMapParams,
    phys_of: &mut F,
    on_chunk: &mut C,
) -> Result<(), DmaError>
where
    F: FnMut(u64) -> Result<u64, DmaError>,
    C: FnMut(&mut ScatterGatherList) -> Result<(), DmaError>,
{
    let mut sg = ScatterGatherList::empty();
    let mut run_base = 0u64;
    let mut run_len = 0u64;
    let mut have_run = false;

    for index in 0..page_count {
        let phys = phys_of(index)?;
        if !have_run {
            run_base = phys;
            run_len = PAGE_4K;
            have_run = true;
            continue;
        }
        if run_base.checked_add(run_len) == Some(phys) {
            run_len += PAGE_4K;
        } else {
            push_contiguous_run(&mut sg, run_base, run_len, params, on_chunk)?;
            run_base = phys;
            run_len = PAGE_4K;
        }
    }
    if have_run {
        push_contiguous_run(&mut sg, run_base, run_len, params, on_chunk)?;
    }
    flush_chunk(&mut sg, on_chunk)?;
    Ok(())
}

/// Keep the PTE page size valid for both physical and current VA alignment;
/// downgrade a huge/big span rather than corrupting the VA window.
fn effective_page_size(span: CoalescedSpan, current_va: u64) -> PageSize {
    match span.page_size {
        PageSize::M2 if (current_va & (SPAN_2M - 1)) == 0 => PageSize::M2,
        PageSize::M2 | PageSize::K64 if (current_va & (SPAN_64K - 1)) == 0 => PageSize::K64,
        _ => PageSize::K4,
    }
}

struct MapState<'a, 'b> {
    builder: &'a mut PageTableBuilder<'b>,
    coherent: bool,
    out_writes: &'a mut [EntryWrite],
    current_va: u64,
    write_offset: usize,
    span_count: usize,
}

impl<'a, 'b> MapState<'a, 'b> {
    fn new(
        builder: &'a mut PageTableBuilder<'b>,
        coherent: bool,
        va_base: u64,
        out_writes: &'a mut [EntryWrite],
    ) -> Self {
        Self {
            builder,
            coherent,
            out_writes,
            current_va: va_base,
            write_offset: 0,
            span_count: 0,
        }
    }

    fn map_span(&mut self, span: CoalescedSpan) -> Result<(), DmaError> {
        let effective = effective_page_size(span, self.current_va);
        let adjusted = CoalescedSpan::new(span.phys_base, span.len, effective);
        let out = self
            .out_writes
            .get_mut(self.write_offset..)
            .ok_or(DmaError::BufferTooSmall)?;
        let mapped = map_sg_into_gmmu(
            self.builder,
            self.current_va,
            &[adjusted],
            self.coherent,
            out,
        )?;
        self.write_offset += mapped.write_count;
        self.span_count += 1;
        self.current_va = self
            .current_va
            .checked_add(span.len)
            .ok_or(DmaError::AddressOverflow)?;
        Ok(())
    }

    fn map_chunk(&mut self, sg: &mut ScatterGatherList) -> Result<(), DmaError> {
        let mut spans = [CoalescedSpan::new(0, PAGE_4K, PageSize::K4); MAX_COALESCED_SPANS];
        let span_total = coalesce_sg_runs(sg, &mut spans)?;
        for span in spans.iter().take(span_total) {
            self.map_span(*span)?;
        }
        Ok(())
    }
}

pub(super) fn map_pages_into_gmmu<F>(
    page_count: u64,
    params: DmaMapParams,
    phys_of: &mut F,
    builder: &mut PageTableBuilder<'_>,
    va_base: u64,
    out_writes: &mut [EntryWrite],
) -> Result<MappedSg, DmaError>
where
    F: FnMut(u64) -> Result<u64, DmaError>,
{
    let total_bytes = validate_va_window(page_count, va_base)?;

    // Validation pass: fail closed on any bad page/mask/range before
    // touching the GMMU builder.
    let mut noop = |_sg: &mut ScatterGatherList| -> Result<(), DmaError> { Ok(()) };
    stream_extent_chunks(page_count, params, phys_of, &mut noop)?;

    let mut state = MapState::new(builder, params.coherent, va_base, out_writes);
    stream_extent_chunks(page_count, params, phys_of, &mut |sg| state.map_chunk(sg))?;
    Ok(MappedSg {
        va_base,
        total_bytes,
        span_count: state.span_count,
        write_count: state.write_offset,
    })
}

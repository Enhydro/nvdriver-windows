//! DDI wrappers for state tracking and command recording.
//!
//! Create* for blend/depth/rasterizer/sampler/layout/query stays `E_NOTIMPL`:
//! those argument structs are not in `create_resource_probe.measured.txt`.
//! Destroy* uses the 16-byte private blob written by `state::create_*`.
//! Draw and Present record a command and return `S_OK` when the stream accepts
//! it. Nothing is submitted to a GPU.

use crate::abi::{DxgiDdiArgPresent, HDevice, E_FAIL, E_INVALIDARG, E_OUTOFMEMORY, S_OK};
use crate::cmdstream::{
    CmdStream, StreamError, REC_CONSTANT_BUFFERS, REC_DRAW, REC_DRAW_INDEXED, REC_INDEX_BUFFER,
    REC_PRESENT, REC_RENDER_TARGETS, REC_SAMPLERS, REC_SCISSORS, REC_SHADER_RESOURCES,
    REC_TOPOLOGY, REC_VERTEX_BUFFERS, REC_VIEWPORTS,
};
use crate::state::{
    destroy_blend, destroy_depth, destroy_layout, destroy_query, destroy_rasterizer,
    destroy_sampler, IndexBind, ObjectStore, PipelineTracker, Scissor, Viewport,
};
use std::sync::Mutex;

const STREAM: usize = 1024;
const SLOTS: usize = 4;

struct Runtime {
    tracker: PipelineTracker,
    stream: CmdStream<STREAM>,
    objects: ObjectStore,
}

impl Runtime {
    const fn new() -> Self {
        Self {
            tracker: PipelineTracker::new(),
            stream: CmdStream::new(),
            objects: ObjectStore::new(),
        }
    }

    fn reset(&mut self) {
        self.tracker.clear();
        self.stream.reset();
        self.objects.reset();
    }
}

struct Slot {
    addr: usize,
    runtime: Runtime,
}

static DEVICES: Mutex<[Slot; SLOTS]> = Mutex::new([
    Slot {
        addr: 0,
        runtime: Runtime::new(),
    },
    Slot {
        addr: 0,
        runtime: Runtime::new(),
    },
    Slot {
        addr: 0,
        runtime: Runtime::new(),
    },
    Slot {
        addr: 0,
        runtime: Runtime::new(),
    },
]);

fn lock() -> std::sync::MutexGuard<'static, [Slot; SLOTS]> {
    DEVICES.lock().unwrap_or_else(|err| err.into_inner())
}

pub(crate) fn register(device: HDevice) -> i32 {
    if device.is_null() {
        return E_INVALIDARG;
    }
    let addr = device as usize;
    let mut slots = lock();
    if let Some(slot) = slots.iter_mut().find(|slot| slot.addr == addr) {
        slot.runtime.reset();
        return S_OK;
    }
    let Some(slot) = slots.iter_mut().find(|slot| slot.addr == 0) else {
        return E_FAIL;
    };
    slot.addr = addr;
    slot.runtime.reset();
    S_OK
}

pub(crate) fn unregister(device: HDevice) {
    if device.is_null() {
        return;
    }
    let addr = device as usize;
    let mut slots = lock();
    if let Some(slot) = slots.iter_mut().find(|slot| slot.addr == addr) {
        slot.addr = 0;
        slot.runtime.reset();
    }
}

fn with_runtime<R>(device: HDevice, f: impl FnOnce(&mut Runtime) -> R) -> Result<R, i32> {
    if device.is_null() {
        return Err(E_INVALIDARG);
    }
    let addr = device as usize;
    let mut slots = lock();
    let Some(slot) = slots.iter_mut().find(|slot| slot.addr == addr) else {
        return Err(E_INVALIDARG);
    };
    Ok(f(&mut slot.runtime))
}

fn map_stream(err: StreamError) -> i32 {
    match err {
        StreamError::Full => E_OUTOFMEMORY,
        _ => E_FAIL,
    }
}

fn destroy_handle(
    device: HDevice,
    handle: *mut core::ffi::c_void,
    destroy: fn(&mut ObjectStore, &mut [u8]) -> i32,
) -> i32 {
    if handle.is_null() {
        return E_INVALIDARG;
    }
    let mut bytes = [0u8; 16];
    unsafe {
        core::ptr::copy_nonoverlapping(handle.cast::<u8>(), bytes.as_mut_ptr(), 16);
    }
    let status = match with_runtime(device, |runtime| destroy(&mut runtime.objects, &mut bytes)) {
        Ok(status) => status,
        Err(status) => status,
    };
    if status == S_OK {
        unsafe { core::ptr::write_bytes(handle.cast::<u8>(), 0, 16) };
    }
    status
}

pub(crate) unsafe extern "system" fn destroy_blend_state(
    device: HDevice,
    handle: *mut core::ffi::c_void,
) -> i32 {
    destroy_handle(device, handle, destroy_blend)
}

pub(crate) unsafe extern "system" fn destroy_depth_stencil_state(
    device: HDevice,
    handle: *mut core::ffi::c_void,
) -> i32 {
    destroy_handle(device, handle, destroy_depth)
}

pub(crate) unsafe extern "system" fn destroy_rasterizer_state(
    device: HDevice,
    handle: *mut core::ffi::c_void,
) -> i32 {
    destroy_handle(device, handle, destroy_rasterizer)
}

pub(crate) unsafe extern "system" fn destroy_sampler_state(
    device: HDevice,
    handle: *mut core::ffi::c_void,
) -> i32 {
    destroy_handle(device, handle, destroy_sampler)
}

pub(crate) unsafe extern "system" fn destroy_element_layout(
    device: HDevice,
    handle: *mut core::ffi::c_void,
) -> i32 {
    destroy_handle(device, handle, destroy_layout)
}

pub(crate) unsafe extern "system" fn destroy_query_state(
    device: HDevice,
    handle: *mut core::ffi::c_void,
) -> i32 {
    destroy_handle(device, handle, destroy_query)
}

pub(crate) unsafe extern "system" fn set_topology(device: HDevice, topology: u32) -> i32 {
    match with_runtime(device, |runtime| {
        if runtime.tracker.set_topology(topology) != S_OK {
            return E_INVALIDARG;
        }
        match runtime.stream.push(REC_TOPOLOGY, &topology.to_le_bytes()) {
            Ok(()) => S_OK,
            Err(err) => {
                runtime.tracker.set_topology(0);
                map_stream(err)
            }
        }
    }) {
        Ok(status) => status,
        Err(status) => status,
    }
}

pub(crate) unsafe extern "system" fn set_viewports(
    device: HDevice,
    count: u32,
    _clear: u32,
    viewports: *const f32,
) -> i32 {
    if count > 16 || (count > 0 && viewports.is_null()) {
        return E_INVALIDARG;
    }
    match with_runtime(device, |runtime| {
        for index in 0..count as usize {
            let viewport = read_viewport(viewports, index);
            if !crate::state::viewport_ok(&viewport) {
                return E_INVALIDARG;
            }
        }
        let payload_len = 2 + (count as usize) * 24;
        let start = match runtime.stream.reserve(REC_VIEWPORTS, payload_len) {
            Ok(start) => start,
            Err(err) => return map_stream(err),
        };
        let count_bytes = (count as u16).to_le_bytes();
        if runtime.stream.write_at(start, &count_bytes).is_err() {
            return E_FAIL;
        }
        for index in 0..count as usize {
            let viewport = read_viewport(viewports, index);
            let at = start + 2 + index * 24;
            if write_viewport(&mut runtime.stream, at, &viewport).is_err() {
                return E_FAIL;
            }
            if runtime
                .tracker
                .set_viewport_n(index, viewport, count as usize)
                != S_OK
            {
                return E_INVALIDARG;
            }
        }
        if count == 0 && runtime.tracker.set_viewports(&[]) != S_OK {
            return E_FAIL;
        }
        runtime.stream.commit(start + payload_len);
        S_OK
    }) {
        Ok(status) => status,
        Err(status) => status,
    }
}

fn read_viewport(viewports: *const f32, index: usize) -> Viewport {
    unsafe {
        let base = viewports.add(index * 6);
        Viewport {
            x: base.read_unaligned(),
            y: base.add(1).read_unaligned(),
            width: base.add(2).read_unaligned(),
            height: base.add(3).read_unaligned(),
            min_depth: base.add(4).read_unaligned(),
            max_depth: base.add(5).read_unaligned(),
        }
    }
}

fn write_viewport(
    stream: &mut CmdStream<STREAM>,
    at: usize,
    viewport: &Viewport,
) -> Result<(), StreamError> {
    stream.write_at(at, &viewport.x.to_le_bytes())?;
    stream.write_at(at + 4, &viewport.y.to_le_bytes())?;
    stream.write_at(at + 8, &viewport.width.to_le_bytes())?;
    stream.write_at(at + 12, &viewport.height.to_le_bytes())?;
    stream.write_at(at + 16, &viewport.min_depth.to_le_bytes())?;
    stream.write_at(at + 20, &viewport.max_depth.to_le_bytes())
}

pub(crate) unsafe extern "system" fn set_scissor_rects(
    device: HDevice,
    count: u32,
    _clear: u32,
    rects: *const i32,
) -> i32 {
    if count > 16 || (count > 0 && rects.is_null()) {
        return E_INVALIDARG;
    }
    match with_runtime(device, |runtime| {
        let payload_len = 2 + (count as usize) * 16;
        let start = match runtime.stream.reserve(REC_SCISSORS, payload_len) {
            Ok(start) => start,
            Err(err) => return map_stream(err),
        };
        let count_bytes = (count as u16).to_le_bytes();
        if runtime.stream.write_at(start, &count_bytes).is_err() {
            return E_FAIL;
        }
        for index in 0..count as usize {
            let scissor = unsafe {
                let base = rects.add(index * 4);
                Scissor {
                    left: base.read_unaligned(),
                    top: base.add(1).read_unaligned(),
                    right: base.add(2).read_unaligned(),
                    bottom: base.add(3).read_unaligned(),
                }
            };
            let at = start + 2 + index * 16;
            if runtime
                .stream
                .write_at(at, &scissor.left.to_le_bytes())
                .is_err()
                || runtime
                    .stream
                    .write_at(at + 4, &scissor.top.to_le_bytes())
                    .is_err()
                || runtime
                    .stream
                    .write_at(at + 8, &scissor.right.to_le_bytes())
                    .is_err()
                || runtime
                    .stream
                    .write_at(at + 12, &scissor.bottom.to_le_bytes())
                    .is_err()
            {
                return E_FAIL;
            }
            if runtime
                .tracker
                .set_scissor_n(index, scissor, count as usize)
                != S_OK
            {
                return E_INVALIDARG;
            }
        }
        if count == 0 {
            let _ = runtime.tracker.set_scissors(0);
        }
        runtime.stream.commit(start + payload_len);
        S_OK
    }) {
        Ok(status) => status,
        Err(status) => status,
    }
}

pub(crate) unsafe extern "system" fn set_render_targets(
    device: HDevice,
    _views: *const *mut core::ffi::c_void,
    count: u32,
    _clear: u32,
    _depth: *mut core::ffi::c_void,
) -> i32 {
    if count > 8 {
        return E_INVALIDARG;
    }
    let mut payload = [0u8; 2];
    payload[0] = count as u8;
    record_simple(device, REC_RENDER_TARGETS, &payload, |tracker| {
        tracker.set_render_targets(count as usize)
    })
}

pub(crate) unsafe extern "system" fn set_index_buffer(
    device: HDevice,
    _buffer: *mut core::ffi::c_void,
    format: u32,
    offset: u32,
) -> i32 {
    let mut payload = [0u8; 8];
    payload[0..4].copy_from_slice(&format.to_le_bytes());
    payload[4..8].copy_from_slice(&offset.to_le_bytes());
    record_simple(device, REC_INDEX_BUFFER, &payload, |tracker| {
        tracker.set_index_buffer(IndexBind { format })
    })
}

pub(crate) unsafe extern "system" fn set_vertex_buffers(
    device: HDevice,
    start: u32,
    count: u32,
    _buffers: *const *mut core::ffi::c_void,
    strides: *const u32,
    _offsets: *const u32,
) -> i32 {
    if count > 32 || (count > 0 && strides.is_null()) {
        return E_INVALIDARG;
    }
    let mut payload = [0u8; 4 + 32 * 4];
    payload[0..2].copy_from_slice(&(start as u16).to_le_bytes());
    payload[2..4].copy_from_slice(&(count as u16).to_le_bytes());
    for index in 0..count as usize {
        let stride = unsafe { strides.add(index).read_unaligned() };
        if stride == 0 || stride > 2048 {
            return E_INVALIDARG;
        }
        let at = 4 + index * 4;
        payload[at..at + 4].copy_from_slice(&stride.to_le_bytes());
    }
    let len = 4 + (count as usize) * 4;
    record_simple(device, REC_VERTEX_BUFFERS, &payload[..len], |tracker| {
        let mut binds = [crate::state::VertexBind { stride: 1 }; 32];
        for index in 0..count as usize {
            binds[index].stride = u32::from_le_bytes(
                payload[4 + index * 4..8 + index * 4]
                    .try_into()
                    .unwrap_or([0; 4]),
            );
        }
        tracker.set_vertex_buffers(start, &binds[..count as usize])
    })
}

fn range_record(
    device: HDevice,
    kind: u16,
    stage: u8,
    start: u32,
    count: u32,
    buffers: *const *mut core::ffi::c_void,
    apply: fn(&mut PipelineTracker, u32, u32, usize) -> i32,
) -> i32 {
    if count > 128 || (count > 0 && buffers.is_null()) {
        return E_INVALIDARG;
    }
    let mut payload = [0u8; 4];
    payload[0] = stage;
    payload[1] = start as u8;
    payload[2..4].copy_from_slice(&(count as u16).to_le_bytes());
    record_simple(device, kind, &payload, |tracker| {
        apply(tracker, u32::from(stage), start, count as usize)
    })
}

pub(crate) unsafe extern "system" fn vs_set_constant_buffers(
    device: HDevice,
    start: u32,
    count: u32,
    buffers: *const *mut core::ffi::c_void,
) -> i32 {
    range_record(
        device,
        REC_CONSTANT_BUFFERS,
        0,
        start,
        count,
        buffers,
        PipelineTracker::set_constant_buffers,
    )
}

pub(crate) unsafe extern "system" fn hs_set_constant_buffers(
    device: HDevice,
    start: u32,
    count: u32,
    buffers: *const *mut core::ffi::c_void,
) -> i32 {
    range_record(
        device,
        REC_CONSTANT_BUFFERS,
        1,
        start,
        count,
        buffers,
        PipelineTracker::set_constant_buffers,
    )
}

pub(crate) unsafe extern "system" fn ds_set_constant_buffers(
    device: HDevice,
    start: u32,
    count: u32,
    buffers: *const *mut core::ffi::c_void,
) -> i32 {
    range_record(
        device,
        REC_CONSTANT_BUFFERS,
        2,
        start,
        count,
        buffers,
        PipelineTracker::set_constant_buffers,
    )
}

pub(crate) unsafe extern "system" fn gs_set_constant_buffers(
    device: HDevice,
    start: u32,
    count: u32,
    buffers: *const *mut core::ffi::c_void,
) -> i32 {
    range_record(
        device,
        REC_CONSTANT_BUFFERS,
        3,
        start,
        count,
        buffers,
        PipelineTracker::set_constant_buffers,
    )
}

pub(crate) unsafe extern "system" fn ps_set_constant_buffers(
    device: HDevice,
    start: u32,
    count: u32,
    buffers: *const *mut core::ffi::c_void,
) -> i32 {
    range_record(
        device,
        REC_CONSTANT_BUFFERS,
        4,
        start,
        count,
        buffers,
        PipelineTracker::set_constant_buffers,
    )
}

pub(crate) unsafe extern "system" fn cs_set_constant_buffers(
    device: HDevice,
    start: u32,
    count: u32,
    buffers: *const *mut core::ffi::c_void,
) -> i32 {
    range_record(
        device,
        REC_CONSTANT_BUFFERS,
        5,
        start,
        count,
        buffers,
        PipelineTracker::set_constant_buffers,
    )
}

pub(crate) unsafe extern "system" fn vs_set_shader_resources(
    device: HDevice,
    start: u32,
    count: u32,
    buffers: *const *mut core::ffi::c_void,
) -> i32 {
    range_record(
        device,
        REC_SHADER_RESOURCES,
        0,
        start,
        count,
        buffers,
        PipelineTracker::set_shader_resources,
    )
}

pub(crate) unsafe extern "system" fn ps_set_shader_resources(
    device: HDevice,
    start: u32,
    count: u32,
    buffers: *const *mut core::ffi::c_void,
) -> i32 {
    range_record(
        device,
        REC_SHADER_RESOURCES,
        4,
        start,
        count,
        buffers,
        PipelineTracker::set_shader_resources,
    )
}

pub(crate) unsafe extern "system" fn vs_set_samplers(
    device: HDevice,
    start: u32,
    count: u32,
    buffers: *const *mut core::ffi::c_void,
) -> i32 {
    range_record(
        device,
        REC_SAMPLERS,
        0,
        start,
        count,
        buffers,
        PipelineTracker::set_samplers,
    )
}

pub(crate) unsafe extern "system" fn ps_set_samplers(
    device: HDevice,
    start: u32,
    count: u32,
    buffers: *const *mut core::ffi::c_void,
) -> i32 {
    range_record(
        device,
        REC_SAMPLERS,
        4,
        start,
        count,
        buffers,
        PipelineTracker::set_samplers,
    )
}

pub(crate) unsafe extern "system" fn draw(device: HDevice, vertex_count: u32, start: u32) -> i32 {
    let mut payload = [0u8; 8];
    payload[0..4].copy_from_slice(&vertex_count.to_le_bytes());
    payload[4..8].copy_from_slice(&start.to_le_bytes());
    record_simple(device, REC_DRAW, &payload, |_| S_OK)
}

pub(crate) unsafe extern "system" fn draw_indexed(
    device: HDevice,
    index_count: u32,
    start: u32,
    base_vertex: i32,
) -> i32 {
    let mut payload = [0u8; 12];
    payload[0..4].copy_from_slice(&index_count.to_le_bytes());
    payload[4..8].copy_from_slice(&start.to_le_bytes());
    payload[8..12].copy_from_slice(&base_vertex.to_le_bytes());
    record_simple(device, REC_DRAW_INDEXED, &payload, |_| S_OK)
}

/// Records a present. Does not submit to a GPU. NOT-GPU-VERIFIED.
///
/// The flip interval is the public DXGI 0..=4 range; anything above fails
/// closed before the record is written.
///
/// The per-device stream is fixed capacity and nothing drains it, so a busy
/// DWM would eventually wedge every present on `E_OUTOFMEMORY`. When the
/// stream is full, drop the unsubmitted history (stream + tracker; created
/// objects are kept) and record the newest present exactly once. Bounded:
/// one reset plus one retry, no loops.
pub(crate) unsafe extern "system" fn dxgi_present(args: *const DxgiDdiArgPresent) -> i32 {
    let Some(args) = (unsafe { args.as_ref() }) else {
        return E_INVALIDARG;
    };
    if args.FlipInterval > 4 {
        return E_INVALIDARG;
    }
    let mut payload = [0u8; 12];
    payload[0..4].copy_from_slice(&args.SrcSubResourceIndex.to_le_bytes());
    payload[4..8].copy_from_slice(&args.DstSubResourceIndex.to_le_bytes());
    payload[8..12].copy_from_slice(&args.FlipInterval.to_le_bytes());
    match record_simple(args.hDevice, REC_PRESENT, &payload, |_| S_OK) {
        E_OUTOFMEMORY => {
            let reset = with_runtime(args.hDevice, |runtime| {
                runtime.stream.reset();
                runtime.tracker.clear();
            });
            if reset.is_err() {
                return E_OUTOFMEMORY;
            }
            record_simple(args.hDevice, REC_PRESENT, &payload, |_| S_OK)
        }
        status => status,
    }
}

fn record_simple(
    device: HDevice,
    kind: u16,
    payload: &[u8],
    apply: impl FnOnce(&mut PipelineTracker) -> i32,
) -> i32 {
    match with_runtime(device, |runtime| {
        if apply(&mut runtime.tracker) != S_OK {
            return E_INVALIDARG;
        }
        match runtime.stream.push(kind, payload) {
            Ok(()) => S_OK,
            Err(err) => map_stream(err),
        }
    }) {
        Ok(status) => status,
        Err(status) => status,
    }
}

#[cfg(test)]
pub(crate) fn copy_stream(device: HDevice, out: &mut [u8]) -> Result<usize, i32> {
    with_runtime(device, |runtime| {
        let bytes = runtime.stream.bytes();
        if out.len() < bytes.len() {
            return Err(E_FAIL);
        }
        out[..bytes.len()].copy_from_slice(bytes);
        Ok(bytes.len())
    })?
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::cmdstream::replay;
    use crate::state::PipelineTracker;

    #[test]
    fn set_and_draw_round_trip_without_gpu_submit() {
        let mut memory = [0u8; 16];
        let device = memory.as_mut_ptr().cast();
        assert_eq!(register(device), S_OK);
        assert_eq!(unsafe { set_topology(device, 4) }, S_OK);
        let viewport = [0f32, 0.0, 64.0, 64.0, 0.0, 1.0];
        assert_eq!(
            unsafe { set_viewports(device, 1, 0, viewport.as_ptr()) },
            S_OK
        );
        assert_eq!(
            unsafe { set_viewports(device, 17, 0, viewport.as_ptr()) },
            E_INVALIDARG
        );
        assert_eq!(unsafe { draw(device, 3, 0) }, S_OK);
        let mut present = DxgiDdiArgPresent {
            hDevice: device,
            hSurfaceToPresent: core::ptr::null_mut(),
            SrcSubResourceIndex: 0,
            _pad_src: 0,
            hDstResource: core::ptr::null_mut(),
            DstSubResourceIndex: 1,
            _pad_dst: 0,
            pDXGIContext: core::ptr::null_mut(),
            Flags: 1,
            FlipInterval: 1,
        };
        assert_eq!(unsafe { dxgi_present(&present) }, S_OK);
        let _ = &mut present;
        let mut raw = [0u8; STREAM];
        let len = copy_stream(device, &mut raw).unwrap();
        let mut fresh = PipelineTracker::new();
        let summary = replay(&raw[..len], &mut fresh).unwrap();
        assert_eq!(summary.topology, 4);
        assert_eq!(summary.viewports, 1);
        assert_eq!(summary.draws, 1);
        assert_eq!(summary.presents, 1);
        assert_eq!(fresh.viewport(0).unwrap().width, 64.0);
        unregister(device);
    }

    #[test]
    fn present_wraps_when_stream_is_full() {
        let mut memory = [0u8; 16];
        let device = memory.as_mut_ptr().cast();
        assert_eq!(register(device), S_OK);
        let mut present = DxgiDdiArgPresent {
            hDevice: device,
            hSurfaceToPresent: core::ptr::null_mut(),
            SrcSubResourceIndex: 0,
            _pad_src: 0,
            hDstResource: core::ptr::null_mut(),
            DstSubResourceIndex: 0,
            _pad_dst: 0,
            pDXGIContext: core::ptr::null_mut(),
            Flags: 0,
            FlipInterval: 1,
        };
        // A 1024-byte stream holds 64 bare presents; a busy DWM laps it in
        // about a second. Every present must keep succeeding.
        for _ in 0..200 {
            assert_eq!(unsafe { dxgi_present(&present) }, S_OK);
        }
        // Flip intervals above the public DXGI 0..=4 range fail closed.
        present.FlipInterval = 5;
        assert_eq!(unsafe { dxgi_present(&present) }, E_INVALIDARG);
        // The retained tail still replays: newest present survived the wraps.
        let mut raw = [0u8; STREAM];
        let len = copy_stream(device, &mut raw).unwrap();
        assert!(len <= STREAM);
        let mut fresh = PipelineTracker::new();
        let summary = replay(&raw[..len], &mut fresh).unwrap();
        assert!(summary.presents >= 1);
        unregister(device);
    }
}

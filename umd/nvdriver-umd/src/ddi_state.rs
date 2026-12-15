//! DDI wrappers for state tracking and command recording.
//!
//! Create* for blend/depth/rasterizer/sampler/layout/query and every other
//! object stays unimplemented — those argument structs are not in
//! `create_resource_probe.measured.txt` — but the VOID creation/map/copy/draw
//! entry points now report that through `pfnSetErrorCb` (`report_error`)
//! instead of silently succeeding. Codes follow the project policy on the
//! `SET_ERROR_*` constants below (documented codes where the public pages
//! name them, intended-critical `E_NOTIMPL` where they do not). See
//! `docs/UMD_STATE_TRACKER.md`.
//! Destroy* uses the 16-byte private blob written by `state::create_*`.
//! Draw records a command and returns `S_OK` when the stream accepts it.
//! Present returns `E_NOTIMPL`: nothing is submitted to a GPU and no DXGI
//! present callback is stored, so `S_OK` would fake a displayed frame.

use crate::abi::{
    D3D11DdiCoreLayerCallbacks, DxgiDdiArgPresent, HCoreLayer, HDevice, PfnSetErrorCb,
    DDI_MAP_FLAG_DONOTWAIT, DXGI_DDI_ERR_WASSTILLDRAWING, E_FAIL, E_INVALIDARG, E_NOTIMPL,
    E_OUTOFMEMORY, S_FALSE, S_OK,
};
use crate::cmdstream::{
    CmdStream, StreamError, REC_CONSTANT_BUFFERS, REC_DRAW, REC_DRAW_INDEXED, REC_INDEX_BUFFER,
    REC_RENDER_TARGETS, REC_SAMPLERS, REC_SCISSORS, REC_SHADER_RESOURCES, REC_TOPOLOGY,
    REC_VERTEX_BUFFERS, REC_VIEWPORTS,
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
    /// Address of the runtime-supplied core-layer callback table
    /// (`pUMCallbacks` from `CreateDevice`), stored as `usize` so the static
    /// registry stays `Send`. Only the table address is stored, never the
    /// `pfnSetErrorCb` value: the runtime may change the pointers, so slot 0
    /// is re-read on every report (see `report_error`).
    set_error_callbacks_addr: usize,
    /// Address of the `hRTCoreLayer` handle supplied in `CreateDevice`,
    /// passed back as the first argument of `pfnSetErrorCb`.
    core_layer_addr: usize,
}

impl Runtime {
    const fn new() -> Self {
        Self {
            tracker: PipelineTracker::new(),
            stream: CmdStream::new(),
            objects: ObjectStore::new(),
            set_error_callbacks_addr: 0,
            core_layer_addr: 0,
        }
    }

    fn reset(&mut self) {
        self.tracker.clear();
        self.stream.reset();
        self.objects.reset();
        self.set_error_callbacks_addr = 0;
        self.core_layer_addr = 0;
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

#[cfg(test)]
pub(crate) fn register(device: HDevice) -> i32 {
    register_with_callbacks(device, core::ptr::null(), core::ptr::null_mut())
}

/// Registers a device together with the runtime callback table and core-layer
/// handle from its `CreateDevice` args, so VOID DDI failures can be reported
/// through `pfnSetErrorCb`. Null callbacks simply make `report_error` a no-op.
pub(crate) fn register_with_callbacks(
    device: HDevice,
    callbacks: *const D3D11DdiCoreLayerCallbacks,
    core_layer: HCoreLayer,
) -> i32 {
    if device.is_null() {
        return E_INVALIDARG;
    }
    let addr = device as usize;
    let mut slots = lock();
    if let Some(slot) = slots.iter_mut().find(|slot| slot.addr == addr) {
        slot.runtime.reset();
        slot.runtime.set_error_callbacks_addr = callbacks as usize;
        slot.runtime.core_layer_addr = core_layer as usize;
        return S_OK;
    }
    let Some(slot) = slots.iter_mut().find(|slot| slot.addr == 0) else {
        return E_FAIL;
    };
    slot.addr = addr;
    slot.runtime.reset();
    slot.runtime.set_error_callbacks_addr = callbacks as usize;
    slot.runtime.core_layer_addr = core_layer as usize;
    S_OK
}

/// Reports `hr` for `device` through the runtime's `pfnSetErrorCb` (slot 0 of
/// the core-layer callback table supplied at `CreateDevice`). This is the
/// only error channel for the VOID DDI entry points: not calling it is
/// indistinguishable from `S_OK` to the runtime. Unknown/null devices and
/// null callback tables are silent no-ops (there is nobody to report to).
pub(crate) fn report_error(device: HDevice, hr: i32) {
    let target = with_runtime(device, |runtime| -> Option<(PfnSetErrorCb, HCoreLayer)> {
        let callbacks = runtime.set_error_callbacks_addr as *const D3D11DdiCoreLayerCallbacks;
        if callbacks.is_null() {
            return None;
        }
        // SAFETY: `callbacks` came from this device's `CreateDevice` args
        // (`pUMCallbacks`) and is cleared on reset/unregister, so it stays
        // valid for the device lifetime the runtime guarantees. Slot 0 is
        // `pfnSetErrorCb` in every published core-layer callback table
        // (see `D3D11DdiCoreLayerCallbacks`). The value is read here, under
        // the slot lock, at call time — never cached across reports.
        let set_error = unsafe { (*callbacks).pfnSetErrorCb };
        let core_layer = runtime.core_layer_addr as HCoreLayer;
        set_error.map(|set_error| (set_error, core_layer))
    });
    if let Ok(Some((set_error, core_layer))) = target {
        // Called after the DEVICES lock is dropped: the runtime callback may
        // re-enter UMD DDI entry points on this thread, and re-locking the
        // non-reentrant registry mutex would self-deadlock.
        unsafe { set_error(core_layer, hr) };
    }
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

/// Project `pfnSetErrorCb` return-code policy (option (b); full text with
/// citations in `docs/UMD_STATE_TRACKER.md`): no VOID slot fakes success.
/// Where the public page for a slot class names a non-critical code for
/// "cannot do it", that code is used — creations report `E_OUTOFMEMORY`
/// (the pages' documented creation-failure code) and no-wait maps report
/// `DXGI_DDI_ERR_WASSTILLDRAWING`. Where the pages name only
/// `D3DDDIERR_DEVICEREMOVED` (map without `DONOTWAIT`, copy/clear, draw —
/// otherwise the runtime treats the error as critical), `E_NOTIMPL` is
/// reported anyway: an intentional honest critical (lost-device) outcome
/// while this UMD is not functional, because fake success is worse (garbage
/// map outputs, copy/draw work believed done). `D3DDDIERR_DEVICEREMOVED` is
/// not reported instead: the device has not been removed, and that code
/// tells the runtime to stop calling the driver. The constants below are
/// the single code-side source for the policy table; a unit test pins them
/// to the documented table.
pub(crate) const SET_ERROR_CREATION: i32 = E_OUTOFMEMORY;
pub(crate) const SET_ERROR_MAP: i32 = E_NOTIMPL;
pub(crate) const SET_ERROR_MAP_DONOTWAIT: i32 = DXGI_DDI_ERR_WASSTILLDRAWING;
pub(crate) const SET_ERROR_COPY: i32 = E_NOTIMPL;
pub(crate) const SET_ERROR_DRAW: i32 = E_NOTIMPL;

/// Shared body of the VOID creation entry points this UMD does not implement
/// (`Create*` views/shaders/state/queries/contexts and `OpenResource`).
/// Reports `SET_ERROR_CREATION` (`E_OUTOFMEMORY`, the public pages'
/// documented creation-failure code — the runtime then treats the handle as
/// invalid and does not call the matching `Destroy*`). The reason is
/// "unsupported, so nothing was allocated", not a measured OOM; see the
/// policy note above. The `E_NOTIMPL` return value is host-model only (the
/// real VOID prototype has no return channel).
pub(crate) unsafe extern "system" fn create_unsupported(device: HDevice) -> i32 {
    report_error(device, SET_ERROR_CREATION);
    E_NOTIMPL
}

/// Shared body of the VOID map entry points (`ResourceMap` and the
/// dynamic/staging variants, `PFND3D10DDI_RESOURCEMAP` prototype). Nothing
/// is mapped and the caller's `D3D10DDI_MAPPED_SUBRESOURCE` output is never
/// written. Per the public page: with `D3D10_DDI_MAP_FLAG_DONOTWAIT` in
/// `Flags`, report `DXGI_DDI_ERR_WASSTILLDRAWING` (documented, retryable);
/// otherwise report `E_NOTIMPL` — outside the page's named set
/// (`D3DDDIERR_DEVICEREMOVED` only), so the runtime treats it as critical,
/// which is the intended honest outcome under the project policy above.
/// The matching `*Unmap` slots stay silent no-ops: no map ever succeeds
/// here, so there is nothing to unmap.
pub(crate) unsafe extern "system" fn map_unsupported(
    device: HDevice,
    _resource: *mut core::ffi::c_void,
    _subresource: u32,
    _map_type: u32,
    flags: u32,
) -> i32 {
    let hr = if flags & DDI_MAP_FLAG_DONOTWAIT != 0 {
        SET_ERROR_MAP_DONOTWAIT
    } else {
        SET_ERROR_MAP
    };
    report_error(device, hr);
    hr
}

/// Shared body of the VOID copy/clear entry points (`ResourceCopy`,
/// `ResourceCopyRegion`, `ResourceConvert`(+Region),
/// `ResourceResolveSubresource`, `ResourceUpdateSubresourceUP`,
/// `DefaultConstantBufferUpdateSubresourceUP`, `GenMips`,
/// `ClearRenderTargetView`, `ClearDepthStencilView`,
/// `ClearUnorderedAccessViewUint/Float`, `CopyStructureCount`): no bytes are
/// copied or cleared. The public `ResourceCopy` page states the driver
/// should encounter no error except `D3DDDIERR_DEVICEREMOVED` and that any
/// other `SetErrorCb` code is critical; under the project policy above
/// `SET_ERROR_COPY` (`E_NOTIMPL`, intended critical) is reported instead of
/// silently dropping the work.
pub(crate) unsafe extern "system" fn copy_unsupported(device: HDevice) -> i32 {
    report_error(device, SET_ERROR_COPY);
    E_NOTIMPL
}

/// Shared body of the VOID draw/dispatch entry points that are not wired to
/// stream recording (`DrawInstanced`, `DrawIndexedInstanced`, `DrawAuto`,
/// the indirect draws, `Dispatch`, `DispatchIndirect`): nothing is drawn or
/// dispatched. The public `Draw` page states the only expected error is
/// `D3DDDIERR_DEVICEREMOVED` and any different `SetErrorCb` code is
/// critical; under the project policy above `SET_ERROR_DRAW` (`E_NOTIMPL`,
/// intended critical) is reported instead of silently succeeding.
/// (`Draw`/`DrawIndexed` stay record-only; see the module doc.)
pub(crate) unsafe extern "system" fn draw_unsupported(device: HDevice) -> i32 {
    report_error(device, SET_ERROR_DRAW);
    E_NOTIMPL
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

fn query_blob(query: *mut core::ffi::c_void, out: &mut [u8; 16]) -> i32 {
    if query.is_null() {
        return E_INVALIDARG;
    }
    unsafe {
        core::ptr::copy_nonoverlapping(query.cast::<u8>(), out.as_mut_ptr(), 16);
    }
    S_OK
}

/// Arms an async query: data reads as unavailable until `query_end`.
/// Never blocks; unknown or freed blobs fail closed.
pub(crate) unsafe extern "system" fn query_begin(
    device: HDevice,
    query: *mut core::ffi::c_void,
) -> i32 {
    let mut blob = [0u8; 16];
    if query_blob(query, &mut blob) != S_OK {
        return E_INVALIDARG;
    }
    match with_runtime(device, |runtime| runtime.objects.query_begin(&blob)) {
        Ok(status) => status,
        Err(status) => status,
    }
}

/// Completes an async query: `query_get_data` reports data afterwards.
/// Never blocks; unknown or freed blobs fail closed.
pub(crate) unsafe extern "system" fn query_end(
    device: HDevice,
    query: *mut core::ffi::c_void,
) -> i32 {
    let mut blob = [0u8; 16];
    if query_blob(query, &mut blob) != S_OK {
        return E_INVALIDARG;
    }
    match with_runtime(device, |runtime| runtime.objects.query_end(&blob)) {
        Ok(status) => status,
        Err(status) => status,
    }
}

/// Polls an async query without ever blocking. Pending data returns
/// `S_FALSE` (D3D11 `GetData` contract: poll again); completed data is
/// zeroed into the caller buffer and returns `S_OK`. Unknown, freed, or
/// hash-mismatched blobs fail closed with `E_INVALIDARG`, as do unknown
/// flags: only `0` and `D3D11_ASYNC_GETDATA_DONOTFLUSH` (`0x1`, value
/// UNVERIFIED against the WDK header) are accepted.
pub(crate) unsafe extern "system" fn query_get_data(
    device: HDevice,
    query: *mut core::ffi::c_void,
    data: *mut u8,
    data_size: u32,
    flags: u32,
) -> i32 {
    if flags > 1 {
        return E_INVALIDARG;
    }
    if data_size > 0 && data.is_null() {
        return E_INVALIDARG;
    }
    let mut blob = [0u8; 16];
    if query_blob(query, &mut blob) != S_OK {
        return E_INVALIDARG;
    }
    match with_runtime(device, |runtime| match runtime.objects.query_ready(&blob) {
        None => E_INVALIDARG,
        Some(false) => S_FALSE,
        Some(true) => {
            if data_size > 0 {
                unsafe { core::ptr::write_bytes(data, 0, data_size as usize) };
            }
            S_OK
        }
    }) {
        Ok(status) => status,
        Err(status) => status,
    }
}

/// Staging is never busy: no GPU work is ever outstanding, so nothing can
/// be in flight. Returns BOOL FALSE (0) unconditionally; the return channel
/// is a `BOOL`, so even a null handle reports not-busy rather than a
/// nonzero error code that a waiter would read as busy-forever.
pub(crate) unsafe extern "system" fn resource_is_staging_busy(
    _device: HDevice,
    _resource: *mut core::ffi::c_void,
) -> i32 {
    0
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

/// Fails honestly instead of faking a displayed frame. NOT-GPU-VERIFIED.
///
/// `pfnPresent` in `DXGI_DDI_BASE_FUNCTIONS` is an `HRESULT` DDI: the driver
/// must submit rendered data (`pfnRenderCb`) and copy/flip to the destination
/// (`pfnPresentCbDXGI`, slot 0 of `DXGI_DDI_BASE_CALLBACKS`), returning
/// `S_OK` only when the frame reached the display. This UMD stores no DXGI
/// callbacks (`create_device` drops `pDXGIBaseCallbacks`) and submits nothing
/// to a GPU or to the KMD, so the old behaviour — append a record to the
/// in-memory stream and return `S_OK` — told DWM/explorer a frame was on
/// screen when it was not (see `docs/UMD_HANG_AUDIT.md` H4).
///
/// Argument validation is preserved (null args and a flip interval above the
/// public DXGI 0..=4 range are `E_INVALIDARG`); every well-formed present then
/// returns `E_NOTIMPL`, exactly like `Present1`/`Blt`/`Blt1` in the same
/// table. Nothing is recorded: a stream entry for a present that did not
/// happen would replay as if it had.
pub(crate) unsafe extern "system" fn dxgi_present(args: *const DxgiDdiArgPresent) -> i32 {
    let Some(args) = (unsafe { args.as_ref() }) else {
        return E_INVALIDARG;
    };
    if args.FlipInterval > 4 {
        return E_INVALIDARG;
    }
    E_NOTIMPL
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
    use crate::state::{create_query, PipelineTracker, QueryDesc};
    use std::sync::atomic::{AtomicI32, AtomicUsize, Ordering};

    static SE_CALLS: AtomicUsize = AtomicUsize::new(0);
    static SE_LAST_HR: AtomicI32 = AtomicI32::new(0);
    static SE_LAST_CORE: AtomicUsize = AtomicUsize::new(0);
    static SE2_CALLS: AtomicUsize = AtomicUsize::new(0);

    unsafe extern "system" fn recording_set_error(core: HCoreLayer, hr: i32) {
        SE_CALLS.fetch_add(1, Ordering::SeqCst);
        SE_LAST_HR.store(hr, Ordering::SeqCst);
        SE_LAST_CORE.store(core as usize, Ordering::SeqCst);
    }

    unsafe extern "system" fn recording_set_error2(_core: HCoreLayer, _hr: i32) {
        SE2_CALLS.fetch_add(1, Ordering::SeqCst);
    }

    fn reset_recorders() {
        SE_CALLS.store(0, Ordering::SeqCst);
        SE_LAST_HR.store(0, Ordering::SeqCst);
        SE_LAST_CORE.store(0, Ordering::SeqCst);
        SE2_CALLS.store(0, Ordering::SeqCst);
    }

    /// The registry has 4 slots shared with the other tests running in
    /// parallel; retry briefly until a slot frees instead of racing them.
    fn register_with_retry(
        device: HDevice,
        callbacks: *const D3D11DdiCoreLayerCallbacks,
        core: HCoreLayer,
    ) -> i32 {
        for _ in 0..10_000 {
            let status = register_with_callbacks(device, callbacks, core);
            if status == S_OK {
                return status;
            }
            std::thread::yield_now();
        }
        register_with_callbacks(device, callbacks, core)
    }

    #[test]
    fn set_error_cb_is_read_through_and_called() {
        // Mutant guard: deleting the callback invocation in report_error
        // leaves SE_CALLS at 0 and turns this test RED.
        reset_recorders();
        let mut memory = [0u8; 16];
        let device = memory.as_mut_ptr().cast();
        let mut core_memory = [0u8; 16];
        let core = core_memory.as_mut_ptr().cast::<core::ffi::c_void>();
        let mut callbacks = D3D11DdiCoreLayerCallbacks {
            pfnSetErrorCb: Some(recording_set_error),
        };
        assert_eq!(register_with_retry(device, &callbacks, core), S_OK);

        report_error(device, E_NOTIMPL);
        assert_eq!(SE_CALLS.load(Ordering::SeqCst), 1);
        assert_eq!(SE_LAST_HR.load(Ordering::SeqCst), E_NOTIMPL);
        assert_eq!(SE_LAST_CORE.load(Ordering::SeqCst), core as usize);

        // Read-through: swapping slot 0 must redirect the next report (the
        // fn pointer is never cached across reports).
        callbacks.pfnSetErrorCb = Some(recording_set_error2);
        assert!(callbacks.pfnSetErrorCb.is_some());
        report_error(device, E_OUTOFMEMORY);
        assert_eq!(SE2_CALLS.load(Ordering::SeqCst), 1);
        assert_eq!(SE_CALLS.load(Ordering::SeqCst), 1);

        // Null slot: silent no-op, no call, no panic.
        callbacks.pfnSetErrorCb = None;
        assert!(callbacks.pfnSetErrorCb.is_none());
        report_error(device, E_NOTIMPL);
        assert_eq!(SE2_CALLS.load(Ordering::SeqCst), 1);

        // Creation slots report E_OUTOFMEMORY through the same channel and
        // keep the host-model E_NOTIMPL return.
        callbacks.pfnSetErrorCb = Some(recording_set_error);
        assert!(callbacks.pfnSetErrorCb.is_some());
        reset_recorders();
        assert_eq!(unsafe { create_unsupported(device) }, E_NOTIMPL);
        assert_eq!(SE_CALLS.load(Ordering::SeqCst), 1);
        assert_eq!(SE_LAST_HR.load(Ordering::SeqCst), E_OUTOFMEMORY);
        assert_eq!(SE_LAST_CORE.load(Ordering::SeqCst), core as usize);

        // Map/copy/draw groups report E_NOTIMPL through the same channel.
        reset_recorders();
        assert_eq!(
            unsafe { map_unsupported(device, core::ptr::null_mut(), 0, 0, 0) },
            E_NOTIMPL
        );
        assert_eq!(unsafe { copy_unsupported(device) }, E_NOTIMPL);
        assert_eq!(unsafe { draw_unsupported(device) }, E_NOTIMPL);
        assert_eq!(SE_CALLS.load(Ordering::SeqCst), 3);
        assert_eq!(SE_LAST_HR.load(Ordering::SeqCst), E_NOTIMPL);
        assert_eq!(SE_LAST_CORE.load(Ordering::SeqCst), core as usize);

        // DONOTWAIT map: documented retryable WASSTILLDRAWING, not critical.
        // Mutant guard: ignoring the flag (always SET_ERROR_MAP) turns this RED.
        reset_recorders();
        assert_eq!(
            unsafe { map_unsupported(device, core::ptr::null_mut(), 0, 0, DDI_MAP_FLAG_DONOTWAIT) },
            DXGI_DDI_ERR_WASSTILLDRAWING
        );
        assert_eq!(SE_CALLS.load(Ordering::SeqCst), 1);
        assert_eq!(
            SE_LAST_HR.load(Ordering::SeqCst),
            DXGI_DDI_ERR_WASSTILLDRAWING
        );
        assert_eq!(SE_LAST_CORE.load(Ordering::SeqCst), core as usize);
        // Back to the 3-call state the phases below assert against.
        reset_recorders();
        assert_eq!(
            unsafe { map_unsupported(device, core::ptr::null_mut(), 0, 0, 0) },
            E_NOTIMPL
        );
        assert_eq!(unsafe { copy_unsupported(device) }, E_NOTIMPL);
        assert_eq!(unsafe { draw_unsupported(device) }, E_NOTIMPL);
        assert_eq!(SE_CALLS.load(Ordering::SeqCst), 3);

        // Unknown and null devices: silent no-op.
        report_error(core::ptr::null_mut(), E_NOTIMPL);
        let mut other = [0u8; 16];
        report_error(other.as_mut_ptr().cast(), E_NOTIMPL);
        assert_eq!(SE_CALLS.load(Ordering::SeqCst), 3);
        assert_eq!(SE2_CALLS.load(Ordering::SeqCst), 0);

        // After unregister the stored table is cleared: still silent.
        unregister(device);
        report_error(device, E_NOTIMPL);
        assert_eq!(SE_CALLS.load(Ordering::SeqCst), 3);

        // Plain registration (null callbacks, the pre-existing path): silent.
        reset_recorders();
        assert_eq!(
            register_with_retry(device, core::ptr::null(), core::ptr::null_mut()),
            S_OK
        );
        report_error(device, E_NOTIMPL);
        assert_eq!(SE_CALLS.load(Ordering::SeqCst), 0);
        assert_eq!(SE2_CALLS.load(Ordering::SeqCst), 0);
        unregister(device);
    }

    /// Doc/code/policy pin: the `SET_ERROR_*` constants must equal the codes
    /// in the documented policy table, and that table must actually be
    /// present in `docs/UMD_STATE_TRACKER.md`. Changing code without the doc
    /// (or vice versa) turns this test RED.
    #[test]
    fn set_error_policy_codes_match_documented_table() {
        assert_eq!(SET_ERROR_CREATION, E_OUTOFMEMORY);
        assert_eq!(SET_ERROR_MAP, E_NOTIMPL);
        assert_eq!(SET_ERROR_MAP_DONOTWAIT, DXGI_DDI_ERR_WASSTILLDRAWING);
        assert_eq!(SET_ERROR_COPY, E_NOTIMPL);
        assert_eq!(SET_ERROR_DRAW, E_NOTIMPL);
        assert_eq!(DXGI_DDI_ERR_WASSTILLDRAWING, 0x887B0001u32 as i32);
        let doc = include_str!("../../../docs/UMD_STATE_TRACKER.md");
        for needle in [
            "intended honest critical",
            "PFND3D10DDI_RESOURCEMAP",
            "PFND3D10DDI_RESOURCECOPY",
            "PFND3D10DDI_DRAW",
            "PFND3D11DDI_CREATERESOURCE",
            "E_OUTOFMEMORY",
            "DXGI_ERROR_UNSUPPORTED",
            "DXGI_DDI_ERR_WASSTILLDRAWING",
            "D3DDDIERR_DEVICEREMOVED",
            "fake success is worse",
        ] {
            assert!(doc.contains(needle), "policy doc missing: {needle}");
        }
    }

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
        // Present submits nothing and stores no PresentCb, so it must fail
        // honestly (E_NOTIMPL) instead of the old record-only S_OK.
        assert_eq!(unsafe { dxgi_present(&present) }, E_NOTIMPL);
        let _ = &mut present;
        let mut raw = [0u8; STREAM];
        let len = copy_stream(device, &mut raw).unwrap();
        let mut fresh = PipelineTracker::new();
        let summary = replay(&raw[..len], &mut fresh).unwrap();
        assert_eq!(summary.topology, 4);
        assert_eq!(summary.viewports, 1);
        assert_eq!(summary.draws, 1);
        assert_eq!(summary.presents, 0);
        assert_eq!(fresh.viewport(0).unwrap().width, 64.0);
        unregister(device);
    }

    #[test]
    fn present_fails_honestly_instead_of_fake_success() {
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
        // No PresentCb is stored and nothing is submitted, at any volume:
        // every well-formed present fails E_NOTIMPL, never the old fake S_OK.
        // (The former stream-wrap behaviour existed only to keep the fake
        // success going once the fixed-capacity stream filled.)
        for _ in 0..200 {
            assert_eq!(unsafe { dxgi_present(&present) }, E_NOTIMPL);
        }
        // Argument validation still fails closed first.
        present.FlipInterval = 5;
        assert_eq!(unsafe { dxgi_present(&present) }, E_INVALIDARG);
        assert_eq!(unsafe { dxgi_present(core::ptr::null()) }, E_INVALIDARG);
        // No failed present was recorded into the stream.
        let mut raw = [0u8; STREAM];
        let len = copy_stream(device, &mut raw).unwrap();
        assert!(len <= STREAM);
        let mut fresh = PipelineTracker::new();
        let summary = replay(&raw[..len], &mut fresh).unwrap();
        assert_eq!(summary.presents, 0);
        unregister(device);
    }

    fn live_query(device: HDevice) -> [u8; 16] {
        let mut blob = [0u8; 16];
        let status = with_runtime(device, |runtime| {
            create_query(
                &mut runtime.objects,
                &QueryDesc {
                    query: 0,
                    misc_flags: 1,
                },
                &mut blob,
            )
        });
        assert_eq!(status, Ok(S_OK));
        assert_ne!(&blob[..4], &[0u8; 4]);
        blob
    }

    #[test]
    fn query_latch_never_blocks_and_fails_closed() {
        let mut memory = [0u8; 16];
        let device = memory.as_mut_ptr().cast();
        assert_eq!(register(device), S_OK);
        let blob = live_query(device);
        let handle = blob.as_ptr() as *mut core::ffi::c_void;

        // A fresh query has no data: poll, don't block.
        let mut out = [0xFFu8; 8];
        assert_eq!(
            unsafe { query_get_data(device, handle, out.as_mut_ptr(), 8, 0) },
            S_FALSE
        );
        assert_eq!(out, [0xFFu8; 8]);

        // Begin arms it (still pending), End completes it.
        assert_eq!(unsafe { query_begin(device, handle) }, S_OK);
        assert_eq!(
            unsafe { query_get_data(device, handle, out.as_mut_ptr(), 8, 0) },
            S_FALSE
        );
        assert_eq!(
            unsafe { query_get_data(device, handle, out.as_mut_ptr(), 8, 1) },
            S_FALSE
        );
        assert_eq!(unsafe { query_end(device, handle) }, S_OK);
        assert_eq!(
            unsafe { query_get_data(device, handle, out.as_mut_ptr(), 8, 0) },
            S_OK
        );
        assert_eq!(out, [0u8; 8]);
        // Re-arming makes data unavailable again.
        assert_eq!(unsafe { query_begin(device, handle) }, S_OK);
        assert_eq!(
            unsafe { query_get_data(device, handle, out.as_mut_ptr(), 8, 0) },
            S_FALSE
        );

        // Fail-closed inputs, none of which may block or panic.
        assert_eq!(
            unsafe { query_get_data(device, handle, out.as_mut_ptr(), 8, 2) },
            E_INVALIDARG
        );
        assert_eq!(
            unsafe { query_get_data(device, handle, core::ptr::null_mut(), 8, 0) },
            E_INVALIDARG
        );
        assert_eq!(
            unsafe { query_get_data(device, handle, out.as_mut_ptr(), 0, 0) },
            S_FALSE
        );
        assert_eq!(
            unsafe { query_get_data(core::ptr::null_mut(), handle, out.as_mut_ptr(), 8, 0) },
            E_INVALIDARG
        );
        assert_eq!(
            unsafe { query_begin(core::ptr::null_mut(), handle) },
            E_INVALIDARG
        );
        assert_eq!(
            unsafe { query_end(device, core::ptr::null_mut()) },
            E_INVALIDARG
        );
        let mut bad = blob;
        bad[0] ^= 0x01;
        let bad_handle = bad.as_ptr() as *mut core::ffi::c_void;
        assert_eq!(unsafe { query_begin(device, bad_handle) }, E_INVALIDARG);
        assert_eq!(unsafe { query_end(device, bad_handle) }, E_INVALIDARG);
        assert_eq!(
            unsafe { query_get_data(device, bad_handle, out.as_mut_ptr(), 8, 0) },
            E_INVALIDARG
        );

        // Freed queries stay failed-closed.
        assert_eq!(unsafe { destroy_query_state(device, handle) }, S_OK);
        assert_eq!(
            unsafe { query_get_data(device, handle, out.as_mut_ptr(), 8, 0) },
            E_INVALIDARG
        );

        // Staging is never busy: BOOL FALSE even for null handles, since a
        // nonzero code would read as busy-forever to a waiter.
        assert_eq!(unsafe { resource_is_staging_busy(device, handle) }, 0);
        assert_eq!(
            unsafe { resource_is_staging_busy(device, core::ptr::null_mut()) },
            0
        );
        unregister(device);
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
        fn below(&mut self, bound: usize) -> usize {
            (self.next() % bound as u64) as usize
        }
    }

    #[test]
    fn fuzz_query_paths_never_panic_or_block() {
        let mut memory = [0u8; 16];
        let device = memory.as_mut_ptr().cast();
        assert_eq!(register(device), S_OK);
        let blob = live_query(device);
        let handle = blob.as_ptr() as *mut core::ffi::c_void;
        let mut rng = XorShift::new(0x517e_2109);
        let mut out = [0u8; 64];
        for _ in 0..4000 {
            // Random blobs (valid, tampered, truncated reads via offset).
            let mut probe = blob;
            for slot in probe.iter_mut().take(rng.below(17)) {
                *slot = rng.next() as u8;
            }
            let probe_handle = probe.as_ptr() as *mut core::ffi::c_void;
            // Keep every write strictly inside `out`.
            let off = rng.below(65);
            let size = rng.below(64 - off + 1) as u32;
            let flags = rng.below(4) as u32;
            let _ = unsafe { query_begin(device, probe_handle) };
            let _ = unsafe { query_end(device, probe_handle) };
            let ptr = unsafe { out.as_mut_ptr().add(off) };
            let _ = unsafe { query_get_data(device, probe_handle, ptr, size, flags) };
            // Unknown devices fail closed without touching state.
            let _ =
                unsafe { query_get_data(core::ptr::null_mut(), probe_handle, ptr, size, flags) };
        }
        // The validator still works after hostile input.
        assert_eq!(unsafe { query_end(device, handle) }, S_OK);
        unregister(device);
    }
}

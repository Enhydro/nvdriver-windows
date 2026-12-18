//! Host regression tests for the fail-closed `DxgkDdiSignalMonitoredFence`
//! path (`hw_queue_model::ddi_signal` and `WddmState` DDI wrapper).
//! Deterministic; no GPU/VM/hardware access. `[V]`

use nv_win_core::gpu::hw_queue_model::ddi_signal::{validate_request, MonitoredFenceSignalRequest};
use nv_win_core::gpu::hw_queue_model::HwQueueError;
use nv_win_core::wddm_state::WddmState;

fn valid_request() -> MonitoredFenceSignalRequest {
    MonitoredFenceSignalRequest {
        fence_gpu_va: 0x1000_0000,
        fence_cpu_va: 0x2000_0000,
        dma_buffer_va: 0x4000_0000,
        dma_size: 0x100,
        fence_value: 7,
    }
}

#[test]
fn signal_monitored_fence_ddi_fails_closed_without_timeline_or_pending_changes() {
    let mut st = WddmState::new();
    assert!(!st.sync_timeline.register_waiter(7, 0xBEEF).unwrap());
    let req = valid_request();
    assert_eq!(
        st.signal_monitored_fence_ddi(
            req.fence_gpu_va,
            req.fence_cpu_va,
            req.dma_buffer_va,
            req.dma_size,
            req.fence_value,
        ),
        Err(HwQueueError::NotSupported)
    );
    assert_eq!(st.sync_timeline.current_value, 0);
    assert!(st.take_pending_interrupt().is_none());
    // Malformed inputs still return their argument error first.
    assert_eq!(
        st.signal_monitored_fence_ddi(0, 0x2000_0000, 0x4000_0000, 0x100, 7),
        Err(HwQueueError::InvalidArgument)
    );
    assert_eq!(
        st.signal_monitored_fence_ddi(0x1000_0001, 0x2000_0000, 0x4000_0000, 0x100, 7),
        Err(HwQueueError::Alignment)
    );
    assert_eq!(st.sync_timeline.current_value, 0);
    assert!(st.take_pending_interrupt().is_none());
    // The pure classifier agrees with the state wrapper.
    assert_eq!(validate_request(&req), Err(HwQueueError::NotSupported));
}

#[test]
fn mutant_guard_legacy_signal_advance_is_detected() {
    // The legacy helper is intentionally retained; if the DDI wrapper
    // delegated to it, these assertions would catch the old false completion.
    let mut legacy = WddmState::new();
    assert_eq!(legacy.signal_monitored_fence(7), 0);
    assert_eq!(legacy.sync_timeline.current_value, 7);
    assert!(legacy.take_pending_interrupt().is_some());
}

use super::*;
use nv_win_abi::NvStatus;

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
fn valid_signal_request_fails_closed_as_not_supported() {
    assert_eq!(
        validate_request(&valid_request()),
        Err(HwQueueError::NotSupported)
    );
    assert_eq!(
        HwQueueError::NotSupported.as_nv_status(),
        NvStatus::NOT_SUPPORTED
    );
}

#[test]
fn malformed_signal_requests_return_argument_errors_before_unsupported() {
    let mut req = valid_request();
    req.fence_gpu_va = 0;
    assert_eq!(validate_request(&req), Err(HwQueueError::InvalidArgument));
    req = valid_request();
    req.fence_cpu_va = 0;
    assert_eq!(validate_request(&req), Err(HwQueueError::InvalidArgument));
    req = valid_request();
    req.dma_buffer_va = 0;
    assert_eq!(validate_request(&req), Err(HwQueueError::InvalidArgument));
    req = valid_request();
    req.fence_gpu_va = 0x1000_0001;
    assert_eq!(validate_request(&req), Err(HwQueueError::Alignment));
    req = valid_request();
    req.dma_size = 0;
    assert_eq!(validate_request(&req), Err(HwQueueError::InvalidArgument));
    req = valid_request();
    req.dma_size = MAX_DMA_BUFFER_BYTES + 1;
    assert_eq!(validate_request(&req), Err(HwQueueError::InvalidArgument));
}

#[test]
fn error_status_mapping_is_stable_and_fail_closed() {
    assert_eq!(
        HwQueueError::InvalidArgument.as_nv_status(),
        NvStatus::INVALID_ARGUMENT
    );
    assert_eq!(
        HwQueueError::Alignment.as_nv_status(),
        NvStatus::INVALID_ARGUMENT
    );
    assert_eq!(
        HwQueueError::FenceNotMonotonic.as_nv_status(),
        NvStatus::INVALID_ARGUMENT
    );
    assert_eq!(
        HwQueueError::FenceAheadOfSubmitted.as_nv_status(),
        NvStatus::INVALID_ARGUMENT
    );
    for e in [
        HwQueueError::TableFull,
        HwQueueError::QueueFull,
        HwQueueError::WaitTableFull,
        HwQueueError::PlanCapacityExceeded,
        HwQueueError::BufferTooSmall,
    ] {
        assert_eq!(e.as_nv_status(), NvStatus::INSUFFICIENT_RESOURCES);
    }
    assert_eq!(
        HwQueueError::NotFound.as_nv_status(),
        NvStatus::OBJECT_NOT_FOUND
    );
    for e in [
        HwQueueError::Duplicate,
        HwQueueError::BadState,
        HwQueueError::TdrInProgress,
    ] {
        assert_eq!(e.as_nv_status(), NvStatus::STATE_IN_USE);
    }
    assert_eq!(
        HwQueueError::NotSupported.as_nv_status(),
        NvStatus::NOT_SUPPORTED
    );
}

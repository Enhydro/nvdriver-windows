//! Host tests for `wddm_ddi_contracts_model` (`[V]` offline only).
//! Every test cites the Microsoft Learn contract it pins; see the
//! module docs for source URLs and precise OPEN entries.

use super::*;

fn cancel_entries(start: u64, flags: &[bool]) -> ArrayVecCancel {
    let mut entries = ArrayVecCancel::new();
    for (offset, &cancellable) in flags.iter().enumerate() {
        entries.push(CancelFlipPlaneEntry {
            present_id: start + offset as u64,
            cancellable,
        });
    }
    entries
}

/// Small test-only fixed stack to avoid heap in these `no_std` tests.
struct ArrayVecCancel {
    items: [CancelFlipPlaneEntry; MAX_HW_FLIP_QUEUE_ENTRIES],
    len: usize,
}

impl ArrayVecCancel {
    fn new() -> Self {
        Self {
            items: [CancelFlipPlaneEntry {
                present_id: 0,
                cancellable: false,
            }; MAX_HW_FLIP_QUEUE_ENTRIES],
            len: 0,
        }
    }
    fn push(&mut self, item: CancelFlipPlaneEntry) {
        if let Some(slot) = self.items.get_mut(self.len) {
            *slot = item;
            self.len += 1;
        }
    }
    fn as_slice(&self) -> &[CancelFlipPlaneEntry] {
        self.items.get(..self.len).unwrap_or(&[])
    }
}

#[test]
fn vsync_target_none_zero_and_threshold_semantics() {
    // Learn DXGKARG_SETINTERRUPTTARGETPRESENTID:
    // UINT64_MAX => no interrupt; 0 => every interval; else scanned >= target.
    assert_eq!(
        classify_vsync_target(true, u64::MAX, u64::MAX),
        VsyncTargetDecision::NoInterruptTarget
    );
    assert!(!classify_vsync_target(true, u64::MAX, 1_000_000).raises_interrupt());
    assert_eq!(
        classify_vsync_target(true, 0, 0),
        VsyncTargetDecision::EveryInterval
    );
    assert!(classify_vsync_target(true, 0, 0).raises_interrupt());
    assert_eq!(
        classify_vsync_target(true, 10, 9),
        VsyncTargetDecision::TargetNotReached
    );
    assert!(!classify_vsync_target(true, 10, 9).raises_interrupt());
    assert_eq!(
        classify_vsync_target(true, 10, 10),
        VsyncTargetDecision::TargetReached
    );
    assert_eq!(
        classify_vsync_target(true, 10, 11),
        VsyncTargetDecision::TargetReached
    );
    assert!(classify_vsync_target(true, 10, 10).raises_interrupt());
}

#[test]
fn vsync_target_control_interrupt_override_and_target_retention() {
    let mut state = VsyncInterruptTargetState::new();
    assert!(!state.control_enabled());
    assert_eq!(state.target(0).unwrap(), None);
    // ControlInterrupt disabled overrides even an unset target.
    assert_eq!(
        state.plane_decision(0, 5).unwrap(),
        VsyncTargetDecision::SuppressedByControlInterrupt
    );
    // Enabled with an unset target: OPEN initial; no interrupt claimed.
    state.control_interrupt(true);
    assert_eq!(
        state.plane_decision(0, 5).unwrap(),
        VsyncTargetDecision::TargetNotReached
    );

    state.set_target(1, 25).unwrap();
    assert_eq!(state.target(1).unwrap(), Some(25));
    state.control_interrupt(false);
    // Disabled ControlInterrupt stays disabled regardless of target.
    assert_eq!(
        state.plane_decision(1, 100).unwrap(),
        VsyncTargetDecision::SuppressedByControlInterrupt
    );
    assert!(!state.plane_decision(1, 100).unwrap().raises_interrupt());
    // Re-enable honors the latest stored target.
    state.control_interrupt(true);
    assert_eq!(
        state.plane_decision(1, 24).unwrap(),
        VsyncTargetDecision::TargetNotReached
    );
    assert_eq!(
        state.plane_decision(1, 25).unwrap(),
        VsyncTargetDecision::TargetReached
    );
    // A later SetInterruptTargetPresentId replaces the stored target.
    state.set_target(1, 30).unwrap();
    assert_eq!(
        state.plane_decision(1, 25).unwrap(),
        VsyncTargetDecision::TargetNotReached
    );
    assert_eq!(
        state.plane_decision(1, 30).unwrap(),
        VsyncTargetDecision::TargetReached
    );
    // Out-of-range layer is refused.
    assert_eq!(
        state.set_target(MAX_CONTRACT_LAYERS as u32, 1),
        Err(VsyncTargetError::BadLayerIndex)
    );
    assert_eq!(
        state.plane_decision(u32::MAX, 1),
        Err(VsyncTargetError::BadLayerIndex)
    );
}

#[test]
fn vsync_target_multi_plane_any_plane_requires_interrupt() {
    // Learn: "When multiple MPO planes are available, the VSync
    // interrupt should be raised if any of the planes require it."
    let mut state = VsyncInterruptTargetState::new();
    state.control_interrupt(true);
    state.set_target(0, 100).unwrap();
    state.set_target(1, 200).unwrap();
    let mut scanned = [0u64; MAX_CONTRACT_LAYERS];
    scanned[0] = 99;
    scanned[1] = 199;
    assert_eq!(
        state.any_plane_decision(&scanned),
        VsyncTargetDecision::TargetNotReached
    );
    scanned[0] = 100;
    assert_eq!(
        state.any_plane_decision(&scanned),
        VsyncTargetDecision::TargetReached
    );
    // Target 0 on any plane means every interval.
    state.set_target(1, 0).unwrap();
    assert_eq!(
        state.any_plane_decision(&scanned),
        VsyncTargetDecision::EveryInterval
    );
    // UINT64_MAX planes do not request interrupts.
    state.set_target(0, u64::MAX).unwrap();
    state.set_target(1, u64::MAX).unwrap();
    assert_eq!(
        state.any_plane_decision(&scanned),
        VsyncTargetDecision::TargetNotReached
    );
    // ControlInterrupt disable overrides all planes.
    state.set_target(0, 0).unwrap();
    state.control_interrupt(false);
    assert_eq!(
        state.any_plane_decision(&scanned),
        VsyncTargetDecision::SuppressedByControlInterrupt
    );
}

#[test]
fn vsync_two_stage_disable_phases() {
    // Learn DXGK_CRTC_VSYNC_STATE: ENABLE=0, KEEP_PHASE=1, NO_PHASE=2.
    assert_eq!(vsync_disable_phase(0), None);
    assert_eq!(vsync_disable_phase(1), Some(VsyncDisablePhase::KeepPhase));
    assert_eq!(vsync_disable_phase(2), Some(VsyncDisablePhase::NoPhase));
    assert_eq!(vsync_disable_phase(3), None);
    // Target change disables VSync on last plane => KEEP_PHASE first.
    assert_eq!(
        target_disable_phase(true, false),
        Some(VsyncDisablePhase::KeepPhase)
    );
    assert_eq!(target_disable_phase(true, true), None);
    assert_eq!(target_disable_phase(false, false), None);
    assert_eq!(target_disable_phase(false, true), None);
}

#[test]
fn cancel_flips_learn_example_partial_suffix() {
    // Learn Hardware Flip Queue example: queued N..N+4, cancel request
    // N+2; N+2 already sent cannot cancel; N+3 and N+4 cancel ->
    // PresentIdCancelled = N+3; continuous to last submitted.
    const N: u64 = 100;
    // Entries cover the requested range [N+2, N+4]: N+2 uncancellable,
    // N+3/N+4 cancellable.
    let entries = cancel_entries(N + 2, &[false, true, true]);
    let entries = entries.as_slice();
    assert_eq!(
        synchronous_cancel_verdict(N + 2, N + 4, entries),
        Ok(PlaneCancelVerdict::SynchronouslyCancelled {
            present_id_cancelled: N + 3
        })
    );
    assert_eq!(
        synchronous_cancel_verdict(N + 2, N + 4, entries)
            .unwrap()
            .present_id_cancelled_field(),
        N + 3
    );
}

#[test]
fn cancel_flips_all_none_and_trailing_ranges() {
    const N: u64 = 100;
    // All pending in requested range cancellable => PresentIdCancelled = requested.
    let all = cancel_entries(N + 2, &[true, true, true]);
    assert_eq!(
        synchronous_cancel_verdict(N + 2, N + 4, all.as_slice()),
        Ok(PlaneCancelVerdict::SynchronouslyCancelled {
            present_id_cancelled: N + 2
        })
    );
    // Last submitted PresentId not cancellable => no synchronous range
    // can include the last submitted id => none cancelled (0).
    let last_no = cancel_entries(N + 2, &[true, true, false]);
    assert_eq!(
        synchronous_cancel_verdict(N + 2, N + 4, last_no.as_slice()),
        Ok(PlaneCancelVerdict::NotCancelled)
    );
    assert_eq!(
        PlaneCancelVerdict::NotCancelled.present_id_cancelled_field(),
        0
    );
    // Only the last flip cancellable => continuous range [last, last].
    let last_only = cancel_entries(N + 2, &[false, false, true]);
    assert_eq!(
        synchronous_cancel_verdict(N + 2, N + 4, last_only.as_slice()),
        Ok(PlaneCancelVerdict::SynchronouslyCancelled {
            present_id_cancelled: N + 4
        })
    );
    // None cancellable => zero.
    let none = cancel_entries(N + 2, &[false, false, false]);
    assert_eq!(
        synchronous_cancel_verdict(N + 2, N + 4, none.as_slice()),
        Ok(PlaneCancelVerdict::NotCancelled)
    );
}

#[test]
fn cancel_flips_continuous_range_and_error_guards() {
    const N: u64 = 200;
    // Gap in PresentIds is rejected (no gaps allowed).
    let gapped = [
        CancelFlipPlaneEntry {
            present_id: N,
            cancellable: true,
        },
        CancelFlipPlaneEntry {
            present_id: N + 2,
            cancellable: true,
        },
    ];
    assert_eq!(
        synchronous_cancel_verdict(N, N + 1, &gapped),
        Err(CancelFlipError::NonContinuousRange)
    );
    // Wrong entry count (missing last submitted id).
    let short = [CancelFlipPlaneEntry {
        present_id: N,
        cancellable: true,
    }];
    assert_eq!(
        synchronous_cancel_verdict(N, N + 1, &short),
        Err(CancelFlipError::NonContinuousRange)
    );
    assert_eq!(
        synchronous_cancel_verdict(N, N, &[]),
        Err(CancelFlipError::NonContinuousRange)
    );
    assert_eq!(
        synchronous_cancel_verdict(N + 1, N, &short),
        Err(CancelFlipError::InvalidRange)
    );
    // PresentId 0 collides with the PresentIdCancelled==0 sentinel.
    let zero = [CancelFlipPlaneEntry {
        present_id: 0,
        cancellable: true,
    }];
    assert_eq!(
        synchronous_cancel_verdict(0, 0, &zero),
        Err(CancelFlipError::ZeroPresentIdAmbiguous)
    );
    // Full u64 range overflows the model entry count, not silently truncates.
    assert_eq!(
        synchronous_cancel_verdict(0, u64::MAX, &zero),
        Err(CancelFlipError::ArithmeticOverflow)
    );
}

#[test]
fn cancel_flips_interlocked_planes_must_agree() {
    let sync_a = PlaneCancelVerdict::SynchronouslyCancelled {
        present_id_cancelled: 12,
    };
    let sync_b = PlaneCancelVerdict::SynchronouslyCancelled {
        present_id_cancelled: 40,
    };
    // All don't cancel.
    assert_eq!(
        require_interlocked_planes_agree(&[
            PlaneCancelVerdict::NotCancelled,
            PlaneCancelVerdict::NotCancelled,
        ]),
        Ok(())
    );
    // All cancel synchronously (per-plane PresentIds may differ).
    assert_eq!(require_interlocked_planes_agree(&[sync_a, sync_b]), Ok(()));
    // Mixed decisions violate the interlocked rule.
    assert_eq!(
        require_interlocked_planes_agree(&[sync_a, PlaneCancelVerdict::NotCancelled]),
        Err(CancelFlipError::InterlockedPlanesDisagree)
    );
}

#[test]
fn flip_queue_log_range_learn_40_to_43_and_wrap() {
    // Learn Hardware Flip Queue example: FirstFree was 40; three
    // completions N, N+1, N+2 written at 40, 41, 42; report 43; OS reads
    // entries 40, 41, 42 (count 3).
    assert_eq!(
        flip_queue_log_range(64, 40, 43),
        Ok(FlipQueueLogRange {
            start_index: 40,
            entry_count: 3,
        })
    );
    // Circular wrap: after entry 63 comes 0.
    assert_eq!(
        flip_queue_log_range(64, 62, 1),
        Ok(FlipQueueLogRange {
            start_index: 62,
            entry_count: 3,
        })
    );
    // Equal endpoints: observable empty range; full wrap ambiguity is OPEN.
    assert_eq!(
        flip_queue_log_range(64, 40, 40),
        Ok(FlipQueueLogRange {
            start_index: 40,
            entry_count: 0,
        })
    );
    assert_eq!(
        flip_queue_log_range(0, 0, 0),
        Err(FlipQueueLogError::BadCapacity)
    );
    assert_eq!(
        flip_queue_log_range(4, 4, 0),
        Err(FlipQueueLogError::RangeIndexOutOfBounds)
    );
    assert_eq!(
        flip_queue_log_range(4, 0, 4),
        Err(FlipQueueLogError::RangeIndexOutOfBounds)
    );
}

#[test]
fn flip_queue_log_buffer_null_lifecycle_and_bind_validation() {
    let mut plane = FlipQueueLogPlane::new();
    assert!(!plane.is_bound());
    assert_eq!(plane.first_free_index(), Err(FlipQueueLogError::Unbound));
    assert_eq!(
        plane.record_flip(FlipQueueLogOutcome::Cancelled { present_id: 1 }),
        Err(FlipQueueLogError::Unbound)
    );
    assert_eq!(plane.vsync_info3_report(), Err(FlipQueueLogError::Unbound));
    assert_eq!(
        plane.update_flip_queue_log(),
        Err(FlipQueueLogError::Unbound)
    );

    // Learn DXGKDDI_SETFLIPQUEUELOGBUFFER: NULL LogBufferAddress => must
    // return STATUS_SUCCESS (Ok) even with otherwise odd fields.
    assert_eq!(plane.set_log_buffer(0, 99, true, 0), Ok(()));
    assert!(!plane.is_bound());

    // Non-NULL binds (VidPnSourceId, LayerIndex) with circular capacity.
    assert_eq!(plane.set_log_buffer(3, 1, false, 4), Ok(()));
    assert!(plane.is_bound());
    assert_eq!(plane.first_free_index(), Ok(0));
    // OPEN initial index modeled as 0; entries are empty after bind.
    assert_eq!(plane.entry_at(0), Ok(None));
    assert_eq!(
        plane.entry_at(4),
        Err(FlipQueueLogError::UnresolvedEntryIndex)
    );

    // Invalid bindings fail closed.
    assert_eq!(
        plane.set_log_buffer(0, 0, false, 0),
        Err(FlipQueueLogError::BadCapacity)
    );
    assert_eq!(
        plane.set_log_buffer(0, 0, false, 9),
        Err(FlipQueueLogError::BadCapacity)
    );
    assert_eq!(
        plane.set_log_buffer(0, MAX_CONTRACT_LAYERS as u32, false, 2),
        Err(FlipQueueLogError::BadLayerIndex)
    );

    // NULL again destroys the binding and returns success.
    assert_eq!(plane.set_log_buffer(3, 1, true, 4), Ok(()));
    assert!(!plane.is_bound());
}

#[test]
fn flip_queue_log_one_entry_per_flip_and_timestamps() {
    let mut plane = FlipQueueLogPlane::new();
    plane.set_log_buffer(7, 2, false, 8).unwrap();
    // Scanout timestamp must be > 0 (Learn PresentTimestamp table).
    assert_eq!(
        plane.record_flip(FlipQueueLogOutcome::Completed {
            present_id: 10,
            qpc_timestamp: 0,
        }),
        Err(FlipQueueLogError::InvalidScanoutTimestamp)
    );
    assert_eq!(plane.first_free_index(), Ok(0));
    // One completed entry => one log write.
    plane
        .record_flip(FlipQueueLogOutcome::Completed {
            present_id: 10,
            qpc_timestamp: 1000,
        })
        .unwrap();
    plane
        .record_flip(FlipQueueLogOutcome::Completed {
            present_id: 11,
            qpc_timestamp: 2000,
        })
        .unwrap();
    // One cancelled entry => one log write with Cancelled timestamp.
    plane
        .record_flip(FlipQueueLogOutcome::Cancelled { present_id: 12 })
        .unwrap();
    assert_eq!(plane.first_free_index(), Ok(3));
    assert_eq!(
        plane.entry_at(0),
        Ok(Some(FlipQueueLogEntry {
            present_id: 10,
            timestamp: FlipQueueLogTimestamp::ScanoutStart {
                qpc_timestamp: 1000
            },
        }))
    );
    assert_eq!(
        plane.entry_at(1),
        Ok(Some(FlipQueueLogEntry {
            present_id: 11,
            timestamp: FlipQueueLogTimestamp::ScanoutStart {
                qpc_timestamp: 2000
            },
        }))
    );
    assert_eq!(
        plane.entry_at(2),
        Ok(Some(FlipQueueLogEntry {
            present_id: 12,
            timestamp: FlipQueueLogTimestamp::Cancelled,
        }))
    );
    assert_eq!(plane.entry_at(3), Ok(None));
}

#[test]
fn flip_queue_log_circular_overwrite_and_range_reports() {
    let mut plane = FlipQueueLogPlane::new();
    plane.set_log_buffer(5, 1, false, 3).unwrap();
    for present_id in 100..=102 {
        plane
            .record_flip(FlipQueueLogOutcome::Completed {
                present_id,
                qpc_timestamp: present_id * 10,
            })
            .unwrap();
    }
    // Capacity 3: after entries 0,1,2 the next index is 0 (circular).
    assert_eq!(plane.first_free_index(), Ok(0));
    // Full-wrap report ambiguity pinned OPEN: equal endpoints => 0 entries.
    let full_wrap_report = plane.vsync_info3_report().unwrap();
    assert_eq!(full_wrap_report.first_free_flip_queue_log_entry_index, 0);
    assert_eq!(full_wrap_report.range.entry_count, 0);

    // Explicit UpdateFlipQueueLog returns the same FirstFree out of band
    // without changing entries.
    assert_eq!(plane.update_flip_queue_log(), Ok(0));
    // Next write overwrites index 0 with PresentId 103.
    plane
        .record_flip(FlipQueueLogOutcome::Completed {
            present_id: 103,
            qpc_timestamp: 1030,
        })
        .unwrap();
    assert_eq!(plane.first_free_index(), Ok(1));
    let report = plane.vsync_info3_report().unwrap();
    assert_eq!(report.vid_pn_source_id, 5);
    assert_eq!(report.layer_index, 1);
    assert_eq!(report.first_free_flip_queue_log_entry_index, 1);
    assert_eq!(
        report.range,
        FlipQueueLogRange {
            start_index: 0,
            entry_count: 1,
        }
    );
    assert_eq!(
        plane.entry_at(0),
        Ok(Some(FlipQueueLogEntry {
            present_id: 103,
            timestamp: FlipQueueLogTimestamp::ScanoutStart {
                qpc_timestamp: 1030
            },
        }))
    );
    // Repeated report with no new flips is an empty range.
    let repeat = plane.vsync_info3_report().unwrap();
    assert_eq!(repeat.range.entry_count, 0);
}

#[test]
fn handle_data_null_maps_to_status_invalid_handle() {
    let request = HandleDataRequest::new(0x44, DxgkHandleType::Allocation, false);
    assert_eq!(request.validate(), Ok(()));
    let resolved = resolve_handle_data_request(&request, Some(0x1234)).unwrap();
    assert_eq!(resolved, HandleResolution::Resolved(0x1234));
    assert_eq!(resolved.ddi_status(), NtStatus::SUCCESS);

    let null = resolve_handle_data_request(&request, None).unwrap();
    assert_eq!(null, HandleResolution::InvalidHandle);
    assert_eq!(null.ddi_status(), NtStatus::INVALID_HANDLE);
    assert_eq!(null.ddi_status().raw(), 0xC000_0008_u32 as i32);
    assert_eq!(
        resolve_handle_data(None),
        HandleResolution::<usize>::InvalidHandle
    );
}

#[test]
fn handle_data_device_specific_only_valid_for_allocation() {
    // Learn DXGKCB_GETHANDLEDATA remarks: DeviceSpecific is valid only
    // when Type == DXGK_HANDLE_ALLOCATION.
    let allocation_device = HandleDataRequest::new(1, DxgkHandleType::Allocation, true);
    assert_eq!(allocation_device.validate(), Ok(()));
    assert_eq!(
        resolve_handle_data_request(&allocation_device, Some(0x9000)),
        Ok(HandleResolution::Resolved(0x9000))
    );
    let resource_plain = HandleDataRequest::new(2, DxgkHandleType::Resource, false);
    assert_eq!(resource_plain.validate(), Ok(()));
    let resource_device = HandleDataRequest::new(2, DxgkHandleType::Resource, true);
    assert_eq!(
        resource_device.validate(),
        Err(HandleContractError::DeviceSpecificRequiresAllocation)
    );
    assert_eq!(
        resolve_handle_data_request(&resource_device, Some(0x9000)),
        Err(HandleContractError::DeviceSpecificRequiresAllocation)
    );
}

#[test]
fn handle_parent_null_maps_to_status_invalid_handle() {
    let resolved = resolve_handle_parent(Some(0x77));
    assert_eq!(resolved, HandleResolution::Resolved(0x77));
    assert_eq!(resolved.ddi_status(), NtStatus::SUCCESS);
    let null = resolve_handle_parent(None);
    assert_eq!(null, HandleResolution::InvalidHandle);
    assert_eq!(null.ddi_status(), NtStatus::INVALID_HANDLE);
}

#[test]
fn enum_handle_children_null_end_vs_unexpected() {
    // Learn DXGKCB_ENUMHANDLECHILDREN: zero-based Index; NULL when
    // Index exceeds child count (expected end of enumeration); unexpected
    // NULL (invalid parent handle / lifetime) => STATUS_INVALID_HANDLE.
    let first = resolve_enum_handle_children(0, 2, Some(0xA1));
    assert_eq!(first, HandleResolution::Resolved(0xA1));
    assert_eq!(first.ddi_status(), NtStatus::SUCCESS);
    let second = resolve_enum_handle_children(1, 2, Some(0xA2));
    assert_eq!(second, HandleResolution::Resolved(0xA2));
    let end = resolve_enum_handle_children(2, 2, None);
    assert_eq!(end, HandleResolution::EnumerationEnd);
    assert_eq!(end.ddi_status(), NtStatus::SUCCESS);
    let empty_end = resolve_enum_handle_children(0, 0, None);
    assert_eq!(empty_end, HandleResolution::EnumerationEnd);
    let unexpected = resolve_enum_handle_children(1, 2, None);
    assert_eq!(unexpected, HandleResolution::InvalidHandle);
    assert_eq!(unexpected.ddi_status(), NtStatus::INVALID_HANDLE);
}

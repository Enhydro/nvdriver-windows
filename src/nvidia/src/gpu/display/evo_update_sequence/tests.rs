use super::*;

fn core_wait(budget: u16) -> UpdateSequence {
    let mut seq = UpdateSequence::with_poll_budget(
        WindowOwnership::AssignedToHead,
        SupervisorBackend::RmInternal,
        NonZeroU16::new(budget).expect("nonzero polling budget"),
    );
    assert_eq!(seq.step(), Step::PrepareDpStream);
    assert_eq!(
        seq.observe(Event::ActionSucceeded),
        Ok(Step::ArmPairNotifiers)
    );
    assert_eq!(
        seq.observe(Event::ActionSucceeded),
        Ok(Step::PublishCoreUpdate)
    );
    assert_eq!(
        seq.observe(Event::ActionSucceeded),
        Ok(Step::PublishWindowUpdate)
    );
    assert_eq!(
        seq.observe(Event::ActionSucceeded),
        Ok(Step::WaitCoreNotifier)
    );
    seq
}

#[test]
fn interlock_publishes_both_puts_before_either_notifier_poll() {
    let mut seq = core_wait(4);
    let finished = [0x8000_0000, 0, 2, 1];
    assert_eq!(
        seq.observe_core_record(&finished),
        Ok(Step::ClearCoreNotifier)
    );
    assert_eq!(
        seq.observe(Event::ActionSucceeded),
        Ok(Step::FinishDpStream)
    );
    assert_eq!(
        seq.observe(Event::ActionSucceeded),
        Ok(Step::WaitWindowNotifier)
    );
    assert_eq!(
        seq.observe_window_record(&finished),
        Ok(Step::VerifyScanout)
    );
    assert_eq!(seq.observe(Event::ActionSucceeded), Ok(Step::Complete));
}

#[test]
fn notifier_status_records_never_complete_early_or_ignore_invalid_status() {
    for encoded in 0..=3u32 {
        let mut seq = core_wait(4);
        let words = [encoded << 30, 0, 1, 0];
        match encoded {
            0 | 1 => {
                assert_eq!(seq.observe_core_record(&words), Ok(Step::WaitCoreNotifier));
                assert_eq!(seq.failure(), None);
            }
            2 => {
                assert_eq!(seq.observe_core_record(&words), Ok(Step::ClearCoreNotifier));
            }
            _ => {
                assert_eq!(
                    seq.observe_core_record(&words),
                    Err(CompletionError::Notifier(
                        super::super::evo_notifier::NotifierError::InvalidStatus
                    ))
                );
                assert_eq!(seq.step(), Step::HoldForQuiescence);
                assert_eq!(
                    seq.failure(),
                    Some(CompletionFailure::Notifier(
                        super::super::evo_notifier::NotifierError::InvalidStatus
                    ))
                );
            }
        }
    }
}

#[test]
fn bounded_snapshot_wait_times_out_and_holds_inflight_dma() {
    let mut seq = core_wait(2);
    let begun = [0x4000_0000, 0, 1, 0];
    assert_eq!(seq.observe_core_record(&begun), Ok(Step::WaitCoreNotifier));
    assert_eq!(seq.observe_core_record(&begun), Ok(Step::HoldForQuiescence));
    assert_eq!(seq.failure(), Some(CompletionFailure::Timeout));
}

#[test]
fn poll_budget_exhaustion_holds_after_exactly_the_configured_samples() {
    let begun = [0x4000_0000, 0, 1, 0];
    for budget in 1..=16 {
        let mut seq = core_wait(budget);
        for _ in 1..budget {
            assert_eq!(seq.observe_core_record(&begun), Ok(Step::WaitCoreNotifier));
        }
        assert_eq!(seq.observe_core_record(&begun), Ok(Step::HoldForQuiescence));
        assert_eq!(seq.failure(), Some(CompletionFailure::Timeout));
    }
}

#[test]
fn malformed_or_short_dma_records_are_classified_without_releasing_resources() {
    let mut seq = core_wait(3);
    assert_eq!(
        seq.observe_core_record(&[0; 3]),
        Err(CompletionError::Notifier(
            super::super::evo_notifier::NotifierError::BufferTooShort
        ))
    );
    assert_eq!(seq.step(), Step::HoldForQuiescence);
    assert_eq!(
        seq.failure(),
        Some(CompletionFailure::Notifier(
            super::super::evo_notifier::NotifierError::BufferTooShort
        ))
    );
}

#[test]
fn ownership_notifier_timeout_is_bounded_before_modeset_pair() {
    let mut seq = UpdateSequence::with_poll_budget(
        WindowOwnership::Unassigned,
        SupervisorBackend::RmInternal,
        NonZeroU16::new(1).unwrap(),
    );
    assert_eq!(
        seq.observe(Event::ActionSucceeded),
        Ok(Step::PublishOwnershipUpdate)
    );
    assert_eq!(
        seq.observe(Event::ActionSucceeded),
        Ok(Step::WaitOwnershipNotifier)
    );
    assert_eq!(
        seq.observe_core_record(&[0, 0, 1, 0]),
        Ok(Step::HoldForQuiescence)
    );
    assert_eq!(seq.failure(), Some(CompletionFailure::Timeout));
}

#[test]
fn transport_or_readback_failure_is_distinct_and_holds_after_put() {
    let mut seq = core_wait(3);
    assert_eq!(seq.observe(Event::Failure), Ok(Step::HoldForQuiescence));
    assert_eq!(seq.failure(), Some(CompletionFailure::TransportOrReadback));
}

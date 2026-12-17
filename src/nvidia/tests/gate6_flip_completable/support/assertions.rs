//! Shared publish-trace and accepted-program assertions for the
//! completable-flip proof modules.

use super::executor::ProgramResult;
use super::fixtures::trace_events;
use super::harness::CompletableHarness;
use nv_win_core::gpu::display::evo_publish_ack::{
    PublishAckAction, PublishEvent, PublishOutcome, PublishTrace,
    DEFAULT_GET_READ_CEILING_PER_CHANNEL,
};

pub(crate) fn assert_full_publish_trace(trace: &PublishTrace) {
    let events = trace_events(trace);
    assert_eq!(
        events,
        vec![
            PublishEvent::Rearm,
            PublishEvent::AppendCore,
            PublishEvent::AppendWindow,
            PublishEvent::PutCore,
            PublishEvent::PutWindow,
            PublishEvent::SampleCoreGets,
            PublishEvent::SampleWindowGets,
            PublishEvent::CoreFinished,
            PublishEvent::WindowFinished,
            PublishEvent::Ack,
        ]
    );
    let core_put = events
        .iter()
        .position(|event| *event == PublishEvent::PutCore)
        .unwrap();
    let window_put = events
        .iter()
        .position(|event| *event == PublishEvent::PutWindow)
        .unwrap();
    assert_eq!(window_put, core_put + 1, "PUTs adjacent, no GET between");
}

pub(crate) fn assert_programmed_accepted(harness: &CompletableHarness<'_>, result: &ProgramResult) {
    assert_eq!(result.outcome, PublishOutcome::Accepted);
    assert_eq!(result.action, PublishAckAction::SampleAndAck);
    assert!(result.refusal_batch.is_none());
    assert_full_publish_trace(&result.trace);
    let ceiling = DEFAULT_GET_READ_CEILING_PER_CHANNEL;
    assert!(result.core_get_reads <= ceiling);
    assert!(result.window_get_reads <= ceiling);
    assert_eq!(
        harness.executor.core_get, harness.executor.core_put,
        "bounded GET sampling reached Core PUT"
    );
    assert_eq!(
        harness.executor.window_get, harness.executor.window_put,
        "bounded GET sampling reached Window PUT"
    );
}

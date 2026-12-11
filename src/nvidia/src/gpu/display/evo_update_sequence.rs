//! Pure ordering for the synchronous first EVO modeset UPDATE.
#![forbid(unsafe_code)]

use super::{evo_method_stream::WindowOwnership, evo_notifier::NotifierStatus};

/// Full GSP-RM modesets use RmInternal. Direct observation describes Nouveau's
/// non-GSP backend and requires evidence from its supervisor handler.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum SupervisorBackend {
    RmInternal,
    NouveauDirect,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum SupervisorStage {
    Sv1,
    Sv2,
    Sv3,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Step {
    ArmOwnershipNotifier,
    PublishOwnershipUpdate,
    WaitOwnershipNotifier,
    ClearOwnershipNotifier,
    VerifyOwnership,
    PrepareDpStream,
    ArmPairNotifiers,
    PublishCoreUpdate,
    PublishWindowUpdate,
    WaitCoreNotifier,
    ClearCoreNotifier,
    FinishDpStream,
    WaitWindowNotifier,
    VerifyScanout,
    Complete,
    Failed,
    HoldForQuiescence,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Event {
    /// An action succeeded, including hardware readback for Verify steps.
    ActionSucceeded,
    CoreNotifier(NotifierStatus),
    WindowNotifier(NotifierStatus),
    /// A direct supervisor stage was serviced and acknowledged. The caller
    /// associates the event with this transaction before presenting it.
    SupervisorHandled(SupervisorStage),
    /// The caller's bounded wait expired or a transport/readback check failed.
    Failure,
    Timeout,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum SequenceError {
    UnexpectedEvent,
}

/// Caller-driven and serialized. Publish both halves before polling either
/// notifier. The caller owns the rings, hardware evidence, deadlines and I/O.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct UpdateSequence {
    step: Step,
    /// None means either supervisor ownership is internal or all direct stages completed.
    next_supervisor: Option<SupervisorStage>,
    core_finished: bool,
    put_published: bool,
}

impl UpdateSequence {
    pub const fn new(ownership: WindowOwnership, backend: SupervisorBackend) -> Self {
        Self {
            step: match ownership {
                WindowOwnership::Unassigned => Step::ArmOwnershipNotifier,
                WindowOwnership::AssignedToHead => Step::PrepareDpStream,
            },
            next_supervisor: match backend {
                SupervisorBackend::RmInternal => None,
                SupervisorBackend::NouveauDirect => Some(SupervisorStage::Sv1),
            },
            core_finished: false,
            put_published: false,
        }
    }

    pub const fn step(&self) -> Step {
        self.step
    }

    pub const fn expected_supervisor(&self) -> Option<SupervisorStage> {
        match self.step {
            Step::PublishWindowUpdate | Step::WaitCoreNotifier => self.next_supervisor,
            _ => None,
        }
    }

    pub fn observe(&mut self, event: Event) -> Result<Step, SequenceError> {
        use Event::*;
        use Step::*;

        // nvkms-evo.c:438–483, nvkms-modeset.c:2443–2497, and
        // nvkms-evo3.c:3096–3124. Ownership is its own Core-only transaction.
        self.step = match (self.step, event) {
            (Complete | Failed | HoldForQuiescence, _) => {
                return Err(SequenceError::UnexpectedEvent);
            }
            (step, Failure | Timeout) => {
                if self.put_published
                    || matches!(
                        step,
                        PublishOwnershipUpdate | PublishCoreUpdate | PublishWindowUpdate
                    )
                {
                    HoldForQuiescence
                } else {
                    Failed
                }
            }
            (ArmOwnershipNotifier, ActionSucceeded) => PublishOwnershipUpdate,
            (PublishOwnershipUpdate, ActionSucceeded) => {
                self.put_published = true;
                WaitOwnershipNotifier
            }
            (WaitOwnershipNotifier, CoreNotifier(NotifierStatus::Finished)) => {
                ClearOwnershipNotifier
            }
            (WaitOwnershipNotifier, CoreNotifier(_)) => WaitOwnershipNotifier,
            (ClearOwnershipNotifier, ActionSucceeded) => VerifyOwnership,
            (VerifyOwnership, ActionSucceeded) => PrepareDpStream,
            (PrepareDpStream, ActionSucceeded) => ArmPairNotifiers,
            (ArmPairNotifiers, ActionSucceeded) => PublishCoreUpdate,
            (PublishCoreUpdate, ActionSucceeded) => {
                self.put_published = true;
                PublishWindowUpdate
            }
            (PublishWindowUpdate, ActionSucceeded) => WaitCoreNotifier,
            (WaitCoreNotifier, CoreNotifier(status)) => {
                self.core_finished |= status == NotifierStatus::Finished;
                self.after_core_evidence()
            }
            (PublishWindowUpdate | WaitCoreNotifier, SupervisorHandled(stage))
                if self.expected_supervisor() == Some(stage) =>
            {
                // Nouveau gv100.c:835–890 (GA102 direct registration in
                // ga102.c:130). Handle and acknowledge each phase in order.
                self.next_supervisor = match stage {
                    SupervisorStage::Sv1 => Some(SupervisorStage::Sv2),
                    SupervisorStage::Sv2 => Some(SupervisorStage::Sv3),
                    SupervisorStage::Sv3 => None,
                };
                self.after_core_evidence()
            }
            (ClearCoreNotifier, ActionSucceeded) => FinishDpStream,
            (FinishDpStream, ActionSucceeded) => WaitWindowNotifier,
            (WaitWindowNotifier, WindowNotifier(NotifierStatus::Finished)) => VerifyScanout,
            (WaitWindowNotifier, WindowNotifier(_)) => WaitWindowNotifier,
            (VerifyScanout, ActionSucceeded) => Complete,
            _ => return Err(SequenceError::UnexpectedEvent),
        };
        Ok(self.step)
    }

    fn after_core_evidence(&self) -> Step {
        if self.step == Step::WaitCoreNotifier
            && self.core_finished
            && self.next_supervisor.is_none()
        {
            Step::ClearCoreNotifier
        } else {
            self.step
        }
    }
}

use super::state::GuiRefreshData;
use std::path::PathBuf;

#[derive(Clone, Debug, PartialEq, Eq)]
#[cfg_attr(not(windows), allow(dead_code))]
pub(super) enum GuiWorkerResult {
    Refresh(Box<GuiRefreshData>),
    Export(Result<PathBuf, String>),
    Failure(String),
}

#[derive(Default)]
#[cfg_attr(not(windows), allow(dead_code))]
pub(super) struct GuiWorkerState {
    pub(super) generation: u64,
    pending: bool,
    pub(super) started: Option<std::time::Instant>,
    result: Option<GuiWorkerResult>,
}

#[derive(Clone, Default)]
#[cfg_attr(not(windows), allow(dead_code))]
pub struct GuiWorkerSlot(pub(super) std::sync::Arc<std::sync::Mutex<GuiWorkerState>>);

impl std::fmt::Debug for GuiWorkerSlot {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        formatter
            .debug_struct("GuiWorkerSlot")
            .field("pending", &self.pending())
            .finish()
    }
}

impl PartialEq for GuiWorkerSlot {
    fn eq(&self, other: &Self) -> bool {
        std::sync::Arc::ptr_eq(&self.0, &other.0)
    }
}

impl Eq for GuiWorkerSlot {}

#[cfg_attr(not(windows), allow(dead_code))]
impl GuiWorkerSlot {
    pub(super) fn begin(&self) -> Option<u64> {
        let mut slot = self.0.lock().ok()?;
        if slot.pending {
            return None;
        }
        slot.generation = slot.generation.saturating_add(1);
        slot.pending = true;
        slot.started = Some(std::time::Instant::now());
        slot.result = None;
        Some(slot.generation)
    }

    pub(super) fn complete(&self, generation: u64, result: GuiWorkerResult) -> bool {
        let Ok(mut slot) = self.0.lock() else {
            return false;
        };
        if !slot.pending || slot.generation != generation {
            return false;
        }
        slot.pending = false;
        slot.started = None;
        slot.result = Some(result);
        true
    }

    pub(super) fn take(&self) -> Option<GuiWorkerResult> {
        self.0.lock().ok().and_then(|mut slot| slot.result.take())
    }

    pub(super) fn pending(&self) -> bool {
        self.0.lock().map(|slot| slot.pending).unwrap_or(false)
    }

    pub(super) fn expire_after(&self, timeout: std::time::Duration) -> bool {
        let Ok(mut slot) = self.0.lock() else {
            return false;
        };
        let expired = slot
            .started
            .is_some_and(|started| started.elapsed() >= timeout);
        if expired && slot.pending {
            slot.pending = false;
            slot.started = None;
            slot.generation = slot.generation.saturating_add(1);
            slot.result = Some(GuiWorkerResult::Failure(
                "read-only query exceeded its UI wait limit".to_owned(),
            ));
            true
        } else {
            false
        }
    }
}

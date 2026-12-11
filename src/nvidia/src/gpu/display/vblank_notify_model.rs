//! Hardware-sourced vblank notify chain (pure, heap-free, no WDK types).
//!
//! Encodes the honest interim from `docs/PRESENT_HANG_AUDIT.md` as code:
//! a `NotifyInterrupt` is produced ONLY by a `HardwareVblank` event from an
//! armed head. `SoftwareTick` is explicitly ignored (counters stay frozen),
//! so a software timer can never become a fake-vblank source through this
//! module. Flip completion pairs ONLY when the hardware-latched address
//! matches the model's programmed address (`report_hw_latch` rejects a
//! mismatch instead of completing).
//!
//! The KMD keeps every WDK callback, BAR/MMIO access, and ISR/DPC hookup
//! (gate 5); this module decides the ordered notify operations. It composes
//! `present_model::Presenter` (flip queue, blink rules, scanline math) and
//! adds the source gate in front of it. WDK numeric interrupt values live
//! only in `present_model::InterruptKind::wdk_type`, reused here.

use super::present_model::{FlipRequest, InterruptKind, PresentError, PresentOp, Presenter};

/// Ops per `NotifyPlan` (small fixed array, no heap).
pub const MAX_NOTIFY_OPS: usize = 8;
/// EVO heads addressable by `arm_head` (head 0..3 recorded; the presenter
/// source stays 0 — single-source miniport, mapping documented, not probed).
pub const MAX_VBLANK_HEADS: u8 = 4;

/// Where vblank may originate. `None` is the power-on state: every
/// `hardware_vblank` fails closed until a head is armed.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum VblankSource {
    None,
    HardwareHead { head: u8 },
}

/// Ordered ops the KMD performs for one hardware vblank.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum NotifyOp {
    NotifyInterrupt {
        kind: InterruptKind,
        target_id: u32,
        address: u64,
    },
    NotifyDpc,
    CompleteFlip {
        present_id: u64,
        address: u64,
    },
}

/// One vblank plan: fixed array + length, byte-encodable for determinism.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct NotifyPlan {
    pub ops: [Option<NotifyOp>; MAX_NOTIFY_OPS],
    pub len: usize,
}

impl NotifyPlan {
    pub const fn empty() -> Self {
        Self {
            ops: [None; MAX_NOTIFY_OPS],
            len: 0,
        }
    }

    pub fn push(&mut self, op: NotifyOp) -> Result<(), ChainError> {
        if self.len >= MAX_NOTIFY_OPS {
            return Err(ChainError::Present(PresentError::QueueFull));
        }
        match self.ops.get_mut(self.len) {
            Some(slot) => {
                *slot = Some(op);
                self.len += 1;
                Ok(())
            }
            None => Err(ChainError::Present(PresentError::QueueFull)),
        }
    }
}

/// Stable chain failures (NOT numeric NTSTATUS; the KMD maps them).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ChainError {
    BadHead,
    NoVblankSource,
    AddressMismatch,
    Present(PresentError),
}

/// The chain: source gate in front of a `Presenter`.
#[derive(Clone, Copy, Debug)]
pub struct VblankNotifyChain {
    presenter: Presenter,
    source: VblankSource,
    /// `presenter.vblank` at the last emitted `NotifyInterrupt`.
    notified_vblank: u32,
}

impl VblankNotifyChain {
    pub const fn new(target_id: u32, htotal: u32, vtotal: u32, vactive: u32) -> Self {
        Self {
            presenter: Presenter::new(target_id, htotal, vtotal, vactive),
            source: VblankSource::None,
            notified_vblank: 0,
        }
    }

    /// Arm a hardware head as the vblank source. Rejects heads the
    /// hardware has no routing for; does not enable interrupts (that is
    /// `control_interrupt`, tracked separately like the OS drives it).
    pub fn arm_head(&mut self, head: u8) -> Result<(), ChainError> {
        if head >= MAX_VBLANK_HEADS {
            return Err(ChainError::BadHead);
        }
        self.source = VblankSource::HardwareHead { head };
        Ok(())
    }

    pub fn disarm(&mut self) {
        self.source = VblankSource::None;
    }

    pub fn source(&self) -> VblankSource {
        self.source
    }

    /// Mirror of the OS `ControlInterrupt` enable (single plane, one
    /// queued flip enforced inside the presenter).
    pub fn control_interrupt(&mut self, kind: InterruptKind, enable: bool) {
        self.presenter.control_interrupt(kind, enable);
    }

    /// Queue one flip (single plane enforced inside the presenter).
    pub fn queue_flip(&mut self, req: FlipRequest) -> Result<(), ChainError> {
        self.presenter
            .request_flip(0, req, 1)
            .map_err(ChainError::Present)
    }

    /// Visibility follows the blink rule (never visible without a
    /// programmed address) enforced inside the presenter.
    pub fn set_visibility(&mut self, visible: bool) -> Result<(), ChainError> {
        self.presenter
            .set_visibility(0, visible)
            .map_err(ChainError::Present)
    }

    fn programmed_address(&self) -> u64 {
        match self.presenter.sources.first() {
            Some(s) => s.programmed_address,
            None => 0,
        }
    }

    /// Gate-5 ISR hook, pure half: the KMD passes the address its ISR
    /// latched from hardware. A mismatch is a stale/torn latch — reject it
    /// instead of completing a flip against the wrong frame.
    pub fn report_hw_latch(&self, hw_address: u64) -> Result<(), ChainError> {
        if hw_address != self.programmed_address() {
            return Err(ChainError::AddressMismatch);
        }
        Ok(())
    }

    /// One real retrace from the armed head. Advances the monotonic vblank
    /// counter and latches at most one flip (presenter rules); emits
    /// `NotifyInterrupt` + `NotifyDpc` exactly when interrupts are enabled,
    /// and `CompleteFlip` for the latched flip with the latched address.
    /// Fails closed when disarmed or when the head does not match.
    pub fn hardware_vblank(&mut self, head: u8) -> Result<NotifyPlan, ChainError> {
        match self.source {
            VblankSource::HardwareHead { head: armed } if armed == head => {}
            _ => return Err(ChainError::NoVblankSource),
        }
        let plan = self.presenter.on_vblank(0).map_err(ChainError::Present)?;
        let mut out = NotifyPlan::empty();
        let address = self.programmed_address();
        let mut i = 0;
        while i < plan.len {
            match plan.ops.get(i) {
                Some(Some(PresentOp::NotifyVsync {
                    target_id,
                    address: _,
                })) => {
                    out.push(NotifyOp::NotifyInterrupt {
                        kind: self.presenter.interrupt,
                        target_id: *target_id,
                        address,
                    })?;
                    self.notified_vblank = self.presenter.vblank;
                }
                Some(Some(PresentOp::NotifyDpc)) => {
                    out.push(NotifyOp::NotifyDpc)?;
                }
                // Hardware programming belongs to gate 5: the chain records
                // the latched address in `address` but never emits it.
                Some(Some(PresentOp::ProgramScanout { .. })) => {}
                Some(Some(PresentOp::RetireFlip { present_id })) => {
                    out.push(NotifyOp::CompleteFlip {
                        present_id: *present_id,
                        address,
                    })?;
                }
                _ => break,
            }
            i += 1;
        }
        Ok(out)
    }

    /// A software timer tick. Deliberately a no-op returning the frozen
    /// counters: timers must never advance vblank or scanline state, so no
    /// fake-vblank source can flow through this module. Takes `&self` to
    /// prove no mutation at the type level.
    pub fn software_tick(&self) -> (u32, u64) {
        (self.presenter.vblank, self.presenter.tick)
    }

    pub fn scanline(&self) -> (u32, bool) {
        self.presenter.scanline()
    }

    pub fn vblank(&self) -> u32 {
        self.presenter.vblank
    }

    pub fn notified_vblank(&self) -> u32 {
        self.notified_vblank
    }
}

/// Stable byte encoding of a notify plan (determinism checks). Four words
/// per op; interrupt addresses above 4 GiB are truncated to the low word
/// (test vectors stay below it; the KMD uses the full `u64`).
pub fn encode_notify_plan(plan: &NotifyPlan, out: &mut [u8]) -> usize {
    let mut pos = 0usize;
    let mut i = 0;
    while i < plan.len {
        let op = match plan.ops.get(i) {
            Some(Some(o)) => *o,
            _ => break,
        };
        let (tag, a, b, c) = op_code(&op);
        pos = push_u32(out, pos, tag);
        pos = push_u32(out, pos, a);
        pos = push_u32(out, pos, b);
        pos = push_u32(out, pos, c);
        i += 1;
    }
    pos
}

fn op_code(op: &NotifyOp) -> (u32, u32, u32, u32) {
    match *op {
        NotifyOp::NotifyInterrupt {
            kind,
            target_id,
            address,
        } => (1, kind.wdk_type(), target_id, address as u32),
        NotifyOp::NotifyDpc => (2, 0, 0, 0),
        NotifyOp::CompleteFlip {
            present_id,
            address,
        } => (3, present_id as u32, address as u32, 0),
    }
}

fn push_u32(out: &mut [u8], pos: usize, v: u32) -> usize {
    if pos.saturating_add(4) > out.len() {
        return pos;
    }
    match out.get_mut(pos..pos + 4) {
        Some(slot) => {
            let b = v.to_le_bytes();
            slot[0] = b[0];
            slot[1] = b[1];
            slot[2] = b[2];
            slot[3] = b[3];
            pos + 4
        }
        None => pos,
    }
}

#[cfg(test)]
#[path = "vblank_notify_model/tests.rs"]
mod tests;

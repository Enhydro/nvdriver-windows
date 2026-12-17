//! Harness step operations: submit, program, proven-vblank delivery, drain,
//! and TDR restart. Each operation updates the emitted-token ledger and
//! checks the cross-model invariants before returning.

use super::executor::{ProgramMode, ProgramResult};
use super::fixtures::*;
use super::harness::{CompletableHarness, DeliverError};
use nv_win_core::gpu::display::evo_notifier::NOTIFIER_DWORDS;
use nv_win_core::gpu::display::flip_chain_model::{
    DrainReason, FlipChainBatch, FlipChainError, FlipSubmit, HardwareVblank, SubmitResult, SyncMode,
};
use nv_win_core::gpu::display::present_model::PresentFormat;
use nv_win_core::gpu::display::scanout_presenter::accept_proven_vblank;

impl<'a> CompletableHarness<'a> {
    pub(crate) fn try_submit(&mut self, req: FlipSubmit) -> Result<SubmitResult, FlipChainError> {
        let result = self.chain.submit_with_head(req);
        if result.is_ok() {
            self.sync_proof();
        }
        self.check_invariants();
        result
    }

    pub(crate) fn submit(&mut self, buffer: usize) -> SubmitResult {
        self.try_submit(FlipSubmit {
            buffer,
            address: buf_va(buffer),
            segment: 1,
            pitch_bytes: PITCH,
            format: PresentFormat::B8G8R8A8,
            sync: SyncMode::VsyncLocked,
        })
        .unwrap()
    }

    pub(crate) fn try_submit_present(
        &mut self,
        buffer: usize,
    ) -> Result<SubmitResult, FlipChainError> {
        self.try_submit(FlipSubmit {
            buffer,
            address: buf_va(buffer),
            segment: 1,
            pitch_bytes: PITCH,
            format: PresentFormat::B8G8R8A8,
            sync: SyncMode::VsyncLocked,
        })
    }

    pub(crate) fn program(&mut self, token: u64, mode: ProgramMode) -> ProgramResult {
        let words = self.fresh_words();
        let result = self
            .executor
            .program(&mut self.chain, token, mode, &words, self.clock_ns);
        if let Some(batch) = result.refusal_batch {
            self.record_batch(&batch);
        }
        self.sync_proof();
        self.check_invariants();
        result
    }

    pub(crate) fn deliver_with_words(
        &mut self,
        address: u64,
        words: &[u32; NOTIFIER_DWORDS],
        ts_ns: u64,
    ) -> Result<FlipChainBatch, DeliverError> {
        self.sync_proof();
        let token =
            match accept_proven_vblank(&mut self.proof, 0, address, CLASS, words, ts_ns, true) {
                Ok(token) => token,
                Err(err) => {
                    self.check_invariants();
                    return Err(DeliverError::Proof(err));
                }
            };
        assert!(self.latch.claim(&token), "proof token claims latch slot");
        let latched = self.latch.drain_one().expect("claimed latch drains");
        let event = HardwareVblank {
            ts_ns: latched.ts_ns,
            vsync_boundary: latched.vsync_boundary,
            proven_address: latched.proven_address,
        };
        let result = self.chain.on_hardware_vblank(event);
        self.proof.note_dpc_drained();
        match result {
            Ok(batch) => {
                self.record_batch(&batch);
                self.sync_proof();
                self.check_invariants();
                Ok(batch)
            }
            Err(err) => {
                self.check_invariants();
                Err(DeliverError::Chain(err))
            }
        }
    }

    pub(crate) fn deliver_fresh(
        &mut self,
        address: u64,
        ts_ns: u64,
    ) -> Result<FlipChainBatch, DeliverError> {
        let words = self.fresh_words();
        self.deliver_with_words(address, &words, ts_ns)
    }

    pub(crate) fn drain(
        &mut self,
        ts_ns: u64,
        reason: DrainReason,
    ) -> Result<FlipChainBatch, FlipChainError> {
        let result = self.chain.drain(ts_ns, reason);
        match result {
            Ok(batch) => {
                self.record_batch(&batch);
                self.sync_proof();
                self.check_invariants();
                Ok(batch)
            }
            Err(err) => {
                self.check_invariants();
                Err(err)
            }
        }
    }

    pub(crate) fn restart_after_tdr(&mut self) {
        self.chain.restart_after_tdr().unwrap();
        self.sync_proof();
        self.check_invariants();
    }
}

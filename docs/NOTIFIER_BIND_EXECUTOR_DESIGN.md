# Notifier-binding executor + IRQ-tick sampler design (Item 3)

**[A]** Static design + host-tested core model (`[V]` offline only;
no `[VM]`/`[H]` claim). Scope of this lane: core + docs only. The
kernel seats already exist on main
(`kernel-wddm/src/vblank_chain.rs`: `note_notifier_binding`,
`note_notifier_mapped`, `sample_notifier_snapshot`, all
`pub(crate)` with zero executor callers today **[A]**); the KMD
lead owns driving them. This doc designs the PASSIVE-level
executor that calls those seats, and how real IRQ events reach
the sampler. The core model is
`src/nvidia/src/gpu/display/notifier_bind_model.rs` (unit tests
`notifier_bind_model/tests.rs`, fuzz `tests/fuzz_notifier_bind.rs`).

Ticket provenance: roadmap §11.7 Item 3 as dispatched (the
§11.7 text lives on `wt/kmd-enable-roadmap`, not yet on main);
the binding rules it must satisfy are the ones already pinned in
`docs/STAGE_B_FLIP_WIRING_PLAN.md` §8 (C3 seat contract), §11.4
(notifier re-arm ownership, pre-mapped record page), §11.5
(executor IRQL split), and `docs/OQ_W1_NOTIFIER_SNAPSHOT.md`
(record pin). Where those sources conflict, the conflict is
named below, not papered over.

**G5-7 rulings:** the four §6 open questions are ruled in
[`G5_7_DESIGN_RULINGS.md`](G5_7_DESIGN_RULINGS.md) — PRESENT_COUNT
required as a secondary proof gate, §11.4 pre-mapped sampler refresh
primary with CommitVidPn as the pre-C3 fallback, §11.5 IRQL split
accepted, and a monotonic binding-generation follow-up. **[A]**

## 1. Record pin (cited, not re-derived)

- 16-byte record, `NV_DISP_NOTIFIER_SIZEOF = 0x10`; dword 0:
  PRESENT_COUNT 7:0, FIELD 8, FLIP_TYPE 9, STATUS 31:30
  (0 NOT_BEGUN, 1 BEGUN, 2 FINISHED); dword 1 reserved;
  dwords 2/3 TIMESTAMP_LO/HI. Source:
  `open-gpu-kernel-modules/src/common/sdk/nvidia/inc/class/clc67d.h`
  (`NV_DISP_NOTIFIER*` block), as pinned in
  `docs/OQ_W1_NOTIFIER_SNAPSHOT.md` §Record layout. The in-tree
  core decoder is `evo_notifier::decode_notifier`, class-
  independent (`C67dCore` is the GA104 core-channel class,
  `NVC67D_CORE_CHANNEL_DMA 0xC67D`, same pin).
- Address rule (pin §Address): record VA = core-sync ctxdma
  base + `record_index * 16`, `record_index` = the
  `SET_NOTIFIER_CONTROL` OFFSET field (bits 11:4) chosen by the
  modeset executor; `SET_NOTIFIER_CONTROL` method `0x20C`
  (MODE bit 0, OFFSET bits 11:4 in 16-byte units, NOTIFY bit 12)
  per the same pin (verified there against `clc67d.h`). The
  sampler does no aperture arithmetic of its own (plan §8: the
  executor resolves and stores the record PA).
- Validity rule (pin §Validity): `valid=true` only when the
  ctxdma-notifier programming is live AND the sampled words
  decode sanely (status enum valid; nvkms timestamp rule:
  timestamp present iff status != NOT_BEGUN, `low != 1`,
  `high != 0`). Sampling is 4 volatile 32-bit reads; torn reads
  are decode-guarded, never trusted.

## 2. Executor protocol (state machine)

One binder, four phases (`Unbound -> Staged -> Bound`, plus one
withdrawn VA awaiting release). IRQL/lock per step (§11.5 split:
map/unmap PASSIVE outside `state_lock`; publish/withdraw under
`state_lock` at <= DISPATCH; sampler reads any IRQL on the
mapped VA, bounded 4 reads, no map under the lock ever).

| Step | IRQL / lock | Core call | Kernel seats (main) |
| --- | --- | --- | --- |
| stage | PASSIVE, no lock | `stage(pa, mapper)` maps the 4 KiB page first; VA stays invisible | (executor's own PASSIVE map; no seat yet) |
| publish | <=DISPATCH, `state_lock` | `publish(chain, readiness)`: chain epoch bump + readiness bind/clear, then VA visible | `note_notifier_binding(pa)` then `note_notifier_mapped(va)` — the executor holds the lock across the pair; between them the sampler fails closed (VA cleared, F-A3) |
| withdraw (rebind/stop/TDR) | <=DISPATCH, `state_lock` | `withdraw(chain, readiness, reason)`: unpublish + epoch 0 + full readiness clear in ONE step | `note_notifier_binding(0)` (unbind leg) equivalent |
| release | PASSIVE, no lock | `release_pending(mapper)`: unmap the withdrawn VA exactly once | executor's PASSIVE unmap after clear (plan §11.4 lifetime rule) |
| tick refresh | DPC <=DISPATCH, `state_lock` | `refresh_on_tick(source, reader, chain, readiness)` | `sample_notifier_snapshot` at the drain/submit-alive points |

Rebind ordering is withdraw-first (the deliberate change from a
naive stage-then-publish): a failed rebind map therefore leaves
the executor **unbound**, never stale-bound (I3). There is no
rollback-to-old-VA path to get wrong. Same-PA rebinds follow the
identical path (epoch restarts at 1 after unbind zeroes it —
landed chain semantics pinned by
`vblank_notify_model::tests::notifier_binding_epoch_bumps_on_rebind_and_zeroes_on_unbind`;
safety across the alias comes from the withdraw-time clear, see
§5 residual).

## 3. IRQ -> sampler path (no synthetic source)

```
PDISP head-timing IRQ (real hardware)
  -> ISR claim (irq_demux_model decode/ack, SPSC ring; landed G6-11)
  -> DPC drain under state_lock
       -> refresh_on_tick(TickSource::CrtcVsyncIrq, ...)   <-- ONLY source
            reads ONLY the published VA (4 volatile reads)
            decode + epoch-vs-readiness check
            -> readiness.note_snapshot(words, valid)
       -> proven gate consumes the refreshed snapshot
```

- `TickSource::{SyntheticTimer, DisplayOnlyTimer}` are refused
  before any record read and mutate nothing (pinned by
  `only_the_crtc_vsync_irq_may_refresh_the_sample` + fuzz).
  The display-only KMDOD timer keeps serving type 5 only; it can
  never drive this sampler.
- Refresh points are executor points, not the ISR: submit-ahead
  and drain-next inline sampling (§11.4 primary, §11.5 table),
  plus the DPC tick here. The ISR itself never samples; it
  admits only from the published snapshot. Consequence pinned
  by test: the last flip completes on a *later* vblank whose tick
  first observes FINISHED, with no executor call in between.
- Conflict recorded, not resolved here: `OQ_W1_NOTIFIER_SNAPSHOT`
  §Seat spec prescribes sampling at CommitVidPn (PASSIVE refresh
  seat) — that is the pre-C3 fallback in §11.4 terms. §11.4's
  pre-mapped primary (above) supersedes it once C3 pre-mapping
  lands; §11.5 is marked "proposed resolution, pending G5-7
  ruling" in the plan. Adopting the §11.4 primary is therefore
  **[A] design, pending that ruling** — flagged, not assumed.

## 4. Invariants (host-pinned)

- I1: a VA is sampler-visible only after its map succeeded and
  only through `publish`.
- I2: a published VA is never unmapped; a VA is unmapped at
  most once, only via `release_pending` after withdraw.
- I3: `withdraw` unpublishes + clears readiness in one locked
  step; a failed rebind is fail-closed (unbound).
- I4: the sampler never reads a staged, withdrawn, or released
  VA; non-IRQ sources never read at all.
- I5: chain epoch == readiness epoch whenever bound; epoch
  mismatch at the sample site publishes invalid, never stale.
- Program gate: `may_set_program_ready` is false until a bound
  publish (staged is not bound), so `program_flip_ready` cannot
  precede the mapped binding (§11.4 invariant).

## 5. Mutant evidence `[V]`

Run against the unit suite (22 tests) on this tree; each mutant
applied singly to `notifier_bind_model.rs`, reverted after.

| Mutant | Change | Result |
| --- | --- | --- |
| M-A publish-before-map | `stage` lands directly in `Bound` | RED — 19 unit failures (`stage_maps…`, `publish_exposes…`, `program_ready…`, tick-read pins) |
| M-B skip clear-on-rebind | `withdraw` drops `readiness.clear` | RED — 3 failures (`withdraw_unpublishes…`, failed-rebind fail-closed, same-PA cleared-snapshot) |
| M-C sampler reads staged VA | tick reads `Staged` VA with `valid:true` | RED — 1 failure (`a_tick_never_reads_a_staged_va_or_a_released_one`) |
| M-D synthetic source accepted | source check removed | RED — 1 failure (`only_the_crtc_vsync_irq_may_refresh_the_sample`) |

Fuzz: `fuzz_notifier_bind` (6 seeds x 600 ops) asserts the same
invariants after every op plus deterministic replay; release
mode passes.

## 6. UNVERIFIED / open questions

1. **UNVERIFIED** [A]: the executor's actual EVO programming
   (`SET_CONTEXT_DMA_NOTIFIER` + `SET_NOTIFIER_CONTROL` writes,
   OFFSET/VA split above the 4 KiB page) is gate-5/KMD work; no
   register offset beyond the OQ-W1 pin is asserted here.
2. **Unidentified**: the MSI-X vector number/root-cause routing
   for the display interrupt is runtime-learned (gate-1
   `intr_table_probe` model), never a constant in this design;
   no vector number is invented.
3. **UNVERIFIED** [A]: present-count comparison in the proof
   (OQ-W1 residual 1) — a stale FINISHED record satisfies the
   current proof gate; whether the core proof must compare
   PRESENT_COUNT progression is G5-7/orchestrator's call.
4. **UNVERIFIED** [A]: torn-read window (OQ-W1 residual 2) —
   decode-guarded, backstopped by ts monotonicity; a
   FINISHED+garbage-timestamp torn sample is not excluded
   offline.
5. Epoch alias across withdraw/rebind (§2): safety rests on the
   withdraw-time clear + DPC replay shed, per plan F4b residual
   (b) (bounded concurrent-ISR window: at worst one spurious
   CRTC_VSYNC notify, no false completion). A monotonic
   generation that never resets would close it structurally;
   that is a chain change, not taken here.
6. §11.5 ruling pending (plan text): if the PUT/GET path must
   wait, the sampler points move; this design's DPC-tick refresh
   is the non-waiting reading.
7. Window-channel (per-window) notifier proof would be a second
   snapshot slot + chain change (OQ-W1 residual 3); out of scope.
8. Kernel-side: `MmMapIoSpaceEx` mapping flags/page granularity
   for the 4 KiB record page and the sole-writer pin extension
   when the executor lands (plan F6 recheck) are KMD-lead items;
   the core model asserts neither.

## 7. FLIP-4b: stop/TDR/restart PASSIVE release seat

`stop_vblank` / `tdr_reset` / `restart_after_tdr` clear
proof/readiness under `state_lock` but (pre-FLIP-4b) dropped the
mapped VA by zeroing `notifier_mapped_va`, leaking the 4 KiB page.
The seat now stashes the withdrawn VA as `notifier_pending_release_va`
(one pending at most; a second distinct VA while occupied is
abandoned leak-safe, never double-unmapped) and the PASSIVE DDI
seats drain it exactly once via
`dxgk::notifier_bind::release_pending_notifier_record`
(take-under-lock, then unmap outside the lock):
`DxgkDdiStopDevice` / `DxgkDdiRemoveDevice` after the
completion-poller join (Remove before the context free), and
`DxgkDdiResetFromTimeout` / `DxgkDdiRestartFromTimeout` (both
PASSIVE_LEVEL [D]) after their lock-held clears. A clear at
DIRQL/DISPATCH only stashes; the next PASSIVE seat drains (Restart
is that point for a deferred reset). §298 fix: the D3 power seat
clears under `state_lock` and drains at D3, and the D0 seat drains
again before `init_in_place` rewrites the chain (an undrained stash
there would leak); surprise removal clears under the lock but
leaves the drain to Remove/Stop. Every `stop_vblank` seat holds
`state_lock` across the clear. Non-quiesced
`unbind_notifier_record` likewise stashes instead of dropping.

Quiesce basis (SRC-2b, public WDK interrupt contract): the ISR at
DIRQL only dismisses, `DxgkCbNotifyInterrupt`s, and
`DxgkCbQueueDpc`s — it never reads the mapped VA — and the
one-per-adapter DPC sampler reads only the published VA under
`state_lock`, already zeroed by the clear. So no reader can race
the unmap once the clear has landed. Pins:
`tests/parity/test_notifier_bind_seat.py` (take-before-unmap,
poller-join ordering, TDR PASSIVE ordering, no unmap in ISR/DPC);
host lifecycle in `notifier_bind_model/tests.rs`
(`pending_release_survives_a_deferred_restart_clear_and_unmaps_once`,
`stop_clear_then_immediate_passive_release_unmaps_exactly_once`).
**[A]/[V]** offline only; no `[VM]`/`[H]` claim.

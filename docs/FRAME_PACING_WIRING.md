# Frame-pacing wiring record (P1–P8)

Static wiring record `[A]` for the offline shadow series in
`impl-spec-pacing-present.md`. No item below is GPU/VM-verified; every
runtime claim stays an OPEN item or a shadow-only klog record.

## Evidence and safety envelope

- KMD shadow seats live in
  `kernel-wddm/src/dxgk/kmdod/pacing.rs` (`PacingSeat`) inside
  `VblankChainState` under `state_lock`. They never change an
  `NTSTATUS`, `DXGK_DRIVERCAPS` field, or any flip-chain decision.
- Caps frozen as-is: `FlipCaps=0x2`, `MaxQueuedFlipOnVSync=1`,
  `WDDMVersion=0x2600`, `MaxHwQueuedFlips=0`, `SchedulingCaps=0x1d`
  (existing rmapi pins stay green).
- Completions reach the seat only from a flip-chain
  `FlipChainCompletion` emitted by a proven hardware vblank
  (`Flipped`) or a drain (`FailedHonest`/`Cancelled`/`Superseded`).
  No synthetic vblank, timer, or call count advances a pacing counter.
- `SyncGPUTime` is always 0 (`frame_stats_model::SYNC_GPU_TIME`).
- Evidence tags: `[A]` static/wiring, `[V]` host tests only.

## P1 — frame statistics shadow seat (WI-1)

- Core: `frame_stats_model::StatsFeed` (`note_flipped`,
  `note_sync_sample`, `committed_presents`, `input`); per-stream
  monotonic fail-closed, unchanged on `NonMonotonic`.
- Kernel seat (`PacingSeat`): `stats: FrameStatsModel`,
  `feed: StatsFeed`, `mode_epoch: u64`, `bad_samples: u64`;
  `size_of::<PacingSeat>() <= 256` asserted in `pacing.rs`.
- Feed: `drain_one` → `feed_flip_chain` feeds `Flipped` completions
  with the accepted hardware refresh counter (`hw_accepted`);
  `FailedHonest` drains once per batch. `Cancelled`/`Superseded` feed
  no stats. Stop/TDR drains bump the epoch via `drain_failed_honest`
  and the explicit stop/TDR/restart/confirm-mode seats.
- Sync sample: QPC read in `emit_drain_notifies` (DPC, DISPATCH,
  after unlock, never DIRQL), fed under `state_lock` only when
  available.
- Logs (throttled emit phase, on change): `PaceStat`
  (`epoch`, `disjoint_reason` 0/1, `present_count_lo32`, 0) and
  `PaceBad` (`refused_count`, `last_good_present`, 0, 0).
- Live blocker: `BLOCKED-G5/BOOT` — no live stats query surface
  exists, and no `Flipped` fires until real hardware vblank proof
  lands. OQ-P1 wrap policy stays the landed low32 + disjoint-on-wrap
  default.

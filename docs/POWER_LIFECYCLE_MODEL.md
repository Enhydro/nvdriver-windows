# Power / sleep-resume / stop-device / TDR lifecycle model

**[A]** Static analysis only. No VM execution, no hardware execution. This
doc describes `src/nvidia/src/gpu/power_lifecycle_model.rs` (plus
`power_lifecycle_model/tests.rs`), the pure heap-free model of the WDDM
adapter lifecycle. The KMD keeps every WDK struct, IRP handling, mapping,
interrupt, and status code; this module decides the state transitions and
the ordered operation plans.

WDK public-doc pages cited by name (no numeric values copied; every numeric
WDK status/IRP value is UNVERIFIED and kept out of the plan encoding):
`DxgkDdiStartDevice`, `DxgkDdiSetPowerState`, `DxgkDdiStopDevice`,
`DxgkDdiNotifySurpriseRemoval`, `DxgkDdiResetFromTimeout`,
`DxgkDdiRestartFromTimeout`.

## State machine

**[A]** `Uninitialized -> Starting -> RunningD0 -> TransitioningD3 ->
SleepingD3 -> ResumingD0 -> RunningD0`, with `Stopping -> Stopped`,
`SurpriseRemoved`, and `TdrResetting` on the side. Each DDI is an event;
asynchronous phases complete via `StartComplete`, `PowerComplete`, and
`StopComplete` (modeling the OS finishing start, the power IRP, and the
stop drain). Anything outside the table is `BadTransition`, never a silent
no-op — except idempotent re-requests (`SetPowerD3` while asleep,
`SetPowerD0` while running), which return the same state with an empty plan.
New submissions are accepted only in `RunningD0`; every other state rejects
at the DDI. **[A]**

## Bring-up and teardown order

**[A]** Bring-up: PCI/BAR mapping -> interrupts -> GSP-RM boot -> VidMm ->
fences -> channels -> VidSch -> display/EVO. Teardown is the strict reverse:
display -> channels -> VidMm -> GSP-RM -> interrupts -> BAR unmap, and the
test pins the subsystem-tag sequence `[5,4,3,2,1,1]` against bring-up
`[1,1,2,3,3,4,4,5]`. `StopDevice` from RunningD0, SleepingD3, or
TdrResetting always runs quiesce + full teardown + OS notification. **[A]**

## Quiesce, D3/D0 display, TDR

**[A]** Before stop/D3 the plan always runs `QuiesceSubmissions`, a bounded
`DrainFences` (5 s default), then `ForcePreempt` + `AbandonFences` for the
hung-fence tail. This ordering directly informs the shutdown-hang
investigation: a hang *inside* the drain means the GPU never went idle,
while a hang past it points at teardown or OS notification. D3 entry saves
head state, blanks heads, then powers down; D0 reverses it (power up,
restore, unblank, resume submissions). TDR reset preempts, abandons,
resets GSP-RM, rebuilds channels, and restores head state; restart
unblanks and resumes. **[A]**

## Surprise-removal invariant

**[A]** After `SurpriseRemoved`, no emitted step may schedule MMIO/BAR0
reads or writes — the plan is CPU bookkeeping only (quiesce flag, abandon
fences, release CPU state, notify the OS). The invariant is structural:
every `LifecycleStep` carries `requires_gpu()`, and the test asserts all
seven live states' removal plans contain zero GPU-touching steps and that
nothing ever leaves `SurpriseRemoved`. **[A]**

## Tests

**[A]** Hand-built `[A]` vectors: full boot cycle, strict-reverse teardown
proof, D3 sleep/resume with save/blank/restore and idempotent re-requests,
drain-then-abandon ordering, surprise removal from all seven live states
plus terminality, TDR reset/restart plus reset-then-stop, rejected bad
transitions, and byte-identical determinism via `encode_plan`. **[A]**

## Not verified

- Numeric WDK status/IRP codes, timeout values, and fence-wait primitives
  are UNVERIFIED and excluded by design (the 5 s drain bound is a policy
  default, not a measured OS timeout).
- Actual BAR mapping, MSI-X wiring, GSP boot blobs, and head save/restore
  payloads live with the KMD and firmware.
- Modern runtime power management (D3cold, RTD3/S0ix subtleties) and
  multi-adapter/LDA behavior are out of scope.
- A lit display after resume remains KMD + VM work. **[A]**

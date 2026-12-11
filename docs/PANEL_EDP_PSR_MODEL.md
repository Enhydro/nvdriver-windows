# eDP panel power, PSR, and backlight policy model

**[A]** Static analysis only. No VM execution, no hardware execution. This doc describes `src/nvidia/src/gpu/display/panel_edp_psr_model.rs` (plus `panel_edp_psr_model/tests.rs`): the eDP panel power sequencer, the Panel Self Refresh controller, and the backlight brightness policy. The KMD owns every GPIO/regulator/AUX/DPCD transaction; this module decides transitions, waits, and ramp steps.

## Power sequencer

**[A]** States run `Off -> VddStable -> AuxReady -> LinkTrained -> BacklightOn`, with `PoweringDown` draining back to `Off`. Power-on asserts VDD and waits `T1` for HPD; HPD high enables AUX after `T2`/`T3`; link training runs off the KMD's `dp_link_model` result with bounded retries (3, then safe power-off, never a hang); stable video saves backlight state and enables the backlight through `T5..T7`. Power-down reverses strictly: backlight off, link off, idle, VDD off, then a `T12` cooldown that blocks re-enable until it elapses. Skipped states, unknown events, bad timings, and early re-enable are all rejected errors, never silent. **[A]**

**[A]** Timings are KMD-supplied panel/VBT data validated against structural minima: a sanity cap per field plus a conservative `T12` floor. The eDP-has-no-hotplug discipline follows `linux-nouveau` (`nouveau_dp.c:217-222` probe-once, `:226`/`:291-294` AUX-power discipline). This sequencer nests inside the adapter-level `power_lifecycle_model.rs` D3/D0/stop ordering. **[A]**

## PSR controller

**[A]** Modes are full-frame PSR1 and selective-update PSR2 (`Inactive -> Entering -> Active -> Exiting`). Enable validates DPCD sink capabilities (PSR support, plus selective-update granularity for PSR2); entry waits two captured frames; PSR1 parks the main link off (AUX wake, fast retrain on exit) while PSR2 keeps the link up. A dirty `mpo_model::Rect` either triggers a selective update in place (PSR2) or exits through link-on plus fast retrain; link loss always recovers the main link and parks inactive. **[A]**

## Backlight policy

**[A]** Brightness is millipercent clamped to `[0..=100_000]` with a nits mapping for a given panel maximum. Ramps step by at most the KMD-supplied maximum step, monotone toward the target; a zero maximum step can never converge and is rejected by the zero-step guard. Plans are deterministic and byte-encodable. **[A]**

## PBN spot check

**[A]** `stream_pbn_edp` delegates bandwidth math to `dp_link_model` (required vs 8b/10b payload, FEC-scaled): e.g. 1080p60 needs a handful of slots on HBR2 x4, and a zero-lane link reports unusable. **[A]**

## Tests

**[A]** Hand-built `[A]` vectors: exact power-on wait order, invalid-transition and bad-timing rejections, HPD-timeout power-off, `T12` block/partial-tick/full-tick release, bounded link retries then safe off, PSR enable/caps matrix, PSR2 selective-update vs full-update exit, re-lock, disable, link-loss recovery, determinism replays, brightness clamp/ramp/zero-step/empty-ramp, and the eDP PBN spot check. **[A]**

## UNVERIFIED Items

- Exact numeric panel `T1..T12` VBT/DCB defaults: the model enforces order plus a conservative `T12` floor only; real minima come from the panel VBT and are UNVERIFIED here.
- `NV_PDISP_SOR_PWM` and related backlight register offsets: not traced; the model emits levels only and the KMD translates them. UNVERIFIED.
- DPCD PSR capability bit positions and the selective-update granularity handshake bytes: modeled as parsed booleans, UNVERIFIED on the wire.
- AUX electricals, link-training payloads, and GSP-RM transport live with the KMD and `dp_link_model.rs`.
- Live `[VM]`/`[H]` confirmation of sequencing, PSR entry/exit, and brightness ramps: none performed; offline `[A]`/`[V]` only. UNVERIFIED.

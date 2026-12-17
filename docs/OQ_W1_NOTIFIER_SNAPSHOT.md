# OQ-W1 — notifier snapshot pin for the S1b seat `[A]`

**Status: PINNED (derivation below). S1b implementation is NOT
authorized by this note; the seat lands only when the gate-5
executor exists (C3/C4) and the orchestrator approves. Evidence:
`[A]` static derivation. Header facts verified 2026-12-11 against
the public `NVIDIA/open-gpu-kernel-modules` repo (`main`),
`src/common/sdk/nvidia/inc/class/clc67d.h`; C-source validity rule
recited from the in-tree core derivation
(`src/nvidia/src/gpu/display/evo_notifier.rs:1-27`, itself citing
`nvkms-sync.c` / `nvkms-evo3.c`).**

## Question

`note_notifier_snapshot(state, class, words[4], valid)`
(`kernel-wddm/src/vblank_chain.rs:1130`) feeds the drain proof:
`hardware_vblank_inner` refuses with `UpdateNotComplete` unless
`decode_notifier(class, words)` yields `Finished`
(`vblank_notify_model.rs:597-601`), and `publish()` forces
`notifier_finished=false` while `!valid`. Which physical record
must the kernel seat sample, at what address, under what validity
rule?

## Derivation

### Record layout (16 bytes, identical across core/window classes)

`NV_DISP_NOTIFIER_SIZEOF = 0x10` (`clc67d.h`, verified):

- dword 0 (`NV_DISP_NOTIFIER__0`): `PRESENT_COUNT` bits 7:0,
  `FIELD` bit 8, `FLIP_TYPE` bit 9 (0 = non-tearing),
  `STATUS` bits 31:30 (0=`NOT_BEGUN`, 1=`BEGUN`, 2=`FINISHED`).
- dword 1: reserved.
- dword 2: `TIMESTAMP_LO`; dword 3: `TIMESTAMP_HI`.

Matches core `decode_notifier` exactly (`evo_notifier.rs:15-27,103-120`).
`decode_notifier` ignores the class argument: layout is
class-independent, so the class word is documentary.

### Which record: core-channel UPDATE completion notifier

The proof error is named `UpdateNotComplete` and the state field
comment reads "EVO UPDATE completion-notifier snapshot"
(`vblank_chain.rs:173`). In EVO programming the core channel's
`SET_NOTIFIER_CONTROL` (method `0x20C`: `MODE` bit 0, `OFFSET`
bits 11:4 in 16-byte units, `NOTIFY` bit 12; `clc67d.h` verified)
points hardware at the completion record for `UPDATE`; the
in-tree stream builder programs exactly this via
`core_notifier_control(slot)` (`evo_method_stream.rs:745`).
Class for GA104's core channel is `C67dCore`
(`NVC67D_CORE_CHANNEL_DMA 0xC67D`).

### Address

Record VA = `core_sync_dma.start + record_index * 16`, where
`record_index` is the `OFFSET` field value (bits 11:4) chosen by
the modeset executor and `start` is the `NotifierCtxDma` base
(`evo_channel_model.rs:635-641`; slot validation
`evo_notifier.rs:56-79`, `evo_method_stream.rs:589-600`). The
kernel reaches it through the BAR1 aperture mapping created by
C3 steps 2–3 (GMMU map + ctxdma bind); there is no MMIO-register
path to the record.

### Validity rule for the `valid` argument

`valid=true` only when BOTH hold: (a) the core ctxdma is bound
(C3 step 3 complete) and `SET_CONTEXT_DMA_NOTIFIER` +
`SET_NOTIFIER_CONTROL` have been programmed by the gate-5
executor; and (b) the sampled words decode sanely — status enum
valid, and the nvkms-sync timestamp rule (timestamp present iff
status != NOT_BEGUN, `low != 1`, `high != 0`;
`evo_notifier.rs:21-24,114-117`). Until then the seat must pass
`valid=false` (the current fail-closed default; `publish()`
already forces finished=false). Sampling is 4 volatile 32-bit
reads; a torn read across a hardware update is caught by the
decode checks, never by trusting partial words.

### Seat spec (future S1b implementation, not authorized here)

- Location: inside the C1 arm block in
  `dxgk_ddi_commit_vid_pn` (after `set_head_running`), same
  SUCCESS + `consult_gate6(StaticScanout)` dominance.
- Reads the record VA above (executor-stored slot coordinates),
  calls `note_notifier_snapshot(C67dCore, words, valid)` under
  `state_lock`.
- IRQL: PASSIVE_LEVEL (CommitVidPn); reads only — no EVO writes.
- Refresh points: every successful commit, and after C3
  registration steps complete (bind becomes live).

## Residual risks (flagged, not resolved here)

**Open-source status for these residual risks: see [OPEN_SOURCE_REFERENCES.md](OPEN_SOURCE_REFERENCES.md) rows 1–3 `[A]`.**

1. **Present-count not compared.** `hardware_vblank_inner`
   checks only `Finished` (+ address + timestamp monotonicity);
   `present_count` (dword 0 bits 7:0) increments per completion
   and NVKMS sync uses it to reject stale records. A stale
   `Finished` record from a previous update satisfies today's
   proof gate. Whether the core proof must also compare
   present-count progression is a core-model question for
   G5-7/orchestrator — do not paper over it in the kernel seat.
2. **Torn reads** are decode-guarded but a torn sample can still
   read `Finished`+garbage timestamp; timestamp monotonicity
   (A9) is the backstop.
3. The window-channel notifier (per-window flip completion) is
   a different record; this pin covers only the core UPDATE
   proof the landed chain consumes. If C4 later needs
   per-window proof, that is a second snapshot slot and a chain
   change — out of scope here.

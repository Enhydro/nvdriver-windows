# `SYSTEM_GET_ACTIVE` 16-vs-20 read-only probe — exact stage description (G1-B1)

**Status: STAGE DESCRIPTION ONLY — NOT APPROVED TO RUN.** This probe needs the adapter enabled on a deployed image; the standing user rule bars any deploy/enable until the flip fix is verified, and any VM run is the user's call. This document is the exact ask for the first user-approved VM run. It adds no hardware write and does not deploy anything. Evidence class: `[A]` design, `[V]` offline codec tests; the probe itself would be `[VM]`.

## 1. Purpose

`SYSTEM_GET_ACTIVE` returns `NV_ERR_INVALID_ARGUMENT` (`0x1f`) on all heads on the current R570 GSP-RM while the 620.85 codec sends a 20-byte struct. The R570 open client sends 16 bytes. The probe sends both sizes over the same read-only path and records the raw status/reply so the first run discriminates the hypotheses without guessing. See [GET_ACTIVE_0X1F_ANALYSIS.md](GET_ACTIVE_0X1F_ANALYSIS.md) for the source matrix.

## 2. Where it runs

- **Stage:** the existing gate-1 read-only readback path (`nvwin_evo_gate.txt` = `1`), or a dedicated read-only diagnostic bundled with it. No gate-5 selector (`nvwin_g5_stage.txt`), no kick flag (`nvwin_evo_kick_ok.txt`), no `nvwin_evo_lock.txt` write, no G5 opt-in/ack/journal write.
- **Image:** the installed image under test, adapter enabled for the run. The probe itself must not enable, disable, install, or restart anything; the operator/user does that before the run under the standing deploy rule.
- **No mutating call:** the only control sent is `NV0073_CTRL_CMD_SYSTEM_GET_ACTIVE` (`0x73010c`) to the display-common object. No `ASSIGN_SOR`, no `DP_CTRL`, no `DP_CONFIG_STREAM`, no AUX write, no EVO allocation/kick/UPDATE, no scanout, no vblank arm.

## 3. Why this is read-only

`GATE1_RM_CONTROL_AUDIT.md:15` classifies `0x73010c` as a **Read-only query** reachable from gate 1. The control returns the active `displayId` for a head; it does not assign an output, program a link, write display instance memory, or submit display-engine work. The 16-byte and 20-byte variants differ only in the request `paramsSize`; both are the same read-only query. `[A]`

## 4. What is sent (exact order and bounds)

For each head `0..3`, in this order:

| # | Variant | Params size | Request fields | Calls |
|---|---|---|---|---|
| 1 | R570 (`GetActiveWireFormat::R570`) | 16 B | `subDeviceInstance=0`, `head`, `flags=0`, output fields zero | 1 |
| 2 | R620 (`GetActiveWireFormat::R620`) | 20 B | same, plus zero `staleSorIndex` | 1 |

- **Total: 8 calls** (4 heads × 2 variants), no retries. A timeout/error is a stop, not a retry `[A]`.
- **Bounded time:** 50 ms per call, 5 s for the whole probe; the RPC wrapper's own bound is 3 s (`ampere_rm_ctrl_r570`). Stop on the first over-budget call.
- **Order rationale:** R570 first then R620 per head keeps each head's pair adjacent, so a size-dependent status difference is unambiguous. The calls are read-only, so order does not change device state `[A]`.
- **Transport:** the same `ampere_rm_ctrl_r570` 0x18-byte RPC relay used by the current `EvoAct` path; record the exact `rm_status`, the RPC reply length, and the raw reply bytes.
- **No buffer reuse ambiguity:** zero the 64-byte reply buffer before each call; pass the exact reply slice to the decoder.

## 5. Offline codec (already in the tree, not wired)

`src/nvidia/src/gpu/display/head_readback.rs` now has:

- `GetActiveWireFormat::{R570, R620}`, `size()` 16/20, `code()` 0/1, `has_stale_sor()`.
- `encode_system_get_active_variant(req, format, out)` — preserves the existing 20-byte default; the 16-byte variant is explicit.
- `decode_system_get_active_probe(format, head, status, reply) -> GetActiveProbeResult` — records `format`, `head`, `status`, `reply_len`, `display_id`, `stale_sor_index`, `decoded`.
- `GetActiveProbeResult::klog_words()` — the four-word evidence record below.
- Layout/round-trip tests: `system_get_active_variant_layouts`, `system_get_active_probe_records_size_and_status`.

The KMD probe call site is the only code still needed before the run; it must use the variant encoder/decoder and emit one record per call. That call site is not in this ticket and must not change any other driver path `[A]`.

## 6. Klog evidence record

One record per call, tag `GtActPrb` (8 bytes), four u64 words — exactly `GetActiveProbeResult::klog_words()`:

| Word | Bits | Meaning |
|---|---|---|
| `a` | 63:56 | format code: `0` = R570 16 B, `1` = R620 20 B |
| | 55:48 | head (0..3) |
| | 47:32 | reply length from the RPC (`plen`), not the buffer capacity |
| | 31:0 | raw `rm_status` (`0`, `0x1f`, `0x3a`, ...) |
| `b` | 31:0 | decoded `displayId` (0 when short/undecoded) |
| `c` | 31:0 | decoded `staleSorIndex` (R620 only; 0 for R570/short) |
| `d` | 0 | `decoded` (1 = reply length ≥ expected) |
| | 15:8 | expected params size (16 or 20) |

A `GtActSum` summary is optional; the eight `GtActPrb` records plus the raw `nvwin_klog.txt`/evo klog are sufficient. Do not add a new klog tag beyond `GtActPrb` without the klog-budget audit `[A]`.

## 7. Expected replies and decision tree

| R570 16 B | R620 20 B | Reading | Next |
|---|---|---|---|
| `NV_OK` (0) + displayId (0 or `0x800`) | `0x1f` | **H1 supported:** R570 rejects the 20-byte paramsSize; the 16-byte codec is the R570 layout. `[A]` | G1-B1 resolved; make the R570 16-byte path explicit in the KMD, then record "no boot display active" for 5a. |
| `NV_OK` | `NV_OK`, same displayId | H1 rejected for size; the 20-byte path succeeds in this run. `[A]` | G1-B1 remains; move to H2/H3/H4/H5 (RPC relay, head/flags, object, support). |
| `0x1f` | `0x1f` | Size is not the only cause. | Record and stop; inspect RPC `plen`, object handle, and client path (H2/H4/H5). |
| `0x1f` | `NV_OK` | 16 bytes rejected, 20 accepted (opposite of H1). | Do not change the codec; investigate the R570 struct version. |
| any other status | any | A different argument is named. | Record the exact status/reply; stop; update the analysis. |
| `NV_OK` but displayId differs between variants | `NV_OK` | Field/offset or stale-state difference. | Record both; do not pick a codec until the difference is explained. |

Any `NV_OK` with a nonzero `displayId` also satisfies the 5a "no boot display active" precondition only if it is the **expected connected** display and the head is the one being used; a nonzero displayId means a boot display is active and the 5a ASSIGN_SOR caveat (OQ-4) applies `[A]`.

## 8. Abort conditions (stop and report, no retry)

- Bugcheck, TDR, hang >10 minutes, or a new AER/VFIO/host error.
- The adapter is disabled, the image is not the intended one, or the run would require a deploy/enable that conflicts with the user's "only deploy with the flip fix" rule.
- Any control other than `0x73010c` is issued, any gate/stage/kick file is written, or any adapter/VM reset is requested.
- The first call exceeds the 50 ms bound or the 5 s whole-probe bound.
- The reply length is outside 0..64, or the decoder records `decoded=false` for both variants on a head (record the short length; do not guess).
- The observed status is not one of `0`, `0x1f`, `0x3a`, or a documented `NV_ERR_NOT_SUPPORTED`; record it and stop. `[A]`

## 9. What this stage does NOT prove

- It does not train the link, does not clear gate 4a, does not enable 5a, and does not prove scanout or vblank.
- It does not change the 20-byte default or wire the 16-byte codec into the gate-1 path; that is a separate code change after the result.
- It does not approve any mutating VM step. The 5a/5b NO-GO table in [GATE_ACCEPTANCE_AUDIT.md](GATE_ACCEPTANCE_AUDIT.md) is unchanged.

## 10. The exact ask for the user-approved run

> One read-only gate-1 VM run on the installed image with the adapter enabled after the flip fix is verified: selector `nvwin_evo_gate.txt` = `1`, kick flag absent, `nvwin_g5_stage.txt` absent, no deploy/restart by the agent. The probe sends `SYSTEM_GET_ACTIVE` (0x73010c) to the display-common object for heads 0–3, R570 16-byte first then R620 20-byte, one call each, 50 ms per call / 5 s total, no retries. It records `GtActPrb` with format/head/reply_len/status, displayId, staleSorIndex, decoded/expected size. Stop on bugcheck/TDR/hang/AER, any non-read-only control, any gate-file write, or any status outside the documented set. The result resolves G1-B1 or re-ranks it; it does not authorize 5a. `[A]`

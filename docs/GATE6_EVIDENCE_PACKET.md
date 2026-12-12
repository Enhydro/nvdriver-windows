# Gate-6e evidence packet — specification

**[A]** Offline specification only. This document defines the evidence
packet that must exist before any gate-6 stage (6a–6d) may be claimed,
and the fail-closed checker that validates it
(`tools/audit_gate6_packet.py`). No VM run is authorized or described as
executed here; every artifact below is `[VM]`-class evidence to be
produced by a future authorized run. Stage criteria align with the
gate-6 umbrella in `docs/GATE_ESCALATION_RUNBOOK.md` §6 (G6-5 ladder:
tokens `3`=6a, `4`=6b, `5`=6c, `6`=6d; fail closed today) and the
tightened gate-6 definition in `docs/GATE_ACCEPTANCE_AUDIT.md` §2
(6-S/6-P/6-M/6-L/6-E). **[A]**

## Packet layout

**[A]** A packet is one directory produced by one run:

```
packet/
  manifest.json          build identity, selector token, stage claims, approvals
  klog.txt               nvwin_klog.txt copy for the run window
  guest_events.txt       guest Application-eventlog excerpt (1002 AppHang lines)
  panel_attestation.json human panel-observation record
  dump_summary.txt       kd -z / comsvcs absence-of-hang summary (6b)
  dumps/                 optional raw dump-analysis excerpts referenced by dump_summary.txt
```

**[A]** `manifest.json` required fields: `build_id` (gate log id),
`sys_sha256` (64-hex), `gate_selector_token` (exact single byte/token for
the highest claimed stage), `ts_unit` (`"ns"` — kernel-edge QPC is
converted before klog emission per ruling M3; the counter `b=` fields
are monotonic in the declared unit), `stages` (object keyed
`6a`/`6b`/`6c`/`6d`, each with `claimed: true` and `prior_packet_pass`
for chained stages), `approvals` (array of
`{role, action, when}` — the user-approval audit trail for deploy,
enable, and mutating steps), `window_minutes` (observation window for
the AppHang count).

## Required artifacts per stage

**[A]** All legs of a stage must hold; a stage verdict is PASS only when
every leg passes. Substrate for every stage: the G5-8 decoder verdict
for the 5b substrate (`tools/vmrun/gate_escalation.py
decode_gate_evidence`, reused — never forked) must not be FAIL (no
bugcheck, transport drop, host-journal hard stops, or hang signature).

| Stage | Required legs (evidence tag if produced by a real run) | FAIL triggers |
|---|---|---|
| 6a static scanout | klog `SetVisN` latest `b=1`; guest-events AppHang(explorer/dwm) = 0 in window; panel attested ≥ 1 min at 1920×1080@60; selector token `3`; approvals present `[VM]` + `[O]` (panel) | latest-visible FALSE; any AppHang > 0; token mismatch |
| 6b flip chain + hw vblank | `HwVblank` ≥ 2 records, counter `a=` strictly monotonic, ts `b=` non-decreasing in declared unit; `FlipTok` issued (`b=0`) with ≥ 1 retired (`b=1`) same flip id `c=`; `ScanC` ≥ 2 distinct scanlines `c=`; AppHang = 0 over `window_minutes` ≥ 10; panel attested ≥ 10 min; dump absence-of-hang summary present; token `4` `[VM]` + `[O]` | synthetic-only vblank (`KdVsync`+`KdVsCtl` present, no `HwVblank`); issued-never-retired; AppHang > 0; window < 10 min |
| 6c cursor/gamma/mode | `CursorSet`/`GammaSet`/`ModeTok` records from a real emitter (none exists today ⇒ INCONCLUSIVE max); AppHang = 0; panel ≥ 1 min; token `5` `[VM]` | any PASS claim while no emitter records exist |
| 6d lifecycle | `KdStopP` records present; AppHang = 0; panel ≥ 1 min; token `6`; stop/restart/disable–enable sequence recorded in approvals + klog `[VM]` | single stop record alone without the other legs; hard stops |

**[A]** Cross-cutting legs (every claimed stage): `manifest.json`
complete and internally consistent (selector token matches highest
claimed stage; SHA-256 well-formed); approvals non-empty for any
mutating/deploy action in the run; `g5_journal` substrate present
(decoder summary non-empty); prior-stage chain: 6b requires 6a PASS,
6c requires 6b, 6d requires 6c — satisfied inside the packet or by
`prior_packet_pass: true` referencing an earlier PASS packet (checker
verifies the reference field, not the foreign packet).

## What may NOT substitute

**[A]** None of the following is packet evidence, in whole or in part:

- Model/simulator digests (`SimGpuPlatform` rehearsal, `gate6_rehearsal`
  scenarios) — `[V]` at best, never `[VM]`.
- Synthetic vblank (`KdVsync`/`KdVsCtl` display-only timer records) as a
  hardware-vblank source.
- A single klog record of any kind standing in for a stage leg.
- Screenshots without a panel attestation record naming observer and
  duration.
- Offline parity-scorecard PASS or unit-test green as run evidence.
- `[H]` tags for any artifact produced in a VFIO guest (always `[VM]`;
  `[O]` only for the human-observed panel leg).

## Checker semantics (fail-closed)

**[A]** `python3 tools/audit_gate6_packet.py --packet <dir> [--json]`
prints one verdict per stage (`PASS`/`FAIL`/`INCONCLUSIVE`) plus an
overall verdict, and exits 0 (all claimed stages PASS), 1 (any claimed
stage FAIL), or 2 (no claimed stage PASSes, or packet unreadable).
Missing artifact for a claimed stage ⇒ FAIL for that stage; stage not
claimed ⇒ INCONCLUSIVE (never PASS). The checker reuses
`decode_gate_evidence(expect="5b")` for substrate hard stops, census,
hang signature, and the `g5_journal` summary; if the decoder report
carries `stage6_sub_evidence` (G5-8 additive key) it is consumed,
otherwise the same counters are computed from the census/events the
decoder already parsed. The checker never invents evidence: absent
legs are reported, not defaulted.

**[A]** Ledger hook: `tools/audit_gate_ledger.py` flags
`gate6_claim_without_packet` — a gate-6 stage claimed PASS/done/
verified in `GATE_STATUS.md`/`GATE_ACCEPTANCE_AUDIT.md` without a
`packet:PASS` reference on the line — so the ledger cannot mark
6a–6d done without a PASS packet verdict behind the claim.

## UNVERIFIED / open

1. **[A]** Exact klog field encodings for `HwVblank`/`FlipTok` are the
   G6-5 proposal (`a=` counter, `b=` ts/issued-retired, `c=` flip id);
   the future executor must emit exactly these or the packet spec and
   checker versions must move together. UNVERIFIED until an emitter
   exists.
2. **[A]** Dump absence-of-hang proof format (`dump_summary.txt` lines)
   is defined by this spec; the human/operator producing it on a real
   run may need a stricter template after the first authorized run.
3. **[A]** Whether `prior_packet_pass` references will be checked
   against a packet registry is a future hardening step; today the
   checker validates presence/shape only.

## See also

- [`GATE_ESCALATION_RUNBOOK.md`](GATE_ESCALATION_RUNBOOK.md) §6 — stage
  criteria this packet implements. **[A]**
- [`GATE_ACCEPTANCE_AUDIT.md`](GATE_ACCEPTANCE_AUDIT.md) §2 — tightened
  gate-6 definition (6-S/6-P/6-M/6-L/6-E). **[A]**
- [`GATE_LEDGER.md`](GATE_LEDGER.md) — generated ledger enforcing the
  packet hook. **[A]**
- [`ACTIVATION_FAILURE_AUDIT.md`](ACTIVATION_FAILURE_AUDIT.md) — R1
  AppHang signature the 6b legs discriminate. **[A]**

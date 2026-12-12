# Evidence-tag sweep: untagged claims and `[H]`-on-VM usage

**Evidence class: `[A]` static text audit plus `[D]` classification judgment.
No VM, no GPU, and no host action was involved.** This document lists what the
auditors found and what tag each line should carry. The audit itself edits
nothing; the tag-only corrections landed in a separate J5 commit recorded in
§8, and the mechanical gate ledger stays with the Orch-Helper-2 lane.

Purpose: close the gap between AGENTS.md's honesty rule (every verification
claim carries `[A] [D] [E] [V] [O] [T] [VM] [H]`) and what the repository
text actually says, in two parts the existing auditors do not cover:

1. prose lines with a strong verification word and no tag in the line or its
   section's first paragraph (the tag auditor covers only `docs/**`);
2. `[H]` used for disposable VFIO Windows VM runs, which AGENTS.md and
   `docs/GATE_ACCEPTANCE_AUDIT.md` §0 both define as `[VM]`; `[H]` is
   reserved for bare-metal silicon.

## 1. How to reproduce

```sh
python3 tools/audit_evidence_tags.py --json            # docs/**/*.md
python3 tools/audit_evidence_tags.py --json reports    # reports/*.md
rg -n '\[H\]' docs reports HANDOFF.md                  # [H] census
```

Baseline at this sweep: **120 docs / 14,899 lines -> 117 untagged lines in
30 files**; `reports/` **8 files / 536 lines -> 16 untagged lines in 6
files**. The auditor's word list is deliberately coarse, so most hits are
not over-claims (see §2 and §3):

```text
verified  passes  passed  confirmed  proved  proven  works  tested  observed
```

## 2. Untagged lines in `docs/` (117, pre-J5) by file

| File | Lines | Dominant class (see §3) |
|---|---:|---|
| `docs/CONTROL_PANEL_SPEC.md` | 25 | A - defined terminology |
| `docs/REA_4DRIVER_PARITY_MATRIX.md` | 12 | C - static parity rows |
| `docs/DWM_BLINK_ROOT_CAUSE.md` | 11 | A - legend, plus 2 C |
| `docs/GATE5_KERNEL_WIRING_DESIGN.md` | 9 | B - requirements |
| `docs/DISPLAY_SCANOUT_CONTRACT.md` | 6 | A - legend |
| `docs/UMD_D3D11_CONTRACT.md` | 5 | A/C - mixed |
| `docs/WDDM_PRIMARY_SCANOUT_CONTRACT.md` | 5 | A - bracketed classes |
| `docs/STOP_DEVICE_LATENCY.md` | 4 | C - `[V]` test claim |
| `docs/UMD_CMDSTREAM.md` | 4 | C - host-test claims |
| `docs/VM_RUN_PROTOCOL.md` | 3 | B - process properties |
| `docs/CAPS_HANDSHAKE_AUDIT.md` | 2 | B - negated |
| `docs/EVO_METHOD_STREAM.md` | 2 | B - advisory |
| `docs/FUZZ_SUITE.md` | 2 | B - adjective |
| `docs/KERNEL_COMPAT.md` | 2 | B - requirements |
| `docs/KMD_WIRING_READINESS.md` | 2 | D - future requirement |
| `docs/OFFLINE_TESTING.md` | 2 | B - definitions |
| `docs/ORCHESTRATION_PLAN.md` | 2 | B - policy text |
| `docs/PARITY_AND_UNLOCKS.md` | 2 | C - 1 real claim, 1 row |
| `docs/PARITY_STATUS.md` | 2 | C - mechanical PASS |
| `docs/UMD_DXBC.md` | 2 | C - host-test claims |
| `docs/UMD_HANG_AUDIT.md` | 2 | B/C |
| `docs/UMD_STATE_TRACKER.md` | 2 | B - WDK quote |
| `docs/VIDPN_RECOMMEND_SPEC.md` | 2 | A - WDK facts |
| `docs/DISPLAY_FLICKER_ANALYSIS.md` | 1 | B - negated |
| `docs/EVO_KLOG_ANALYZER.md` | 1 | B - negated |
| `docs/GPU_BRINGUP_GUIDE.md` | 1 | B - instruction |
| `docs/KERNEL_WDDM_HOST_CHECK.md` | 1 | B - pass rule |
| `docs/PARITY_CHECKLIST.md` | 1 | C - unit-test claim |
| `docs/UMD_KMD_SUBMIT_ABI.md` | 1 | B - `NOT-GPU-VERIFIED` |
| `docs/WINDOWS_WDDM_ARCHITECTURE.md` | 1 | B - WDK description |

## 3. Classification legend

- **A - defined terminology.** The document defines its own vocabulary
  ("**verified from repo**", "**[documented]**", "**[verified from repo]**")
  or quotes a WDK/MS Learn page. The word is a label, not an evidence claim.
  No tag is owed; if the ledger owner prefers mechanical tags, use `[A]` for
  "present in this checkout" and `[O]` for "observed in a captured run".
- **B - adjective, negation, instruction, or requirement.** Constructions
  such as "verified encoder", "proven quiescent", "unless confirmed",
  "not independently observed", "zero errors also passes", "must be verified
  on hardware". Nothing is being asserted about this repository's evidence.
- **D - future requirement.** "must be verified on hardware/VM" states what a
  later gate owes; it is not a claim that it happened.
- **C - candidate over-claim.** A real assertion about evidence, missing a
  tag. These are the rows the ledger should fix.

## 4. Category C rows (candidate over-claims)

Suggested tags follow AGENTS.md: `[A]` static analysis, `[V]` offline tests,
`[O]` observed stock behavior, `[VM]` disposable VFIO VM run, `[H]` bare
metal. Where a claim's class is genuinely unknown, the suggestion is to
downgrade the wording rather than invent a tag.

| # | File:line | What it asserts | Suggested tag |
|---|---|---|---|
| C1 | `docs/PARITY_AND_UNLOCKS.md:80` | "Live RTX 5090 silicon parity verified for Vulkan 1.4, OpenGL 4.6, D3D12 ..." | `[VM]` + report reference (same item as G-ACC-1 **O7**) |
| C2 | `docs/PARITY_AND_UNLOCKS.md:76` | Opt-in memory/clock tuning row reads "verified" without a class | `[A]` codec present; runtime UNVERIFIED |
| C3 | `docs/PARITY_STATUS.md:25` | "Status: **PASS** - 5/5 hygiene checks passed" | `[V]` mechanical gate result |
| C4 | `docs/PARITY_STATUS.md:68` | "Status: **PASS** - 6/6 provenance/script checks passed" | `[V]` mechanical gate result |
| C5 | `docs/PARITY_CHECKLIST.md:74` | "implemented + unit tested at core level" | `[V]` |
| C6 | `docs/STOP_DEVICE_LATENCY.md:210` | "now host-proven (`stop_budget_model` tests ...)" | `[V]` |
| C7 | `docs/STOP_DEVICE_LATENCY.md:262` | TDR-vs-poller row rated from a test | `[V]` with the test named |
| C8 | `docs/UMD_CMDSTREAM.md:3` | header sentence on host tests encoding the format | `[V]` |
| C9 | `docs/UMD_CMDSTREAM.md:71,73,79` | `refexec` / envelope behavior | `[V]` (host tests) |
| C10 | `docs/UMD_DXBC.md:3,36` | container decode + sampler stepping | `[V]` (host tests) |
| C11 | `docs/UMD_D3D11_CONTRACT.md:147` | "verified with the `dwm` dump harness: `dwm.exe` must stay alive" | `[O]` observed, or `[VM]` if the harness ran in the guest; record which |
| C12 | `docs/DWM_BLINK_ROOT_CAUSE.md:46,48` | "confirmed contract gap"; "confirmed implementation gaps" | `[A]` static, causal claim UNVERIFIED |
| C13 | `docs/REA_4DRIVER_PARITY_MATRIX.md:18-29` | 12 rows of "Yes/Parity" across four drivers | `[A]` static REA; header says "parity", which reads as runtime |
| C14 | `docs/CONTROL_PANEL_SPEC.md:29,33` | "observed common escape" / CCD topology rows | `[O]` if a capture exists, else `[A]` |

## 5. `[H]` used for VFIO VM runs

Root cause: `reports/wave15-live-rtx5090-bringup.md:9` defines `[H]` as
"directly verified live on real VFIO RTX 5090 silicon", and `:16`/`:34` then
apply it. `reports/wave16-live-umd-bringup.md:6` confirms the hardware is a
KVM/QEMU guest with the GPU passed through, so every one of these is a `[VM]`
run by the definitions in AGENTS.md and `GATE_ACCEPTANCE_AUDIT.md` §0. No
report in the repository documents a bare-metal run of `nvdriver_wddm.sys`.

| File | Lines carrying the tag | Corrected tag |
|---|---|---|
| `reports/wave15-live-rtx5090-bringup.md` | 9 (definition), 16, 20, 22, 25, 27, 29, 34, 36, 52, 54, 66, 68, 76 | `[VM]`; rewrite the `:9` definition to "`[H]` = bare metal only" |
| `reports/wave16-live-umd-bringup.md` | 6, 16, 24, 27, 35, 70, 87, 119 | `[VM]` |
| `reports/wave17-20-cuda-winml-strata-qwen4.md` | 17, 18, 19, 20 | `[VM]` |
| `reports/wave21-27-4driver-rea-parity.md` | 13, 14, 15, 16, 17, 19, 23, 24, 25, 26, 27, 28, 29 | `[VM]` (static columns stay `[A]`) |
| `docs/PARITY_AND_UNLOCKS.md` | 29, 39, 40, 41, 43, 44, 45, 51, 55, 56, 57, 58, 59, 60 | `[VM]` (G-ACC-1 **O1**, **O5**, **O6**) |

Not changed, deliberately:

- `reports/wave14-live-rtx5090-wire-verification.md:9` and
  `reports/rea-waves-8-13-offline-parity.md:8` only *disclaim* `[H]`
  ("Zero live `[H]` claims"); they are already honest.
- `HANDOFF.md` `[H]` entries at 1586-1630 describe Wave 15-21 runs on the
  same VFIO setup, but the file is the shared live log with pending entries
  from other lanes; the fix belongs to its owner, not this sweep. The same
  `[VM]` correction applies.

## 6. Untagged lines in `reports/` (16, pre-J5)

`reports/` is outside the tag auditor's default scope, so these were missed.
The reports self-declare their vocabulary in a header (for example
`reports/wave15-live-rtx5090-bringup.md:9`), which is category A. The two
that are category C are the `[H]`-tagged rows in §5: re-tagging them `[VM]`
also resolves their untagged "verified" wording.

## 7. Ownership and status

- §1-§6 are the audit as written and **make no edits** to the audited files.
  §8 records the tag-only J5 commit that applied §4 and §5.
- The mechanical gate ledger, its baseline, `docs/GATE_STATUS.md`,
  `docs/GATE_ACCEPTANCE_AUDIT.md` and `HANDOFF.md` stay with Orch-Helper-2's
  H2-3 lane and the HANDOFF owner; the 7 ledger-baselined items (the
  `GATE_STATUS` §0a177/§0a179 pass claims, `GATE_STATUS:13`, the acceptance
  `[H]`/hardware-phrase lines, and the HANDOFF analogues) are not re-derived
  here.
- G-ACC-1 `docs/GATE_ACCEPTANCE_AUDIT.md` §4 already carries register items
  **O1-O11**; §4/§5 here add the exhaustive line list around them rather than
  restating the register.
- Re-run §1 before and after any ledger pass; the doc counts move as docs are
  edited, so treat the numbers above as the state at this commit.

## 8. J5 outcome: what was applied

A follow-up commit (J5, orchestrator-assigned) applies the §4/§5 corrections
as **tag-only** edits. It does not touch the H2-3 ledger, its baseline,
`docs/GATE_STATUS.md`, `docs/GATE_ACCEPTANCE_AUDIT.md`, or `HANDOFF.md`.

| Row | File | Outcome |
|---|---|---|
| C1, C2 | `docs/PARITY_AND_UNLOCKS.md` | already corrected by G-ACC-2 `d32a83c` (O1/O5/O7); skipped |
| C3, C4 | `docs/PARITY_STATUS.md` | `[V]` added in the **generator** (`tools/generate_parity_dashboard.py` now renders ``Status: **PASS** `[V]` - ...`` for every section) and the file regenerated; never hand-edited |
| C5 | `docs/PARITY_CHECKLIST.md` | `[V]` on the "unit tested at core level" sentence |
| C6, C7 | `docs/STOP_DEVICE_LATENCY.md` | `[V]` on the host-proven stop sequence; `[A]` on the R-E verdict, `[V]` on its tested arm |
| C8, C9 | `docs/UMD_CMDSTREAM.md` | `[V]` on the host-test statements and paragraphs; the `NOT-GPU-VERIFIED` wording is kept |
| C10 | `docs/UMD_DXBC.md` | `[V]` on the host-test statements and paragraphs |
| C11 | `docs/UMD_D3D11_CONTRACT.md` | reclassified as a **requirement**, not an observation: "verified with the `dwm` dump harness" became "with the `dwm` dump harness as the acceptance check". No tag was invented for a run that did not happen `[D]` |
| C12 | `docs/DWM_BLINK_ROOT_CAUSE.md` | `[A]` on both "confirmed" readings; the runtime trigger stays explicitly unobserved |
| C13 | `docs/REA_4DRIVER_PARITY_MATRIX.md` | legend line, then per-cell tags: static REA `[A]`, unit-tested `[V]`, "Live Verified" `[VM]` (VFIO VM) |
| C14 | `docs/CONTROL_PANEL_SPEC.md` | `[A]` on the escape-ID provenance ("stock-driver REA inventory"); the neighbouring "confirmed Windows requests" is user confirmation (category B) and was left alone |
| §5 | `reports/wave15-live-rtx5090-bringup.md` | 14 `[H]` -> `[VM]`; the legend now defines `[VM]` as the VFIO VM run and `[H]` as bare metal only |
| §5 | `reports/wave17-20-cuda-winml-strata-qwen4.md` | 4 `[H]` -> `[VM]`, plus a one-line `[VM]` evidence note |
| §5 | `reports/wave21-27-4driver-rea-parity.md` | 13 `[H]` -> `[VM]`, plus a one-line `[VM]` evidence note |
| §5 | `HANDOFF.md` | **not touched**: shared live log with pending entries from other lanes, owned by its owner |
| §5 | `reports/wave14-live-rtx5090-wire-verification.md`, `reports/rea-waves-8-13-offline-parity.md` | **not touched**: both only disclaim `[H]` |

After J5 the tag auditor still flags verification words used as adjectives
(for example a completed-action participle about the poller) and requirement
wording in other docs; those are category B/D and owe no tag `[D]`. Re-run
§1 to see the current count.

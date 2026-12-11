# Evo Klog Analyzer (`tools/analyze_evo_klog.py`)

Offline analyzer for the scanout bring-up gate evidence the KMD writes
to its kernel diagnostic log. It turns a raw dump into a per-gate
verdict report so gate outcomes can be checked quickly and honestly
after a VM run, without overclaiming what a text log can prove.

## Inputs

One klog dump text file (positional argument; `-` or omitted reads
stdin):

- the per-gate flush `nvwin_evo_klog.txt`
  (`kernel-wddm/src/klog.rs::flush_to_evo_file`), or
- a ring dump read via `IOCTL_NV_ADMIN_READ_KLOG`, oldest-to-newest.

Line formats are those of `kernel-wddm/src/klog.rs` and are parsed by
the single source of truth, `tools/klog_summary.py`, reused here
through `tools/analyze_vm_run.py` helpers:

- `record`: `<tag> a=0x........ b=0x........ c=0x........ d=0x........`
- `record_u64x2`: `<tag> x=0x................ y=0x................`
- `record_str`: `<tag> <printable text>`

## Gate records

From `kernel-wddm/src/gsp_session/ampere.rs` (read-only reference):

- `EvoGate a=gate b=windowPresentMask c=numHeads d=numDispChannels`
  is logged first and selects the gate.
- Gate 1: `EvoClasses` (diagnostic class-list probe; a failure there
  is non-fatal), `EvoRoot` (display root alloc), `EvoCaps`.
- Gate 2: gate 1 plus `EvoAlloc` stages 1/2/3 (Core PB registration /
  channel alloc with retries / Core PUT-GET), `0x20|inst` /
  `0x30|inst` / `0x40|inst` (Window PB / alloc / PUT-GET), and
  `EvoWinDg` diagnostics on window alloc failure.
- Gate 3: not yet emitted by the KMD (proposed kick/notifier records,
  see `docs/EVO_CHANNEL_ALLOC_REA.md` section 3). The analyzer
  recognizes kick/consumed evidence generically by tag or text.

## Verdicts

Per gate 1-3 (plus the selected gate when outside 1-3):

- `PASS` - all required records present with status 0 (gate 2 stage-2
  retries: the final attempt decides; earlier failures are reported).
- `FAIL(reason)` - a required stage recorded a non-zero final
  `NV_STATUS`, a window alloc failed with `EvoWinDg` and no later
  success, or the Core/Window DMA allocation sentinel fired.
- `NOT-RUN` - the gate was not the selected gate and is not evidenced
  by a later gate's log.
- `INCONCLUSIVE` - required evidence is missing without a recorded
  failure (truncated log, kick without consumed), or duplicated
  `EvoGate` records disagree.

Each gate report includes the first failing `NV_STATUS` scoped to
that gate (named from the `NvStatus` table in
`src/common/abi/src/lib.rs`; the `0xe0000000` helper-failure sentinel
decodes through its companion field), notifier/PUT/GET values, and
kick-to-consumed timing when both lines carry explicit
`t=`/`ms=`/`us=` tokens. The klog record format has no timestamps, so
without such tokens only the line distance is reported.

## NOT VERIFIED

Every report states explicitly what the log cannot prove, per gate
and globally - in particular that monitor output was not observed:
a klog dump contains no pixel evidence, and pass verdicts cover only
the recorded RM/channel operations.

## Usage

```text
python3 tools/analyze_evo_klog.py nvwin_evo_klog.txt              # Markdown
python3 tools/analyze_evo_klog.py nvwin_evo_klog.txt --json       # JSON
python3 tools/analyze_evo_klog.py - --json < ring_dump.txt        # stdin
```

Exit 0 on successful analysis (a FAIL verdict is data, not tool
failure), 2 on unreadable input. Tests:
`tests/parity/test_analyze_evo_klog.py` (fixture text modeled on the
gate 1/2 results in HANDOFF.md and the proposed gate 3 evidence,
plus truncated/missing/duplicate/garbled negatives).

Related: `tools/analyze_vm_run.py` (whole-run kd+klog analysis),
`tools/klog_summary.py` (tag census), `docs/KLOG_TAGS.md` (tag
registry), `docs/EVO_BRINGUP.md` (gate sequencer design).

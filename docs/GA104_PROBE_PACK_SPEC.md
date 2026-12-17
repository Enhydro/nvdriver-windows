# GA104 read-only probe pack specification (design only)

**[A]** Static design only (`[A]`, 2026-12-17). This document designs
the smallest read-only hardware probe pack for GA104 that would close
the seven OPEN items listed in §3. It runs nothing, codes nothing, and
authorizes nothing. Every hardware claim below stays UNVERIFIED until
a separately approved run records it. Companion run documents:
[FIRST_VM_RUN_PROPOSAL.md](FIRST_VM_RUN_PROPOSAL.md),
[VM_RUN_OBSERVATIONS.md](VM_RUN_OBSERVATIONS.md),
[GATE5_RM_SEQUENCE.md](GATE5_RM_SEQUENCE.md), and
[GATE1_RM_CONTROL_AUDIT.md](GATE1_RM_CONTROL_AUDIT.md).

## 0. Non-authorization (read first)

**[A]** Nothing in this pack runs without separate approval. Each
execution tier in §3 needs **B CLEAR plus explicit user approval of
that tier's exact scope** (exact image SHA, exact controls or reads,
exact timeout bounds, exact abort rules) recorded in a HANDOFF run
entry before any guest action. This specification alone is not that
approval, and no tier inherits approval from another tier. The
operator or user performs every host and guest state change; the
agent performs none. A tier that needs a hardware write is staged in
§4 as a follow-on design (suffix `-W`) and is **not** part of the
read-only pack. Bare-metal execution is never in scope; guest runtime
outcomes earn `[VM]` only, never `[H]`.

## 1. Ground rules

**[A]** Three evidence classes stay separate throughout. Model and
header facts are `[A]` (or `[D]` where noted as a deduction from open
facts). Host-side offline checks are `[V]`. Only a future approved
guest run can earn `[VM]`, and only for the exact fields that run
records. Tier `R` means read-only access only: RM query controls
classified read-only in [GATE1_RM_CONTROL_AUDIT.md](GATE1_RM_CONTROL_AUDIT.md),
register reads, config-space reads, and passive klog observation.
Tier `R` forbids every write: no `WRITE_INST_MEM`, no channel alloc
or bind, no EVO method push, no `PUT` doorbell write, no `EVT` ack
write, no head-enable write, no config-space write, and no
gate, kick, or stage selector write beyond the one selector the
approved run text names. Tier `-W` items are designed here only so
their decision tables are ready; each still needs its own gate
landing, its own B CLEAR, and its own user approval.

**[A]** A read-only pack cannot close a question whose answer needs
a hardware write. Two of the seven items (P1 live count advance, P2
live UPDATE completion) and one producer-route question (P4 live
RAMHT consumption) have that shape. For those, tier `R` records only
the preconditions and the negative boundary, and the matching `-W`
section states the exact staged experiment and decision table. No
read-only result is ever reported as closing a `-W` question.

## 2. Source map (open sources only)

**[A]** Only openly licensed Class O sources, plus Class C public
contract citations, support this design. Class O means an explicit
open license with the exact file cited; Class C means public
Microsoft or industry contract facts cited briefly, never copied as
source. The full licence reconciliation lives in the open-source
references document on branch `wt/doc2-opensrc-refs`; the per-file
licences below were recorded by the SRC-1b, SRC-2b, and PAPER-1b
sweeps. A "not found" verdict below means a full-tree search of the
allowed trees found no producer or definition; it claims nothing
about closed firmware behaviour `[A]`.

| Source (exact file) | Licence | Used for |
|---|---|---|
| `open-gpu-kernel-modules` tag `620.85.02`, `src/common/sdk/nvidia/inc/class/clc67d.h:34-54`, `clc67e.h:53-58,91-93,324-360` | MIT (per-file SPDX) | Notifier layout; UPDATE and interlock fields |
| Same tree, `src/nvidia-modeset/lib/nvkms-sync.c:77-140`, `src/nvidia-modeset/src/nvkms-evo3.c:2833-2870,3101,3118` | MIT | Arm and reset protocol; Linux UPDATE order; bit-12 rule |
| Same tree, `inc/ctrl/ctrl2080/ctrl2080mc.h` (`0x2080170d/0e/0f`) | MIT | Interrupt table query surface (candidate only; see P6) |
| `linux-nouveau` at `b83b037f`, `nvkm/engine/disp/tu102.c`, `ga102.c:147-165`, `nvkm/subdev/gsp/rm/r535/disp.c:150-155,1476-1497` | GPLv2 tree; per-file permission headers | Host-owned head timing under GSP-RM; host-written RAMHT route |
| `open-gpu-doc`, `ampere/host/ampere_interrupt_map.csv`, `pascal/gp100-msi-intr.txt` | MIT (`LICENSE.md`) | Offline interrupt map cross-check; cite only |
| Microsoft Windows driver documentation (ReBAR, PnPUtil, DXGK contract pages) | CC BY 4.0 prose; MIT sample code | Class C: brief contract facts only |
| This repository (`docs/GATE1_RM_CONTROL_AUDIT.md`, `docs/OQ_W1_*.md`, `docs/VBLANK_HW_PATH.md`, `docs/RESIZABLE_BAR_SPEC.md`) | Clean-room repo files | Gate verdicts, pinned models, existing klog tags |

**[A]** No proprietary binary, header, firmware image, or decompiled
output supports any statement in this document. Stock-driver or
Linux-guest routes in §4 use only open tools (open-source drivers,
open OS counters, built-in OS logs) and only as bounded corroboration
with stated limits; no proprietary debug tooling is assumed anywhere.

## 3. Pack at a glance

**[A]** Seven items, one shared read-only collection pass where the
reads overlap. P6 and P7 share a single interrupt-table fetch; P3 and
P6 share raster polls; P5 geometry feeds the P4 carve check. The
table states the most that tier `R` can earn; `-W` rows state the
staged write experiment that a later approval would still need.

| Item | Open question | Tier `R` earns | Staged `-W` still needs | Gate and run class |
|---|---|---|---|---|
| P1 | `PRESENT_COUNT` production rule | Precondition boundary only | Two-UPDATE count sequence | R: gate 1; W: gate 5b flip run |
| P2 | Windows Core/Window UPDATE ordering | Idle-channel preconditions | Interlocked pair completion | R: gate 1; W: gate 5b flip run |
| P3 | Arm-time scanout address (OQ-C4) | Unknown stays recorded; hold behaviour | New open evidence (none known) | Gate 1 plus activation run |
| P4 | Display RAMHT/ctxdma bind under GSP-RM | Carve precondition check | Host-write RAMHT plus UPDATE | R: gate 1; W: gate 5b only |
| P5 | ReBAR size Windows assigns | Full read-only geometry record | None (resize never in pack) | Gate 1; activation run |
| P6 | PDISP wire vs engine-stall leaf 6 | Table fetch plus register reads | ISR enable and ack (flip run) | Gate 1 fetch; flip run for ISR |
| P7 | Timer vector choice | Table enumeration plus disjointness check | Any timer enable (default never) | Gate 1; enable needs own approval |

**[A]** Every row additionally requires B CLEAR plus explicit user
approval of the exact executed scope. Gate numbers follow the repo
vocabulary in [GATE5_RM_SEQUENCE.md](GATE5_RM_SEQUENCE.md): gate 1 is
read-only discovery, gate 4a is AUX-only with training denied, gate
5a is RM-only, gate 5b is the modeset envelope with EVO writes, and
gate 6 is the flip chain. Run classes follow
[VM_RUN_OBSERVATIONS.md](VM_RUN_OBSERVATIONS.md): first read-only
run, activation run, flip run, and reset drill.

## 4. P1 — `PRESENT_COUNT` production rule

**[A]** Question: what value does hardware write into the notifier
record's `PRESENT_COUNT` (dword 0 bits 7:0), does it advance per
UPDATE completion, by how much, does it wrap at 8 bits, and does a
software re-arm reset it? The 16-byte layout is pinned
(`clc67d.h:34-54`, MIT); the production rule is absent from open
sources. The only open use parses the field and compares nothing
(`nvkms-sync.c:133`, MIT). The repo's two-baseline serial gate plus
re-arm epoch therefore stays a design choice `[D]` until hardware
records settle it; see [OQ_W1_STALE_NOTIFIER_PROOF.md](OQ_W1_STALE_NOTIFIER_PROOF.md)
§2 and §6.3 and [OQ_W1_NOTIFIER_SNAPSHOT.md](OQ_W1_NOTIFIER_SNAPSHOT.md).

**[A]** Tier `R` observations (gate 1, first read-only run): no read
in tier `R` can advance the count, because the record address exists
only after the gate-5b ctxdma bind and sampler path land. Tier `R`
therefore records three boundary facts only: the sampler seat is
unreachable before that bind (recorded as not-reached, never as a
pass), the offline decode and freshness rules already exist as host
checks `[V]`, and the candidate `-W` sampler offsets are frozen in
this spec so the later run needs no new design. Existing klog
carriage for the staged run is the S1b sampler fields plus raw
record words (count, status, timestamp low, timestamp high); any new
record site needs the klog-budget lane before coding `[A]`.

**[A]** Legitimate external corroboration: a Linux guest running
only open-source drivers (nvkms from open-gpu-kernel-modules, MIT, or
nouveau under GSP-RM, GPLv2 tree) could log its own notifier memory
after its own UPDATE completions with open-source instrumentation.
That could show whether firmware advances the count for that
driver's sequence on the same silicon class. It cannot show what the
stock Windows driver arms, in which slot, or in which order, and no
open tool exposes stock-driver record contents from outside. Treat
any Linux-guest count trace as firmware-behaviour corroboration
only, never as Windows-sequence evidence `[A]`.

**[A]** Staged experiment P1-W (gate 5b, flip run, separate approval):
with the executor landed and a fresh arm before each UPDATE, sample
the core record after two consecutive interlocked UPDATE completions,
once more after a re-arm with no UPDATE, and across at least two idle
retraces with no UPDATE. Record all four dwords at each sample.

| Samples show | Conclusion |
|---|---|
| Count +1 per UPDATE; survives re-arm | Serial gate stands as secondary proof |
| Count restarts at 0 on re-arm | Epoch-clear hook is required, not optional |
| Count static across UPDATEs | Demote count gate; reset-before-update is sole binding |
| Status 3 or torn words | Sampler invalid; trust no sample from that run |

**[A]** Gating: tier `R` boundary recording rides the first read-only
run. P1-W needs gate 5b landed code, B CLEAR, and explicit user
approval of the exact sampling scope. Until P1-W records data, the
count rule stays `[D]` and the fail-closed shed behaviour stands.

## 5. P2 — Windows UPDATE ordering

**[A]** Question: in which order must the Windows KMD publish the
Core and Window UPDATE doorbells for an interlocked pair, and is any
ordering tolerable given both PUTs land before any poll? Open Linux
drivers disagree by design: nvkms kicks Core first
(`nvkms-evo3.c:3101,3118`, MIT); nouveau atomic commit updates
windows first (`dispnv50/disp.c:2121-2123,2161-2162,2367`, GPLv2
tree). Both satisfy the interlock because both participants queue
before either waits. The companion bit-12 question is settled for
the single-window profile: `INTERLOCK_WITH_WIN_IMM` stays DISABLE
with no Window-Immediate participant (`clc67e.h:91-93` and
`nvkms-evo3.c:2833-2870`, MIT). Windows topology ordering remains
UNVERIFIED; Core-then-Window stays the documented default ruling,
not a hardware fact `[A]`.

**[A]** Tier `R` observations (gate 1, first read-only run): read
both channel user-control pages (core `PUT` at BAR0 `+0x680000`,
`GET` at `+4`; window `PUT` at BAR0 `+0x690000 + inst*0x1000`, `GET`
at `+4`; offsets as pinned in the repo channel model from
`clc67d.h` and `clc67e.h`, MIT), read head awake state (P6 register),
and sample each notifier record only if the gate-5b bind already
exists (otherwise record unknown). Tier `R` earns idle preconditions
only: `PUT == GET` on both channels, head awake as recorded, and no
poll between any pair of reads is needed because tier `R` writes no
PUT at all. A non-idle channel at tier `R` is a stop-and-record
outcome for the later `-W` tier, not a retry `[A]`.

**[A]** Legitimate external corroboration: Linux-guest completion
with either order is already established statically for both open
drivers and adds no Windows evidence. Black-box Windows observation
through public contracts (present completion timing under the WDDM
contract, Class C) can show toleration of a completed sequence; it
cannot reveal wire order inside the stock driver, and no open tool
measures that internal order. The only legitimate Windows-order
evidence is therefore this project's own staged `-W` run `[A]`.

**[A]** Staged experiment P2-W (gate 5b, flip run, separate approval):
publish exactly one interlocked pair in the default Core-then-Window
order with both PUTs before any poll (the executor adjacency rule),
then record `GET` advance and both notifier `FINISHED` states. Run
the reverse order only under a second approval if the default order
fails to complete `[A]`.

| Pair outcome | Conclusion |
|---|---|
| Both `GET == PUT`; both records `FINISHED` | Default order completes on this route |
| First `GET` stalls; no `FINISHED` | Stop; hold for quiescence; new REA ticket |
| One channel only completes | Interlock assumption wrong; do not retry blind |
| Hang, TDR, or bugcheck | Global abort; adapter disable path |

**[A]** Gating: tier `R` idle reads ride the first read-only run.
P2-W needs the gate-5b executor landed, B CLEAR, and explicit user
approval stating the single order to be tried. Completion earns
`[VM]` for that order on that route only; it proves nothing about
other heads, windows, or topologies `[A]`.

## 6. P3 — Arm-time scanout address (OQ-C4)

**[A]** Question: before the first `SetVidPnSourceAddress`, what
scanout address (if any) does firmware already drive, and can the
KMD read it at arm time to notify with a non-zero `PhysicalAddress`?
Open sources give a negative answer: scanout base is a method write
(`SET_OFFSET`, encoded in 256-byte units), not a register readback;
no RM control returns a live window surface address, pitch, or
format; the RG semaphore payload echoes a release value plus
timestamp, never an address. See [DISPLAY_READBACK_REA.md](DISPLAY_READBACK_REA.md)
§14 and [VBLANK_HW_PATH.md](VBLANK_HW_PATH.md) OQ-3. The honest
posture therefore stays fail-closed: no notify carries address 0,
and nothing notifies before the first address program `[A]`.

**[A]** Tier `R` observations (gate 1 plus activation run): record
`SYSTEM_GET_ACTIVE` active and stale fields (control `0x73010c`,
read-only per the gate-1 audit), `SYSTEM_GET_SCANLINE` (`0x730104`)
advance across repeated polls, `SYSTEM_GET_VBLANK_COUNTER`
(`0x730105`) advance across the same window, head awake state (P6),
and klog order of first notify versus first address program. The
OQ-C4 row in [VM_RUN_OBSERVATIONS.md](VM_RUN_OBSERVATIONS.md) already
defines the success and failure cells (zero-address notifies,
ordering versus first program); this pack reuses that row verbatim
and adds no new tag `[A]`.

**[A]** Legitimate external corroboration: none known. Nouveau
tracks the surface in driver software state, which confirms the
negative (no latch read exists in open code) without adding a
readback path. A Linux guest therefore cannot supply an arm-time
address source, and no open Windows tool exposes firmware scanout
registers beyond the P6 head-timing map `[A]`.

| Tier `R` records | Conclusion |
|---|---|
| Zero notifies before first program; no 0 address | Fail-closed hold behaves as designed |
| Any 0-address notify | Contract breach; stop; new REA ticket |
| Raster frozen; counter frozen | No live head; P3 stays blocked at pre-arm |
| Candidate address correlates across boots | Lead only; needs new REA ticket, never adopted raw |

**[A]** Gating: observations ride the first read-only run and the
activation run. Consistent raster advance with an unknown arm-time
address still leaves P3 open by design. Any future address source
needs new open evidence, B CLEAR, and explicit user approval; until
then the arm-time address stays recorded as unknown `[A]`.

## 7. P4 — Display RAMHT and ctxdma bind under GSP-RM

**[A]** Question: which producer route gets display ctxdma descriptors
and RAMHT entries in front of firmware under GSP-RM — the host-written
route or the RM alloc-plus-bind route — and does firmware lookup
consume the host-written form on GA104? Open encodings exist for both
routes (`NV01_CONTEXT_DMA 0x02`, bind `0x20102`, header MIT), but the
only open GSP producer is the host-written route: nouveau writes a
64 KiB VRAM instance-memory block, reports it with
`WRITE_INST_MEM`, and inserts RAMHT entries itself with no bind call
(`r535/disp.c:150-155,1476-1497`, GPLv2 tree). No open producer calls
bind over GSP RPC. The repo decision therefore stands: host-written
only for gate 5, with bind over GSP treated as first-of-kind firmware
probing rather than parity work. See [EVO_CTXDMA_KERNEL_WIRING_SPEC.md](EVO_CTXDMA_KERNEL_WIRING_SPEC.md)
Decision 2. Residual UNVERIFIED items even on the host-written route:
firmware RAMHT lookup semantics, the `inst << 9` overlap at context
bits 9:13, and the `0x40` default instance quirk `[A]`.

**[A]** Tier `R` observations (gate 1, first read-only run):
`WRITE_INST_MEM` (`0x20800a49`) is mutating (gate 2 and later per the
gate-1 audit), so tier `R` issues it never. Tier `R` checks only
preconditions from geometry the run already collects: reported BAR1
size and physical base (P5), the carve arithmetic (64 KiB block at
the reported-segment top, fail-closed alignment rules), and the
segment size the KMD will report (`usable` versus raw aperture). The
offline carve encoder and hash helpers already exist as host checks
`[V]`; tier `R` adds the live geometry inputs and stops there. Stage
5a must never reach any instmem, ctxdma, or channel step on any run
in this pack `[A]`.

**[A]** Legitimate external corroboration: a Linux guest running the
open nouveau GSP driver on the same GPU class would show firmware
consuming host-written RAMHT in that driver's own modeset. That adds
a firmware-version data point only; the static route evidence already
covers the mechanism, and no open tool shows the stock Windows
producer route from outside. A single future bind-status record
under our own driver (the `KdG5BindP` experiment idea) belongs to
P4-W, never to tier `R` `[A]`.

**[A]** Staged experiment P4-W (gate 5b only, separate approval):
report the carved `usable` size, establish the 8 KiB RAMHT at
instance-memory offset 0 with 1024 entries, write descriptors, then
require interlocked UPDATE completion (P2-W evidence) as the
consumer check. Rollback follows the wiring spec teardown order
exactly; a failed consumer check stops the run and leaves the bind
route untried `[A]`.

| Tier `R` geometry shows | Conclusion |
|---|---|
| BAR1 size is 64 KiB aligned; carve fits | P4-W precondition holds |
| Alignment or size rule fails | Phase 5 unavailable this boot; fail closed |
| Consumer check fails at P4-W | Stop; teardown order; no blind bind retry |

**[A]** Gating: tier `R` is a precondition record only. P4-W needs
gate-5b code landed, B CLEAR, and explicit user approval naming the
carve size and the exact writes. No run in this pack tries the
alloc-plus-bind route over GSP `[A]`.

## 8. P5 — ReBAR Windows observation

**[A]** Question: what BAR1 size does Windows assign the guest GA104,
does the ReBAR capability chain agree with the translated resource,
and does the size survive a power transition? Posture is
observe-only: firmware enumerates, Windows renegotiates on WDDM v2
and later (Class C), and the KMD observes the result. No open source
names a miniport resize opt-in, and a config-space resize write is
mutating at every gate, so no resize write appears in this pack at
any tier. See [RESIZABLE_BAR_SPEC.md](RESIZABLE_BAR_SPEC.md) for the
full detector contract and OPEN Q1 to Q10; this section records only
the read-only observations `[A]`.

**[A]** Tier `R` observations (gate 1 seat; activation run): four
reads, zero writes. (1) Translated BAR1 size and physical address
from the CM resource list (the authoritative assignment Windows
handed the driver). (2) Config-space chain walk through the
sanctioned read seat (`BUS_INTERFACE_STANDARD` preferred;
`IRP_MN_READ_CONFIG` as the single alternative; the KMD lead picks
one): capability `0x15` (VF `0x24` out of scope), structure size
`0x34`, the `BAR_NUMBER == 1` entry, sizes bitmap, current-size code,
plus the raw control dword. Record both field-width decodes (bits
12:8 and bits 13:8) when they diverge; values at or below code 15
agree under both widths. (3) Guest-versus-host delta: host-side
resource sizes as operator-recorded state (QEMU static-ReBAR
exposure expects max equals current inside the guest; older QEMU may
hide the capability entirely, which the detector must tolerate as
fail-closed-to-current). (4) Resume re-read: cached current code from
StartDevice compared with the post-resume read, logged without any
write-back. Klog carriage follows the spec tags (`RebarCap`,
`RebarCtrl`, `RebarGeo`, `RebarPwr`); adoption needs the klog-budget
lane first, and until then the raw klog plus operator-recorded
resource values carry the data `[A]`.

**[A]** Legitimate external corroboration: a Linux guest or host
with open tools (`lspci`, sysfs resource files) shows the size the
host or QEMU presents. That proves presentation only. The Windows
datum is the delta between presented size, translated resource, and
decoded capability inside the Windows guest; no Linux reading can
supply the renegotiation half of that delta `[A]`.

| Reads agree as | Conclusion |
|---|---|
| Translated equals decoded current | Assignment chain consistent; record sizes |
| Bitmap offers larger; translated stays current | Windows kept smaller size; observe-only stands |
| Capability absent in guest | Fail closed to current size; not a failure |
| Resume code differs from StartDevice code | Persistence gap logged; never repaired by write |

**[A]** Gating: the read seat is gate-1 class and rides the
activation run after its KMD wiring ticket lands, under B CLEAR plus
explicit user approval. The guarded-resize stage from the ReBAR spec
(step 6) is excluded from this pack entirely and would need its own
approval on a disposable guest only `[A]`.

## 9. P6 — PDISP head-timing wire versus engine-stall leaf 6

**[A]** Question: does the fetched display stall vector land on the
Ampere stall tree at leaf 6, and does the PDISP head-timing register
wire (`DISPATCH`, per-head `STAT`, acknowledge and enable words, head
`STATE`) match the open register map on GA104 under GSP-RM? Open
evidence pins the map: dispatch `0x611EC0`, stat `0x611C00 + 4*i`,
ack word `0x611800 + 4*i`, enable `0x611D80 + 4*i`, state
`0x612078 + 2048*i` (`dev_disp.h` v03 and v04, MIT); host ownership
under GSP-RM (`tu102.c` head-timing comment plus `ga102.c:147-165`
GSP binding, GPLv2 tree); Ampere stall tree at leaf 6
(`intr_ga100.c`). The residual is firmware-grant specific: which
`DISP` entry (instance 0 or low-latency instance 1) our firmware
returns, and whether the decoded leaf equals 6 on this stepping.
See [VBLANK_HW_PATH.md](VBLANK_HW_PATH.md) OQ-2 `[A]`.

**[A]** Tier `R` observations (gate 1, first read-only run): one
fetch of `NV2080_CTRL_CMD_INTERNAL_INTR_GET_KERNEL_TABLE`
(`0x20800a5c`, zeroed 2128-byte request; gate-1 read-only per the
audit; refusals `0x56` and `0x1b` are clean outcomes, never retried),
decoded offline for every `engineIdx == DISP (2)` grant (stall vector,
leaf `v/32`, bit `v%32`, subtree `(v/32)/2`). Then read-only register
snapshots: dispatch word, per-head stat words for heads 0 to 3, head
state words (awake equals 2), enable words read as values only, and
the claim leaf word `0x1000 + 4*(v/32)` with its grant bit. Correlate
stat `LAST_DATA` (bit 1) against `SYSTEM_GET_VBLANK_COUNTER` advance
and `SYSTEM_GET_SCANLINE` advance (P3 polls, shared pass). The ack
word write (`0x2`) and any enable write are mutating and stay out of
tier `R` entirely. Klog carriage is the existing `KdIntVec` shape
(vector, leaf register, leaf bit; refusal codes in the same tag);
any extra snapshot fields need the klog-budget lane `[A]`.

**[A]** Offline cross-check (no guest action): compare the fetched
grant against `ampere_interrupt_map.csv` (MIT, cite only) and the
MC table controls (`0x2080170d/0e/0f`, MIT). Those MC controls are
**not** in the gate-1 audit list today, so tier `R` calls only
`0x20800a5c`; adding any MC control needs an audit-list ticket
first. A map-versus-grant mismatch stops the item before any ISR
work is designed further `[A]`.

**[A]** Legitimate external corroboration: a Linux guest running
open nouveau under GSP-RM exercises the same host-owned vector
through its own IRQ chip code; open OS counters (for example
`/proc/interrupts`) could show delivery timing there. That
corroborates the Linux host path only. Windows MSI-X message routing
stays guest-specific (no open source maps GPU vectors to Windows
messages), so Linux delivery evidence cannot close the Windows half
of P6 `[A]`.

| Tier `R` records | Conclusion |
|---|---|
| Grant leaf equals 6; bit set in leaf word | Wire and tree agree; flip-run ISR may be designed |
| Grant leaf differs from 6 | Tree assumption wrong here; stop; new REA ticket |
| No `DISP` grant; clean refusal codes | Vector unavailable; flip run stays blocked |
| `LAST_DATA` never tracks counter advance | No live head timing; record and stop |

**[A]** Gating: fetch plus snapshots are gate 1 and ride the first
read-only run under B CLEAR plus explicit user approval. Enable and
ack writes belong to the flip run and need their own approval; a
clean tier `R` result designs that run but authorizes none of it
`[A]`.

## 10. P7 — Timer vector choice

**[A]** Question: which fetched-table entry is the timer rollover
vector, on which subtree and leaf does it sit, and can the pack
guarantee the timer stays disjoint from the display vector so the
display-only software timer never sources a full-WDDM completion?
Open status: subtree and leaf assignments for display, timer, GSP
doorbell, hub, and fault classes are UNVERIFIED in the surveyed
sources, and the timer-rollover source register is UNVERIFIED beyond
a snapshot flag. See [IRQ_DEMUX_MODEL.md](IRQ_DEMUX_MODEL.md)
UNVERIFIED list. The offline interrupt map (MIT) is the first
candidate naming source; it must agree with the fetched table before
any timer entry is named `[A]`.

**[A]** Tier `R` observations (gate 1; shares the P6 fetch, no second
call): enumerate every fetched entry offline (engine index, stall
vector, non-stall vector), name a timer candidate only where the
open map and the fetched engine index agree, and record leaf and bit
for both the display grant and the timer candidate from read-only
leaf-word snapshots. Separately re-run the synthetic-events audit
offline `[V]` to confirm the display-only timer boundary still holds
in code. Naming by guessed index is forbidden: an unmatched timer
entry stays UNVERIFIED in the record `[A]`.

**[A]** Legitimate external corroboration: a Linux guest with open
drivers shows timer IRQ handling under Linux numbering only. It
cannot fix the Windows guest allocation, because dxgkrnl grants
messages per guest configuration with no open mapping table. Linux
evidence therefore bounds the firmware table shape and nothing more
`[A]`.

| Tier `R` records | Conclusion |
|---|---|
| Timer vector distinct; leaf bit disjoint from display | Timer stays unused on full-WDDM path |
| Timer and display share leaf bit | Do not enable either; new REA ticket |
| No table entry names timer | Choice stays UNVERIFIED; timer display-only only |
| Map and fetched table disagree | Stop; trust neither; new REA ticket before ISR design |

**[A]** Gating: enumeration rides the gate-1 fetch pass. Any timer
enable is a mutating change needing its own B CLEAR plus explicit
user approval, with a default of never on the full-WDDM path. P7
closure means disjointness recorded, not timer delivery demonstrated
`[A]`.

## 11. Common run protocol (all tier `R` items)

**[A]** One collection pass serves P1 boundary, P2 idle, P3 polls,
P4 geometry, P5 geometry, P6 snapshots, and P7 enumeration. Order
inside the pass: P5 geometry first (StartDevice seat), then the P6
and P7 table fetch (single call), then shared raster polls (P3 and
P6), then register snapshots (P2 idle words, P6 words), then P4
carve arithmetic offline from recorded geometry. No item polls in a
loop beyond its stated bound; no failed item retries blind and no
item borrows approval from a sibling item `[A]`.

**[A]** Preconditions (all must hold or there is no run): flip-fix
image installed and hash-recorded in the HANDOFF entry; fresh
read-only host-safety preflight PASS with the crash-acknowledgement
the proposal requires; KD attached in `g`-only mode with automatic
dump collection; staged read-only poller ready; selector files in
exactly the states the approval text names (gate-1 selector as
approved, kick flag absent); adapter initially disabled for a
read-only pass. These follow [FIRST_VM_RUN_PROPOSAL.md](FIRST_VM_RUN_PROPOSAL.md)
preconditions and [VM_RUN_PROTOCOL.md](VM_RUN_PROTOCOL.md); this spec
adds no new precondition and waives none `[A]`.

**[A]** Bounds and aborts: 50 ms per control call, 5 s per item,
100 ms per raster poll, mirroring the proposal items (a) to (d). Any
bugcheck, TDR, AppHang event, storage-reset event, frozen desktop
past 2 minutes, write-shaped request, or status outside the
documented set stops the pass at once. Recovery is operator adapter
disable (BasicDisplay takeover) plus dump collection; tier `R` reads
need no undo step. Capture is the hash-verified klog copy taken
before ring wrap, scored with the standard analyzers; a torn copy is
recaptured, never analyzed `[A]`.

**[A]** Evidence discipline for the pass: each recorded field earns
`[VM]` for that field only. Absence (a counter at zero, a sampler
not-reached) is recorded as not-reached, never converted into a
pass. No tier `R` outcome upgrades any `-W` question, authorizes
gate 5a or 5b, or changes the NO-GO tables in the gate acceptance
audit `[A]`.

## 12. Existing read-only surface (inventory)

**[A]** Tier `R` may use only surfaces already classified read-only
or read-access. RM query controls: display static info
(`0x20800a01`), interrupt kernel table (`0x20800a5c`), class list
(`0x00800292`), system caps v2 (`0x50700709`), get-active
(`0x73010c`), OR get-info (`0x73028b`), DP link config (`0x731360`),
get-scanline (`0x730104`), get-vblank-counter (`0x730105`), head mask
(`0x730287`), get-supported (`0x730107`), num-heads (`0x730102`),
connect-state cached (`0x730108`), specific-get-type (`0x730240`),
DFP get-info (`0x731140`), EDID v2 (`0x730245`), connector-data
(`0x730250`). Full verdicts: [GATE1_RM_CONTROL_AUDIT.md](GATE1_RM_CONTROL_AUDIT.md).
Register reads: PDISP dispatch, stat, state, and claim leaf words
(P6); channel `PUT` and `GET` words (P2). Config reads: translated
resource plus capability-chain read seat (P5). Explicitly excluded
mutating controls include `WRITE_INST_MEM` (`0x20800a49`), channel
pushbuffer (`0x20800a58`), assign-SOR, and every DP training or link
control listed as mutating in the gate-1 audit `[A]`.

## 13. Residual register (what stays open after tier `R`)

**[A]** Even a fully recorded tier `R` pass leaves these open:
P1 production rule (needs P1-W), P2 Windows order (needs P2-W), P3
arm-time address (needs new open evidence, none known), P4 firmware
RAMHT lookup semantics plus overlap bits (needs P4-W consumer check),
Windows MSI-X message routing (no open mapping), multi-message
routing shape, and the MC table controls (need an audit-list ticket
before any call). Tier `R` can still earn decisive negatives: no
grant, wrong leaf, non-idle channel, frozen raster, absent
capability, or disjointness failure. Each negative blocks its `-W`
tier until a new REA ticket clears it `[A]`.

## Appendix A. Approval checklist (per tier)

**[A]** Paste-ready scope lines for the approval request. Fill the
brackets from the HANDOFF entry; no bracket stays empty at run time.

- Tier `R` (gate 1): image SHA `[____]`; selectors `[____]`; controls
  and reads exactly as §9 to §12; bounds 50 ms per call and 5 s per
  item; abort on any §11 condition; B CLEAR `[date]`; user approval
  `[date]`. Authorizes observation only.
- Tier `-W` (gate 5b, one item per approval): item `[P1/P2/P4]`;
  executor SHA `[____]`; exact writes `[____]`; single order or
  single route as named in §4, §5, or §7; B CLEAR `[date]`; user
  approval `[date]`. Authorizes that experiment only.

**[A]** Evidence status of this document: `[A]` static design.
No VM run (`[VM]`) and no hardware run (`[H]`) supports any statement
here. UNVERIFIED items are named in §4 to §10 and §13 and stay
UNVERIFIED until an approved run records them.






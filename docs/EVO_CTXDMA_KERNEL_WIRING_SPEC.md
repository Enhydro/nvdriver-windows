# EVO ctxdma/RAMHT kernel wiring spec (G5-1 follow-up)

**[A]** Static analysis and clean-room specification only; no VM execution
(`[VM]`), no hardware execution (`[H]`), and no kernel edits in this
ticket. This document closes the KMD half of G5-7 N1 (HIGH, gate-5
NO-GO): it replaces the hard-coded display instance-memory block
(`ampere.rs` `INST_VRAM = 0x0200_0000`) with a decided carve rule over
the reported VRAM segment, selects the verified ctxdma producer route
for GSP-RM, specifies exact per-step klog counters, rollback/teardown
order, and the handle map into the G5-2 encoder. It maps the pure
`evo_ctxdma_model` /
`evo_channel_model` glue ([`EVO_CHANNEL_MODEL.md`](EVO_CHANNEL_MODEL.md))
onto the existing `kernel-wddm` handlers and the KMD lead's
[`GATE5_KERNEL_WIRING_DESIGN.md`](GATE5_KERNEL_WIRING_DESIGN.md) phase 5
("Allocate EVO + scanout backing") whose abort conditions
("No RAMHT/ctxdma builder, unreserved instance-memory range…") this
spec discharges. All handler behavior below is read from the merged
tree (`97c6c70`); line numbers are `file:line` in that tree.
Cross-checked against the gate-5a executor brief (KMD-lead thread
`016dbb2f`, ordinal 70: RM-only stage, journal + permit + rollback,
`KdG5*` counters): stage 5a must NOT reach any step in this spec —
instmem/ctxdma/channel work is 5b-only. **[A]**

## Decision 1: carve the instmem block off the reported segment top

**[A]** Nouveau reserves display instance memory through its own VRAM
manager: `nvkm_gpuobj_new(device, 0x10000, 0x10000, …)` — 64 KiB,
64 KiB-aligned, `WARN_ON` unless VRAM — then reports it with
`WRITE_INST_MEM` (`ADDR_FBMEM`, `WRITECOMBINED`)
(`nvkm/subdev/gsp/rm/r535/disp.c:1478-1497`). On WDDM the KMD does not
own placement — VidMm does, and the KMD only reports geometry via
`DXGK_SEGMENTDESCRIPTOR4` (SegmentId 1 = local VRAM BAR1 `[0, sz)`,
[`rmapi/mod.rs:1938-1968`](../src/nvidia/src/rmapi/mod.rs:1938)). The
KMD-side equivalent of nouveau's reservation is therefore to place the
block **outside the reported range**: report `usable = sz - 64 KiB`
and put instance memory at `[usable, usable + 64 KiB)`, still inside
the BAR1 window so the host can write RAMHT entries and DMA
descriptors through the BAR1 CPU mapping. Alternatives rejected:
**hard-code** (today's `0x0200_0000` — VidMm can place over it, N1);
**planner reservation** (order-dependent, needs a never-free special
case in every free/evict path, breaks under Held-leak accounting).
The carve is static — segments are reported once at adapter init, so
64 KiB is always reserved whether or not gate 5 runs. Cost: 64 KiB of
VRAM. The exact rule is `carve_instmem_from_reported` in
[`evo_ctxdma_model.rs`](../src/nvidia/src/gpu/display/evo_ctxdma_model.rs):
fail closed unless `reported >= 128 KiB`, `reported % 64 KiB == 0`,
and `bar1_phys % 64 KiB == 0`; `inst_pa = bar1_phys + usable`
(checked add). PCI BARs sized ≥ 1 MiB satisfy the alignment; the KMD
validates anyway and aborts phase 5 otherwise. On ReBAR systems the
existing 30 GiB report cap keeps the carve below top-of-VRAM GSP
regions (`rmapi/mod.rs:1956-1962`); on small BAR1 the carve stays
inside the aperture by construction. **[A]**

Consequences the KMD must implement: (1) `fill_segment_descriptor4`
seg_index 0 reports `usable`, never the raw aperture size, once this
spec lands (single call site,
[`dxgk.rs:3532-3566`](../kernel-wddm/src/dxgk.rs:3532)); (2) no VidMm
allocation, eviction walk, or paging path may address
`[usable, usable + 64 KiB)` — there is nothing to enforce because the
range is outside every reported segment; (3) on `Held`, the carve
needs no release step (static geometry outlives the transaction);
adapter unload drops it with everything else. **[A]**

## Decision 2: host-written RAMHT is the verified producer route

**[A]** Two producers exist in open sources for the same consumer (the
display RAMHT in instance memory, read by physical RM): (a) the
CPU-RM route — RM alloc `NV01_CONTEXT_DMA` (`0x02`) plus
`NV0002_CTRL_CMD_BIND_CONTEXTDMA` (`0x20102`) per channel, with RM
writing descriptor + RAMHT entry internally (`dispchnBindCtx_IMPL`,
`nvidia-modeset/src/nvkms-ctxdma.c:130-221`,
`nvkms-rm.c:5940-5976`); (b) the GSP route — the host writes the
24-byte DMA descriptor and the 8-byte RAMHT entry directly into
`disp->inst` and creates **no** RM object for the ctxdma (nouveau
`nvkm_disp_chan_child_new` → `r535_dmac_bind`, `chan.c:76-102`,
`r535/disp.c:150-155`; exhaustive search finds zero `0x02`/`0x3D`
allocs on nouveau's GSP disp path). For the WDDM KMD on GSP-RM the
verdict is: **implement (b) host-written only**. Route (a) over GSP
RPC is REJECTED for gate 5 — no open producer for display
alloc+bind over GSP exists anywhere, so it would be first-of-kind
firmware probing, not parity engineering. Both encoders ship in
`evo_ctxdma_model` regardless (the alloc/bind params for forensics
and for a future probe experiment, which would discriminate with a
single `KdG5BindP` status record — proposed, not wired). **[A]**

What stays UNVERIFIED even on the proven route: RM firmware's RAMHT
lookup semantics (hash compatibility is assumed from nouveau
interop — nouveau writes it, shipping firmware reads it — but no
open firmware reader exists to cross-check); the `inst << 9` overlap
with `client & 0x3fff` at context bits 9:13 (reproduced bit-exactly
as nouveau computes it; hardware meaning unverified); the `0x40`
default `inst` when a bind returns `-ENODEV` (`ramht.c:63-84` — the
KMD always supplies a carved `inst_off`, so the quirk never
triggers; the model has no such fallback). **[A]**

## Step-by-step wiring (design phase 5 decomposition)

**[A]** All steps run at PASSIVE_LEVEL inside the 5b executor after
`G5MutationPermit` grants and the journal intent is appended
(`GATE5_KERNEL_WIRING_DESIGN.md` phases 0–4 already done: observe,
authorize, roots with zero params, SOR route, trained link). Order
follows `RmAllocEvoChannel` + `plan_undo` dependencies: instmem →
RAMHT → channels → descriptors + binds → slots → map verify. **[A]**

### 5.1 Reserve + report instmem (`WRITE_INST_MEM`)

**[A]** At adapter init (not per transaction): compute
`carve_instmem_from_reported(bar1_reported, bar1_phys)`; on `Ok`,
report `usable` in the SegmentId 1 descriptor and retain
`inst_phys_addr` in the adapter context; on `Err`, keep reporting
the uncarved size and mark phase 5 permanently unavailable for this
boot (fail closed, no partial carve). At phase 5 start (after
permit): encode `DisplayWriteInstMemParams` (PA@0, `0x10000`@8,
`ADDR_FBMEM`@16, `WRITECOMBINED`@20) and issue `0x20800a49` on
`(internal_client, internal_subdevice)` (existing
`ampere_display_instance_memory_setup`,
[`ampere.rs:2793-2819`](../kernel-wddm/src/gsp_session/ampere.rs:2793),
with `INST_VRAM` replaced by the carved address). Abort (rollback:
nothing to undo yet) on any nonzero RM status. Replaces N1's
hard-coded `0x0200_0000`. **[A]**

### 5.2 Establish the RAMHT (host-written, 8 KiB at instmem+0)

**[A]** Zero 8 KiB at the carved base through the BAR1 mapping (all
slots `chid = -1`, `ramht_new` semantics), then instantiate the
`DisplayRamht` mirror over it. No RM call. GA102 table geometry is
fixed: 1024 entries × 8 bytes, hash width 10. Abort only on a BAR1
mapping failure (rollback: nothing). **[A]**

### 5.3 Allocate Core + Window channels (existing G5-1 sequencer)

**[A]** Unchanged from the current gate-2 path except the aperture:
register coherent pushbuffers with aperture **3**
(`PHYS_PCI_COHERENT` — already centralized in the kernel by the KMD
safety batch `bd17b0d`; the model encoder resolves it), then alloc
`0xC67D` instance 0 and `0xC67E` for the window instance from
`windowPresentMask` (never hardcoded). Verify `PUT == GET == 0` on
both control pages before proceeding. Abort/rollback per
`EvoChannelSequencer` (reverse free, no unregister — X9). **[A]**

### 5.4 Carve descriptors, write them, insert RAMHT entries

**[A]** For each of the three binds (core sync under chid 0; window
sync + ISO under chid `1+w`): carve a 24-byte @16 slot from
`InstMemCarve` (starts after the 8 KiB RAMHT); encode the gv100
descriptor (`flags0`: kind→bit 20, page→bit 6, rw→bit 2,
target→bits 1:0; `start>>8`; `limit>>8`); write it at the carved
offset; compute `ramht_context(chid, rm_client & 0x3fff, inst_off)`
and insert `(chid, handle)` (linear probe from `ramht_hash`;
duplicate → abort, full → abort — the table holds 1024, gate 5
needs 3). DMA ranges: notifier page (one 4 KiB VRAM page per
channel, 256 B-aligned start required by the `>>8` shift);
scanout ISO (whole-VRAM `[0, ram_user)` per the G5-5 join, or the
tighter resident range — either satisfies `surface_fits_dma`).
CPU-RM `0x02` alloc + `0x20102` BIND are NOT issued on this path
(Decision 2). **[A]**

### 5.5 Program notifier slots + ISO method words (G5-2 inputs ready)

**[A]** No new work here beyond what G5-2 already encodes: the
notifier ctxdma handles feed `NotifierSlot.dma` with record indices
(16-byte units) and the ISO handle feeds `IsoProgram.ctx_dma` with
`offset_units`/`pitch_units`, all validated by `valid_notifier_binding`
/ `surface_fits_dma` before any batch is published. The wiring
addition is the map check in §7, run before the first batch leaves
the builder. **[A]**

## Exact per-step klog counters (planned tags)

**[A]** Change-only records (`klog::record(b"Tag", a, b, c, d)`,
[`klog.rs:71`](../kernel-wddm/src/klog.rs:71)); one record per phase
on success, full-field records on failure. All tags are ≤ 8 bytes
and collide with no existing source tag (`G5Deny` is the only `G5*`
tag today). Proposed (planned-tag audit: `Tag(args)` nominations): **[A]**

| Tag | When | a | b | c | d |
|---|---|---|---|---|---|
| `KdG5Imem` | carve computed (init) | 0 | 0 ok / `SegmentCarveError`+1 | `inst_phys_addr` | `usable_bytes` |
| `KdG5Imem` | `WRITE_INST_MEM` issued (5.1) | 1 | RM status | `inst_phys_addr` | `inst_mem_size` |
| `KdG5Ramh` | RAMHT established (5.2) | 0 | entries (1024) | table bytes (0x2000) | 0 |
| `KdG5Ramh` | entry inserted (5.4) | 1 | `chid<<32 \| cookie` | handle | `inst_off` |
| `KdG5Desc` | descriptor written (5.4) | `inst_off` | `flags0` | `start>>8` | `limit>>8` |
| `KdG5MapV` | handle-map verified (§7) | check id (0 core sync, 1 window sync, 2 ISO, 3 slots) | expected handle | resolved handle | 0 ok / `HandleMapError`+1 |
| `KdG5Tdn` | ctxdma teardown done (§8) | phase (0 channels, 1 DMA/DMAOs, 2 root/common) | failures | held mask bits | leaked mask bits |

Discriminating power (read a failed run back with these alone):
`KdG5Imem(a=0,b≠0)` isolates geometry (too small vs unaligned size
vs unaligned BAR vs PA overflow); `(a=1,b≠0)` isolates the RM control
from the carve. `KdG5Ramh(a=1)` triples `(chid, handle, inst_off)` replay the
exact RAMHT image offline — recompute `ramht_hash`/`ramht_context`
and diff. `KdG5MapV(d≠0)` names which cross-model identity broke
(zero/collision/slot/target). No per-poll or per-vblank records;
teardown emits `KdG5Tdn` once per phase only. **[A]**

## Handle map to the G5-2 encoder (ctx_iso / notifier handles)

**[A]** Single table the KMD enforces with `verify_gate5_handle_map`
before the first G5-2 batch is published (field invariants from
`GATE5_KERNEL_WIRING_DESIGN.md` §Field invariants): **[A]**

| KMD programs… | …from G5-1 object… | …consumed by G5-2/G5-5 as… | Rule |
|---|---|---|---|
| core channel handle | `(0xC67D<<16)\|0` | channel the core batch is kicked on | must equal `0xC67D_0000` |
| window channel handle | `(0xC67E<<16)\|w` | channel the window batch is kicked on | `w` = routed window, `w < 32`, mask bit set |
| core sync handle | `NotifierCtxDma{handle,…}` (core) | `NotifierSlot.dma.handle` + `record_index` | VRAM/RDWR; slot ≠ window slot |
| window sync handle | `NotifierCtxDma{handle,…}` (window) | `NotifierSlot.dma.handle` + `record_index` | VRAM/RDWR; slot ≠ core slot |
| ISO handle | `IsoCtxDma{handle,…}` | `IsoProgram.ctx_dma` + `offset_units`/`pitch_units` | VRAM/RDWR; ≠ window sync handle (shared chid) |
| surface address/pitch | G5-5 `ScanoutAlloc` + `ScanoutBacking` | `surface_fits_dma` + `bind_iso_scanout` | inside `[iso.start, iso.limit]`, 1024-B aligned offset, 64-B pitch |

RAMHT placement (host-written route): core sync under chid 0;
window sync + ISO under chid `1+w` (two entries, distinct handles);
descriptors carved after the 8 KiB table. The fixture `0xbeef_0001`
(`first_modeset_model.rs:439`) dies here: any programmed handle not
present in the RAMHT image aborts phase 5 before the first PUT. **[A]**

## Rollback / teardown order for instmem + ctxdma

**[A]** Follows the KMD design rollback order and `gate5_rollback_model`
(`ReleasePushBuffers`, X9): disarm vblank chain → mask → blank →
prove quiesce → retire + free Window/Core channels → release
pushbuffer / notifier / ctxdma DMA and the pinned surface only after
channel retirement → undo link/stream/power → gate DENY → seal.
Instmem/RAMHT specifics: the static carve is never freed
per-transaction (nothing to roll back on the carve itself); RAMHT
slots are freed by cookie (`DisplayRamht::remove`) after the
channels using them are freed and retirement is proven; DMA
descriptors need no invalidation (host memory, fenced by retirement
proof); ctxdma handles are released by dropping the map (host route
has no RM objects to free). On `Held` (any uncertain PUT, missing
notifier, failed quiesce, failed free): retain channels, DMA,
descriptors, RAMHT image, and the carve; release happens only via
`release_after_confirmed_reset` after the platform proves
engine/firmware reset destroyed the objects. The
`verified_pushbuffer_retirement` proof gates DMA release in both
`evo_bringup::unwind` and the rollback model; the notifier/surface
DMA release additionally requires every using channel idle (the
`GarbageCollectSyncpts` rule), which the quiesce proof already
establishes post-PUT. **[A]**

## Cross-checks and stage scope

**[A]** Against `GATE5_KERNEL_WIRING_DESIGN.md`: this spec discharges
phase-5 abort items "No RAMHT/ctxdma builder" (model + encoders
shipped, tested, audited), "unreserved instance-memory range" (static
carve rule + `KdG5Imem` proof), and "one consistent handle map"
(`verify_gate5_handle_map` + `KdG5MapV`); "PB registration mismatch"
is already closed (aperture 3 centralized, KMD batch `bd17b0d`).
"Unknown window instance" stays with route assignment (G5-3); the
map validator rejects `w ≥ 32` and the KMD must additionally check
the `windowPresentMask` bit (RM enforces it too). Against the gate-5a
executor brief (KMD-lead thread `016dbb2f`, ordinal 70): 5a is RM-only
(G5-3 plan + journal + rollback + permit) and must NOT reach
`WRITE_INST_MEM`, RAMHT/descriptor writes, channel alloc, BIND, or
notifier programming — everything in §5.1–§5.5 except the init-time
carve computation is **5b-only**, a gate-isolation audit point for
the static rule that 5a reaches training controls but never channel
alloc, MMIO methods, UPDATE, or interrupt enable. The init-time carve
itself (pure arithmetic + reporting) is stage-independent and always
on. **[A]**

## Gate-6 additions: multi-surface flip chains (G6-3)

**[A]** Gate 6 flips among N scanout buffers (plus one cursor surface)
on the already-allocated Window channel. Two ISO strategies are
modelled (`evo_ctxdma_model::IsoStrategy`); the KMD picks one at
bind time and never mixes them per surface:

| Aspect | `SharedWholeVram` (recommended) | `PerBuffer` |
|---|---|---|
| Descriptors carved | 1 (whole-VRAM range) | N (one per buffer) |
| RAMHT entries | 1 (window chid, shared handle) | N (window chid, distinct handles) |
| Per-flip reprogram | `SET_OFFSET` + pitch only (`OffsetOnly`) | `SET_CONTEXT_DMA_ISO` + offset + pitch (`RebindHandle`) |
| Instmem cost at N=8 | 8 KiB table + 32 B | 8 KiB table + 256 B |

Capacity proof (fail-closed bounds, not vibes): the 64 KiB carve
holds the 8 KiB RAMHT plus `(65536-8192)/32 = 1792` descriptor slots
(24 B at 16 B alignment); the RAMHT holds 1024 entries. A full
gate-6 chain (8 buffers + core/window sync binds + cursor-on-core)
uses ≤ 10 entries and ≤ 8.25 KiB — two orders of magnitude inside
both bounds, so exhaustion is unreachable at the model cap
`MAX_FLIP_BUFFERS = 8`; the sequencer still checks both allocations
and aborts phase 5 on overflow rather than wrapping. The cursor
surface rides the **core channel's whole-VRAM ctxdma** (nouveau
`curs507a_prepare`: handle = `core->chan.vram.handle`, offset via
the core batch, `lock_core = true`) — zero descriptors, zero RAMHT
entries, offset-only flips (`flip_cursor`); `clc67a.h` defines no
cursor surface-address method, confirming the core-batch route.
Blackwell needs no ISO ctxdma at all (resolved 64-bit addresses);
this lifecycle is Ampere-only. **[A]**

Lifecycle (`Gate6Lifecycle`): `bring_up` = zero RAMHT →
`WRITE_INST_MEM` → descriptors + RAMHT inserts → cursor record →
handle-map verify; any failure rolls back exactly the inserted
prefix in reverse (carve reset, zero live handles — failure-at-every
-step property-tested). `flip(idx)` returns what must be reprogrammed
and validates pitch/alignment; `disable(proof)` retains bindings
with `current = None`; `enable()` re-enters `Bound` (next flip
reprograms). Stop/TDR mapping: stop/remove drain = `Quiesced`
required (unproven ⇒ `Held`, nothing freed); TDR = 
`ConfirmedReset` release with no transport writes; disable→enable
retains descriptors/RAMHT (only the current flip retires).
Teardown is idempotent (`TornDown`/`Empty` teardown is a no-op
success; re-bring-up from `TornDown` re-carves from offset `0x2000`).
Counters (≤8 B, collision-free vs `KdG5*`): `KdG6Iso` bind
(a=buffer, b=handle, c=desc_off, d=cookie), `KdG6Flip` (a=buffer,
b=action 0=offset-only/1=rebind, c=offset_units, d=pitch_units),
`KdG6Drn` drain outcome (a=proof 0=quiesced/1=reset/2=unproven,
b=drained buffers, c=held bits, d=0), `KdG6Tdn` teardown phase
(a=phase 0=channels/1=RAMHT/2=carve, b=freed, c=0, d=0). Everything
in this section is **5b-only** (the 5a RM-only executor must not
reach instmem/RAMHT/descriptor writes, per the gate-isolation
rule in §Cross-checks). **[A]**

## UNVERIFIED / open questions

- GSP-RM firmware's RAMHT lookup semantics (hash/chid/context
  compatibility assumed from nouveau interop; no open reader).
- Whether GSP-RM implements display ctxdma alloc+bind over RPC
  (route rejected for gate 5; a future probe would be one BIND with
  a `KdG5BindP` status record — proposed, not wired).
- `inst << 9` overlap with `client & 0x3fff` at context bits 9:13
  (reproduced bit-exactly; hardware meaning unverified).
- Host BAR1 write path for RAMHT/descriptor writes (mapping,
  fencing, and cacheability of the carved top-of-aperture range on
  the WDDM BAR1 mapping — KMD-lead lane).
- Live execution of this spec on hardware/VM (`[VM]`/`[H]`) remains
  UNVERIFIED, as does the OQ-3 hardware latch correlation for the
  notifier completion path (G5-4 lane).

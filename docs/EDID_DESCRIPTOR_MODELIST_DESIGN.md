# EDID multi-block / CTA reads toward QueryDeviceDescriptor + mode_list [A]

**[A]** Status: DESIGN + pure-model groundwork (roadmap ranks 24/25).
WI-1 Phase A store wiring (C3) has since landed `display_state.rs` +
`QueryDeviceDescriptor` serving from the retained validated 3-block
extent with the synthetic fallback preserved; the GSP-wide multi-block
cache copy (C4) and the VM display-port walk (`[VM]`) remain open. No
hardware/VM claim for the pure model or store slice. **[A]**

## 1. WDK contract: DxgkDdiQueryDeviceDescriptor [A]

**[A]** Public contract (Microsoft Learn, `DXGKDDI_QUERY_DEVICE_DESCRIPTOR`
and `_DXGK_DEVICE_DESCRIPTOR`, dispmprt.h): the caller fills
`DescriptorLength` (buffer size) and `DescriptorBuffer`, plus
`DescriptorOffset` for video outputs — a **byte offset into the
EDID** — and the miniport returns that portion of the EDID, never
writing more than `DescriptorLength` bytes. IRQL is PASSIVE_LEVEL;
the DDI should be made pageable. It is called several times per
child: the display port driver first obtains the first 128-byte
block at initialization, and Monitor.sys later obtains selected
portions (including block 0 again). **[A]**

**[A]** Return values: `STATUS_SUCCESS` (portion returned);
`STATUS_GRAPHICS_CHILD_DESCRIPTOR_NOT_SUPPORTED` (onboard child has
no descriptor); `STATUS_MONITOR_NO_DESCRIPTOR` (connected monitor
has no EDID); `STATUS_MONITOR_NO_MORE_DESCRIPTOR_DATA` (monitor has
EDID but **not the block/range named by DescriptorOffset +
DescriptorLength** — i.e. the caller walked past the end of the
available EDID). Non-video-output children instead return a filled
`DXGK_GENERIC_DESCRIPTOR`. **[A]**

**[A]** Numeric pin already in-tree: `STATUS_MONITOR_NO_MORE_DESCRIPTOR_DATA`
= `0xC01D0008` (MS-ERREF + WinSDK `ntstatus.h`, landed handler
comment at `dxgk.rs` descriptor handler, G5-7 F1). The other three
codes are used symbolically here; their numerics are **UNVERIFIED**
in this doc (no local pin) and must not be invented at wiring time.
**[A]**

**[A]** `DxgkDdiRecommendMonitorModes` (different DDI, d3dkmddi.h):
inspects a target's monitor source mode set and possibly adds modes
through the VidPn mode-list callbacks; returns `STATUS_SUCCESS` or
`STATUS_NO_MEMORY` (other OS errors pass through); IRQL below
DISPATCH_LEVEL, pageable. The page states **no mode-count cap** —
the 64-entry bound in §4 is this repo's `mode_list::MAX_MODES`, not
a WDK constant. **[A]**

## 2. Current state, measured @ 53cb4966 [A]

- **[A]** Descriptor handler (`kernel-wddm/src/dxgk.rs:2651`
  `dxgk_ddi_query_device_descriptor`, KMDOD dispatch via the
  registration table): byte sources are the GSP cache
  `edid: [u8; 128]` (when `edid_valid`) else the synthetic
  `display.edid_block0` (128 B). It always passes
  `validated_blocks ∈ {0, 1}` to the pure slice decision
  `child_model::query_descriptor(validated_blocks, connected,
  offset, length)`, whose math is already generic in block count
  (`total = blocks × 128`, `DescriptorExhausted` ⇔
  `offset ≥ total`; a tail-crossing request returns `SUCCESS` with
  a short copy). `DescriptorExhausted` maps to
  `STATUS_MONITOR_NO_MORE_DESCRIPTOR_DATA`. Net effect today: any
  `DescriptorOffset ≥ 128` answers NO_MORE even when the base block
  declares extension blocks. **[A]**
- **[A]** Byte source that exists: `ampere_log_edid`
  (`kernel-wddm/src/gsp_session/ampere.rs`, GSP RM control
  `NV0073_CTRL_CMD_SPECIFIC_GET_EDID_V2`) — reply lands in a scratch
  buffer with a size field `sz`; the code requires `sz ≥ 128`,
  copies **only the first 128 bytes** into the cache, and validates
  magic + modulo-256 checksum for block 0. The RPC params buffer is
  sized 2064 bytes, but retention beyond block 0 does not exist:
  both kernel caches (`gsp_session.edid`, `display.edid_block0`)
  are fixed `[u8; 128]`, and no extent (`sz`-bounded, per-block
  checksummed) is stored. **[A]**
- **[A]** Core parsers already handle the pieces: `edid.rs`
  `parse_base_block` / `parse_cta_block` / `parse_extension`
  (CTA 0x02 parsed; DisplayID 0x70 checksum-validated then
  `DisplayIdUnsupported`; unknown tags checksum-validated then
  skipped) and `validate_edid(buf)` whole-buffer validation
  (extension count at base byte 126 must be present, every block
  checksum-validated by dispatch). The kernel handler does **not**
  call `validate_edid`; it uses the single-block
  `dcb::validate_edid_block`. **[A]**
- **[A]** `mode_list::build_from_edid(base, Option<&CtaBlock>)`
  accepts at most **one** CTA block; `RecommendMonitorModes`
  (`kernel-wddm/src/dxgk/kmdod/vidpn.rs:315`) ignores EDID entirely
  and offers one hardcoded 1920×1080@60 preferred mode through the
  create/add-mode callbacks. **[A]**

## 3. Pure-model design (this lane, Step 2) [A]

- **[A]** `edid::validated_extent(buf) -> Result<usize, EdidError>`
  in `src/nvidia/src/gpu/display/edid.rs`: run `validate_edid`,
  return total validated bytes `128 × (1 + extension_count)`.
  Fail-closed: any bad checksum, missing extension block, or short
  buffer is `Err` (no partial extent). At the enabling wiring the
  handler converts extent to `validated_blocks = extent / 128`
  for the existing `query_descriptor` decision — noting the u8
  parameter: a (spec-maximal) 255-extension EDID would need 256
  blocks, which does not fit u8; the wiring must refuse/saturate
  explicitly rather than wrap (practical EDIDs declare ≤ 4 blocks;
  the refusal rule is recorded here, not guessed into the model).
  **[A]**
  - **[A]/[V]** Landed helper (row 9): `edid::validated_blocks_for_extent(buf)
    -> Result<u8, EdidError>` validates the whole blob, returns
    `1 + extension_count` as `u8`, and refuses a count above `u8::MAX`
    (255-extension EDID = 256 blocks) with `EdidError::TooManyBlocks
    { blocks }` — never wraps or saturates. Host tests cover base/CTA/
    2×CTA/DisplayID counts, bad checksum, missing block, short buffer,
    and the 256-block refusal. Kernel retention (`kernel-wddm/src/display_state.rs`,
    3-block/384 B cap, atomic prepare+publish under `state_lock`) and
    `QueryDeviceDescriptor` serving from it landed in the WI-1 C3 store
    slice `[A][V]`; the GSP cache widening is C4, and VM proof stays Phase B.
- **[A]** `mode_list::build_from_edid_blocks(buf) ->
  Result<ModeList, EdidError>`: whole-blob entry point. Validates
  via `validate_edid`, builds base modes first (first base DTD
  preferred, established, standard), then appends each extension
  block **in order**: CTA VICs + CTA DTDs through the existing
  `push` (dedupe + cap), DisplayID/unknown extensions contribute
  no modes but still count in the extent. Any validation error
  returns `Err` with no partial list (the enabling kernel seat
  decides its fallback; the current hardcoded-mode behavior is
  untouched in this lane). **[A]**
- **[A]** Descriptor serving at enabling (not in this lane): retain
  the RPC reply bytes up to the validated extent in a multi-block
  cache, pass `validated_blocks = extent / 128` to the unchanged
  `child_model::query_descriptor`, and map `DescriptorExhausted`
  to `STATUS_MONITOR_NO_MORE_DESCRIPTOR_DATA` as today. PASSIVE
  only; block-bounded copies (`out` slice from the descriptor
  length, existing handler discipline). **[A]**
- **[A]** RecommendMonitorModes at enabling (later WI-2 store slice):
  build the list with `build_from_edid_blocks`, offer modes in
  list order through the existing create/add callbacks, stop at
  the first callback failure and return its status. The WI-1 C3
  slice landed the descriptor handler retention serving; the
  recommend seat stays for WI-2. **[A]**

## 4. The 64-entry cap [A]

**[A]** `mode_list::MAX_MODES = 64`; `ModeList::push` dedupes on
(w, h, hz, interlaced) **before** the cap check, promotes the
preferred flag onto an existing duplicate, and returns `false`
once 64 unique modes are stored. Insertion order therefore decides
truncation: base DTDs (preferred first), established, standard,
then per-extension CTA VICs/DTDs in block order — the cap drops
the tail, never the preferred base DTD. No WDK-side cap was found
in the RecommendMonitorModes contract (§1); 64 is a local bound
consistent with the mode-list harness expectation (roadmap rank 25).
**[A]**

## 5. Offline proof plan (executed in Step 2) [A]

- **[A]** Host unit tests in the owning modules: extent over
  base-only (128), base+CTA (256), base+2×CTA (384); bad checksum
  in extension block 2 → `Err`; declared ext count > supplied
  blocks → `Err`; DisplayID extension counts in extent, adds no
  modes; descriptor boundaries via existing `query_descriptor`
  (offset 383 len 128 over 3 blocks → short copy 1; offset 384 →
  `DescriptorExhausted`); multi-CTA mode merge (mode unique to the
  second CTA block present; dedupe across blocks; preferred stays
  the first base DTD); cap: >64 unique modes truncates at 64 with
  preferred retained. **[A]**
- **[A]** Named mutants, each RED-restored: extent ignoring
  extension checksums; multi-builder stopping after the first CTA
  block; cap raised so a 65th unique mode is stored. **[A]**
- **[A]/[V]** Row-9 landed status: `validated_extent`,
  `validated_blocks_for_extent` (including the >u8 refusal test), and
  `build_from_edid_blocks` are in-tree and host-tested; the remaining
  work is kernel retention/wiring (§2/§6, enabling lane), not model
  or helper code.
- **[A]** Gates: fmt/clippy (workspace, `-D warnings`), cargo test,
  kernel host type-check (unchanged kernel code), generated-docs
  freshness + docs-index (this doc is hand-written; audits
  regenerated by generator only if stale), full scorecard when
  load/heavy rules permit. No VM/hardware gate exists or is claimed
  for this lane. **[A]**

## 6. Explicit non-goals [A]

- **[A]** No kernel retention-array resize, no handler wiring, no
  AUX/DDC changes, no DisplayID payload decode, no VIC-table
  changes (VIC 107 caveat in EDID_PARSER.md §Not verified stands).
  Multi-source/per-child EDID storage is enabling-lane scope: the
  u8 `validated_blocks` note in §3 and the single-head caches in
  §2 bound what this lane may assume. **[A]**

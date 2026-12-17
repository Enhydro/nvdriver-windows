# Decoder Fuzz / Robustness Suite

Deterministic, offline fuzz-style robustness tests for the public
decoders in `nv-win-abi` and `nv-win-core` (evidence `[V]`). They feed
hostile input through public APIs only and assert that decoders return
errors instead of panicking — in kernel builds a panic is
`panic = "abort"`, i.e. a bugcheck.

## Running

```text
tools/run_fuzz_suite.sh
# equivalent to (single 600 s bound over both commands):
timeout 600 bash -c '
  cargo test --release -p nv-win-abi --test fuzz_wire --test escape_diff \
    -p nv-win-core --test fuzz_decoders --test fuzz_models --test fuzz_vm_evidence \
    --test fuzz_vblank_chain --test flip_fold_seqlock \
    --test fuzz_coverage_closers --test fuzz_stop_budget --test fuzz_evo_gate_model \
    --test fuzz_flip_mutation_pins \
    --test fuzz_flip_completion --test fuzz_proof_readiness \
    --test fuzz_gate5_inputs --test fuzz_flip_chain_drains \
    --test fuzz_display_gaps --test fuzz_dwm_session --test fuzz_evo_publish_ack \
    --test fuzz_first_modeset --test fuzz_flip_chain --test fuzz_flip_vblank_integration \
    --test fuzz_gate56_models --test fuzz_gate5_journal --test fuzz_gate5_rm_sequence \
    --test fuzz_gate5_rollback --test fuzz_gate6_rehearsal --test fuzz_gmmu_v1 \
    --test fuzz_isr_handoff --test fuzz_modeset_matrix --test fuzz_edid_cta_modes \
    --test fuzz_custom_timing_vrr --test fuzz_vrr_range_formats --test fuzz_hdr_models \
    --test fuzz_rebar_model \
>>>>>>> 640e31ec781eadd5257cd0296197d8a866624cfb
    --test evo_method_stream_diff --test scanout_power_e2e_diff && \
  cargo test --release --manifest-path umd/nvdriver-umd/Cargo.toml --test fuzz_cmdstream'
```

The suites also run as part of the normal workspace test gate
(`cargo test --workspace`, debug profile) and add well under a second
of runtime there. Fixed xorshift seeds, no external crates, no
`cargo-fuzz`/`libFuzzer` dependency: the same inputs run every time.
Never run with sudo; no hardware is involved.

## Coverage

`src/common/abi/tests/fuzz_wire.rs` — all 58 public `Wire` decoders
(`PciInfo`, `RmControl`, `RmAlloc`, `RmFree`, the 38 WDDM wire
types in `src/common/abi/src/wddm.rs` including the macro-generated
one-dword/one-byte-state types, the 6 UMD-submit wire types, the
8 `rm_display_ctrl` NV0073 types added in P-Ember-B1, and the 2
`rm_intr_table` NV2080 vector-table types added in G5-4d), plus the
offset-based `ConnectorEntry`/`DscCaps` codecs (random offsets incl.
`usize::MAX`, truncations, round-trip, single-bit corruptions), and
(P-Ember-B4) a `wddm_args` layout differential: hand-computed
size/align/every-field-offset tables for all 17 mirrors from the
documented field orders, including `DxgkArgQueryCurrentFence`
(12 B; CurrentFence@0, NodeOrdinal@4, EngineOrdinal@8).
Per type: random buffers of every
length `0..=512`, boundary lengths `SIZE-1/SIZE/SIZE+1`,
round-trip stability (`decode(encode(decode(x))) == decode(x)`),
every single-bit corruption of a valid encoding, and random
multi-byte corruptions.

`src/nvidia/tests/fuzz_vm_evidence.rs` (P-Muse-18 follow-up) — the
bounded klog ring-dump decoder (`decode`) and kd-log summarizer
(`decode_kd_log`): arbitrary bytes at every length `0..=512` plus
ring-saturation boundaries, structured record lines (known tags x
field shapes incl. overflow/garbage hex, CRLF, tabs), every
truncation and sampled single-byte corruptions of a structured
log. Accounting identities asserted throughout (parsed+malformed
== total == nonblank lines, tag-count sums + overflow == parsed,
bounds on every table), gate-verdict and hang-signature rules
restated as oracles, kd-log per-line DDI-name counts and
timestamp first/last/gap recomputed independently.

`src/nvidia/tests/fuzz_flip_mutation_pins.rs` (flip-chain mutation
round, main subset) — pins the F7 survivor: the completed-present
fence (`last_retired_present_id`) never rewinds across
`disarm`/re-arm after a proven retirement, in contrast to the ts
anchor which deliberately clears on disarm; plus a concurrent
token-gated latch claim/drain coherence pin for the F6b ordering
survivor class (Release retention by inspection, litmus tooling
unavailable offline — see the file header).

`src/nvidia/tests/fuzz_vblank_chain.rs` (mutation round on
`a86dfd8`) — concurrent SPSC coherence pin for `HandoffRing`: a
producer thread publishes 200k notify entries encoding the sequence
index in every field while the consumer asserts strict in-order,
field-paired retirement and a settled storm counter. Written after
the Release→Relaxed publish-ordering mutant (H9) survived every
single-threaded suite on x86-64; see the file header for the honest
weak-memory limitation.

### Mutation-round survivors without a host oracle (a86dfd8)

**[A]** Two kernel-seat mutants from the `a86dfd8` mutation round
compile clean and have **no host oracle** — review-only, no host
oracle. Recorded here for the G5-7 re-audit and the VM-run
observation list, the first places either can be observed:

- **K3 — QueueDpc-before-TRUE dropped** (`isr_claim_and_notify`):
  deleting the `queue_dpc_at_dirql` call still compiles, but admitted
  retraces strand in the handoff ring because no DPC ever replays
  them. VM observation: `DpcRuns` increments once per claimed
  interrupt and retired-flip counters advance after claims.
- **K4 — A6 proof-chain re-arm dropped** (`restart_after_tdr`):
  deleting `arm_head` still compiles, but reopens the flip chain
  behind a disarmed proof chain where no retrace can be proven
  again. VM observation: after ResetFromTimeout +
  RestartFromTimeout, retraces are admitted again (`HwVblank`
  accepted increments) and flips retire via the proven path.

Cross-reference: the core ordering survivor H9 (produce publish
`Release`→`Relaxed`) is likewise unobservable on x86-64 offline —
Release retention by inspection, litmus tooling unavailable
offline; see the `fuzz_vblank_chain.rs` header. **[A]**

`src/common/abi/tests/escape_diff.rs` (P-Muse-16) — differential
tests for the pure decoders extracted from the kernel admin/hw_exec
paths into `nv_win_abi::{escape_params, rpc_reply, user_range}`
(plus the `wddm_args` documented-layout differential, P-Muse-17):
each extracted function is compared byte-for-byte against a
transcription of the former inline kernel implementation (oracle)
over structured grids (counts, lengths, entry tables, status
grids), seeded random buffers, every truncation and every
single-bit corruption of a valid NVOS54 escape, and arbitrary
buffers of every length `0..=512` (never panic, fail closed). The
one documented divergence: escape buffers shorter than the 12-byte
ioctl header previously hit panicking kernel slicing and now
return `INVALID_ARGUMENT`.

`src/nvidia/tests/fuzz_decoders.rs` — public core decoders:

- `gsp_rpc`: `RmControlHeader` / `RmAllocHeader` / `RpcHeader` /
  `GmcApiHeader` / `GspSystemInfo` / `GspStaticConfigInfo` decoders,
  `decode_r620_gsp_init_tlv`, `unpack_raw_620`, `unpack_message_620`
  (random input, every truncation of a valid pack, every single-bit
  flip, random corruptions);
- `rmapi`: `dispatch_escape` / `dispatch_nvl_escape` on random
  buffers and on buffers carrying a valid NVL escape signature with
  randomized size/escape-id fields (fresh `RmServer` per case, no
  hardware);
- `display/edid`: `parse_base_block`, `parse_cta_block`,
  `parse_extension` (random input plus corruptions of a valid block);
- `display/mode_list`: `build_from_edid` on parsed blocks,
  `nearest_mode`, `to_klog` into buffers of many sizes (asserts the
  returned length never exceeds the destination);
- `display/head_readback`: all nine `decode_*_reply` functions;
- `display/dp_link_model`: `parse_receiver_caps`,
  `parse_lane_status`, `parse_adjust`;
- `display/evo_notifier` + `display/evo_ring`: `decode_notifier`,
  `arm_notifier`, and a seeded `PushRing` state-machine walk
  (sizes include `u32::MAX`; random reserve/publish/observe_get);
- VBIOS/firmware parsers: `vbios_devinit::parse_vbios_rom`,
  `ga10x_gsp::find_vbios_bit_offset` / `parse_riscv_bootloader`,
  `ga10x_fwsec::parse_fwsec`, `dcb::parse_dcb4x`, `fsp::parse_fmc`,
  `ga10x_booter::parse`, `ga10x_bootloader::parse`,
- `vbios_rom` (P-Muse-17): PROM window `open`/`read_dword`/`finish`
  against a sparse fake MMIO — scripted visible/shadowed/IFR v1+v3/
  bad-directory/bad-offset windows plus 256 random sparse windows
  (Ok offsets asserted in-window at a `0xAA55` signature);
  `read_dword` window arithmetic oracle over hostile `Prom` values;
- `display/dp_aux` (P-Muse-17): `DpcdCaps::parse` oracle,
  `is_link_trained` rule oracle over lane/align grids,
  `dp_aux_read`/`dp_aux_write` validation fail-closed oracle (no
  MMIO touched) plus scripted-fake happy paths (ADDR/CTRL/DATA word
  sequences, NACK/timeout surfaces);
- `gsp_transport` ring pages + `rmapi::controls` fill (P-Muse-17):
  `write_ring_pages`/`read_ring_pages` differential oracles over
  wrap-around page math incl. round-trips; `fill_gr_info_entries`
  index-preservation/determinism/spec-constant arms;
  `ga10x_r570::parse_msg_element`, `GspElfImage::parse` (four
  architectures, both cc modes);
- `gsp_sequencer::Command::decode` (random input plus every opcode
  arm) and `mmu::decode_pte` (all architectures, random bits/pages).

`src/nvidia/tests/fuzz_edid_cta_modes.rs` — multi-block EDID
extension decoder + whole-blob mode builder (P-Ember-B1 follow-up
on `wt/glm-edid-cta`): declared-extension-count sweep (0..255 vs
supplied 0..5, trailing bytes, partial final block) against an
independent extent oracle; per-block checksum gate (flip any byte
of any validated block -> fail, re-fix sum -> pass); CTA data-block
length-overrun sweep (tags 1/2/3/7 x len 0..31 x dtd_off grid,
tag-7 zero-length, dtd_off out of range); duplicate-VIC dedupe
(within/across extensions, native-bit variants, VICs 2/3 timing
collision) against a VIC-table oracle; `MAX_MODES` boundary through
12 CTA extensions of unique DTDs (len stops at exactly 64, order
and preferred pinned); seeded random/mutation sweep (random
buffers, bit flips, truncations, declared-count edits, block
swaps) asserting extent/validate/build agreement and list
invariants (distinct, <=64) on every `Ok`. Mutants proven RED
then restored: extent ignores declared count, validator skips
extension checksums, CTA walk bound raised past `dtd_off`, push
dedupe removed, `MAX_MODES` 64->65.

`src/nvidia/tests/fuzz_hdr_models.rs` — unwired F1/F2 HDR models:
arbitrary buffers at every length 0..=256, truncations/corruptions of a
valid EDID/CTA pair, a layout oracle differential for the CTA-861 HDR
static metadata / colorimetry block decoders (reserved bits, lengths,
optional luminance consistency), and seeded Advanced-Color decision
invariants (`hdr_allowed` equals the sink ∩ depth ∩ model intersection;
`DXGI_COLOR_SPACE_RESERVED`/HLG spaces never produced; MF chroma siting
and subtype exact).

`src/nvidia/tests/fuzz_models.rs` — pure-model state machines under
seeded random op sequences (no-panic plus per-model invariants and
deterministic-replay equality):

- `hw_gate::evaluate_gate`: exhaustive truth table (opt-in x abrupt x
  ack x counter values incl. `u32::MAX` x requested gates) against an
  independent oracle restating the documented rules;
- `vidpn_model`: `recommend_functional_vidpn` over random inputs and
  random mode budgets, plan/encode bounds;
- `child_model`: `plan_discovery` over random connector/cache inputs,
  `query_descriptor` slice invariants;
- `present_model`: `Presenter` op sequences (flip/vblank/visibility/
  interrupt/retime/completion) with queue-bound, monotonic-counter,
  and visible-implies-programmed-address invariants;
- `vidmm_model`: alloc/free/touch/evict/fragmentation and
  `translate_paging_op` sequences; allocation records are checked
  against segment bounds, plan capacity is respected;
- `gmmu_ga10x`: `PageTableBuilder` constructor fuzz (unaligned/huge
  base PAs), random map/unmap/walk/lookup with arena monotonicity and
  capacity invariants, VA-index bounds, PTE codec on random words;
- `dp_link_model`: `run_training` over status samples derived from
  random DPCD bytes via the public parsers, log bounds, plus
  `required_mbps` / `available_mbps` / `choose_link` scalars;
- `evo_bringup`: sequencer driven against a fake `EvoPlatform` with
  call-counted fault injection swept over every call site (transport,
  RM-status, and ambiguous-timeout error modes): every error path
  returns `Err` and leaves the machine recoverable by teardown;
  stalled/suppressed/wrong-notifier kicks time out as errors.
- `evo_channel_model`: `EvoChannelSequencer::bring_up` over randomized
  core/window/cursor plans against a fault-injecting fake transport:
  success allocates `2 + channels` objects, teardown and every
  per-op-index rollback leave zero live handles, frees exactly reverse
  the completed prefix, and seeded runs replay byte-identically.
- `gate6` multi-surface: random flip chains (1..8 buffers + cursor,
  both ISO strategies) against a fault-injecting transport — success
  binds with in-carve descriptors (< 64 KiB) and correct
  offset-only/rebind flip actions, every failure point rolls back to
  zero live handles in `Empty`, disable/enable retains bindings,
  teardown idempotent, seeded replay deterministic.
- `gate5_budget_fit`: Gate5 undo plans of random prefixes under
  random budgets replayed through both the fit oracle and the real
  `simulate_rollback` executor (row-for-row `Ran`/`SkippedBudget`
  agreement, identical final ticks, deterministic replay), plus
  combined handle-space churn (G5-1 EVO + G5-5 RAMHT + G5-6 journal +
  `channel_alloc` seeds) against a shadow set — collisions and
  free-order refusals exact, never over/under-reported.
- `evo_ctxdma_model`: instmem reservation over random bases (aligned
  VRAM reserves, the rest rejects), RAMHT insert/search/remove churn
  with carve-backed instance offsets (unique slots, probe termination,
  cookie recycling, WindowImm/cursor binds refused), ctxdma
  alloc/bind encoders over random inputs, DMAOBJ flags/range edges,
  strict lifecycle-phase advance, segment-carve accept/reject over
  random geometries, handle-map accept/reject over random handles,
  and seeded replay equality.
- `channel_alloc_model`: `ChannelBringupPlan::build` over randomized
  adapter facts/requests (engine selection incl. out-of-range copy
  indices, handle seeds incl. exhaustion bounds, capacity/page-size
  edges); on success, step-index sequencing, `encode_step_params`
  bounds at tiny/exact/large destinations, reverse-order teardown,
  and `build_rollback_for_failed_step` at *every* failure index
  (rollback refs only ever name steps before the failure);
  deterministic rebuild equality; all reply decoders
  (`decode_gsp_control_reply_header`, work-submit-token, channel
  alloc, subdevice engines V2, FIFO channel count/mem-info/device
  entry/get-info) over random and truncated buffers.
- `engine_push_model`: `MethodStreamWriter` emission over random
  tiny/exact/large caller buffers (subchannel/method/count/alignment
  edges; written-word accounting always within the buffer);
  `emit_ce_dma_desc` and `emit_paging_plan_pushbuffer` over random
  `CopyEngineDmaDesc`/`PagingPlan` sequences into
  `AMPERE_DMA_COPY_A`; Compute/Graphics sync and PCAS dispatch
  builders over random descriptors (inline-QMD lengths 0/64/65,
  unaligned and huge QMD/inline addresses); and
  `submit_work_item_to_ring` integration against a real
  `ChannelBringupPlan` + initialized `ContextRingModel` with random
  offsets/emission sizes/fences (summary consistency when `Ok`,
  fail-closed on zero emission and out-of-arena offsets).
- `power_lifecycle_model`: exhaustive `(state, event)` transition
  cross-product plus seeded random event sequences with replay
  determinism; asserts the surprise-removal invariant (once
  `SurpriseRemoved` is entered, no emitted step requires the GPU and
  every further transition is rejected), plan capacity, submissions
  allowed iff `RunningD0`, and the happy-path Start->D3->D0->Stop
  chain.
- `telemetry`: random/truncated/corrupt buffers into
  `decode_repo_control_reply` for every command (incl. unknown),
  `FbInfoList` / `BusInfoList` / `EngineLoadTimes` decoders (bounded
  counts asserted), the FB/BUS request encoders round-tripping
  through their decoders, `memory_usage` accounting, snapshot ->
  `AdapterPerfData` conversion, and `set_engine_utilization` bounds.
- `mpo_model` (P-Muse-9): `check_mpo3_support` over random plane
  arrays (scaling/rotation/format/colorimetry/HDR mutation), timing
  and caps edges; validated planes asserted clipped inside timing
  bounds with aggregate-bandwidth accounting; `VrrRange` clamp and
  `validate_target_adjusted_colorimetry` scalars;
  `build_mpo_flip_plan` over random dirty rects/sync/current-next
  states (dirty-rect capacity, modeset-vs-immediate rule,
  deterministic rebuild equality); `DirtyRects::push` capacity.
- `hdmi_audio_model` (P-Muse-9): `pack_infoframe` and the
  AVI/Audio/VSIF/HDR-DRM encoders over randomized parameters
  (every `Ok` packet asserted to verify: byte sum % 256 == 0, exact
  length); `parse_sads` bounded counts; `encode_eld` from fuzzed
  `EldInputs` + SAD lists (length/header/summary round-trip) and
  `decode_eld_summary`; the E-DDC sequencer under random
  ACK/DEFER/NACK/timeout injection (bounded steps to a terminal
  state, retry bounds, op-shape invariants). One known panic is
  recorded below (ELD encode with a 0-channel SAD).
- `sim_gpu_model` (P-Muse-9): hostile `SimGpuDevice` sequences —
  random map/unmap/walk/translate, physical and VA reads/writes at
  unmapped/out-of-range/huge addresses, pushbuffer word writes,
  channel register/unregister/stall/snapshot at random chids,
  fixed-table channel exhaustion (`MAX_SIM_CHANNELS` admits, the
  next fails, a freed slot admits again), `step` over random GP
  budgets (executed count bounded), poll/retire and hang checks,
  and stalled-channel TDR recovery via
  `SchedulerModel::plan_tdr_reset` + `apply_tdr_recovery` (stall
  cleared after recovery).

`umd/nvdriver-umd/tests/fuzz_cmdstream.rs` — NVCS cmdstream and the
software reference executor:

- `cmdstream::replay` / `replay_limited` / `for_each` on random
  buffers (lengths `0..=2048` sampled, v1/v2/corrupt headers and
  totals), every truncation and single-bit flip of a valid stream
  containing every record type, and the writer API under random
  record kinds/payloads;
- `refexec::execute` on random valid-ish streams into a small
  framebuffer with sentinel guard bytes past the surface: no panic
  and no write outside the bound surface. (Execute-on-corrupted-stream
  coverage is decode-only until the known panic below is fixed.)
- `pre_gsp_exec_model` (P-Muse-10): `PreGspProfile::from_arch_family`
  over every `ArchFamily` (GSP-only archs asserted fail-closed with
  `UnsupportedArchitecture`); `encode_inst_pdb_writes`,
  `encode_ramfc_init_writes`, and `encode_runlist_entry` over random
  configs (unaligned/huge PAs, aperture incl. `Peer`, pasid overflow,
  channel-id boundaries, output sizes 0..max) with written-count and
  `word(idx)` bounds asserted; `PreGspBringupPlan::build` over
  random configs (bounded plan length, unlock parity holds,
  deterministic replay equality).
- `video_engine_model` (P-Muse-10): capability lookups
  (`caps_for` / `max_sessions` / `class_id` / `engine_type_2080`) over
  every arch x kind x instance incl. the `NVENC_SESSIONS_UNLIMITED`
  parity rule; `VideoSessionTable` allocate/submit/complete/destroy/
  reset sequences over random archs/kinds/codecs, incl. 16 concurrent
  NVENC sessions, busy-destroy refusal, OFA codec rejection,
  stale-ID fail-closed behavior, and table capacity bounds.
- `mst_topology_model` (P-Muse-11): RAD encode/decode round-trips
  (incl. odd-length padding canonicalization) and malformed
  truncation; sideband framing via `pack_message`/`unpack_message`
  (round-trips, every single-bit corruption, fake lengths incl.
  `usize::MAX`, random packets) with CRC4/CRC8 verification paths;
  all five body codecs (LINK_ADDRESS port, ENUM_PATH_RESOURCES,
  ALLOCATE_PAYLOAD, CONNECTION_STATUS_NOTIFY) round-tripped and fed
  hostile buffers; `stream_pbn` edges (0 lanes -> `u64::MAX`, huge
  clocks); `VcpiTable` allocate/free/reuse sequences with slot
  accounting and endpoint release; `plan_routes` over random
  heads/endpoints (SOR/VCPI uniqueness in successful plans,
  branch-unplug release recovery, deterministic replay equality).
- `nvml_policy_model` (P-Muse-11): `policy_for` totality over every
  `ArchFamily` with `clamp_power_limit` unlock parity (clamped value
  always inside `[min, max]` when present); `PState::from_raw` /
  `ClockDomain` round-trips and bounds; `evaluate_throttle` bitmask
  rules (idle bit only alone) and `clamp_clock_khz` ceilings;
  `EccState` record/reset sequences (checked-overflow records leave
  counters and retired pages untouched, volatile reset preserves
  aggregate + retired totals, threshold status semantics);
  `report_from_snapshot` over random `GpuTelemetrySnapshot` inputs.
- `hw_queue_model` (P-Muse-11): seeded hostile scheduler sequences
  (create/destroy context+queue, submit/signal/present, poll, wait,
  preempt, hang-check, TDR freeze/restart, seam queries) asserting
  rejected submits never advance `last_submitted`/`submitted_count`,
  per-queue fence isolation, `WaitUnblocked` notification/summary
  consistency, TDR freeze rejection + restart recovery invariants,
  byte-identical `encode_tdr_plan` output, and deterministic replay;
  `snapshot_for_submit` / `channel_request_for_queue` /
  `export_tdr_into_submit` seam totality over random handles.
- `vram_vaspace_model` (P-Muse-12): `PhysicalMemory` geometry matrix
  (32 GiB ReBAR vs 256 MiB small-BAR vs oversized/zero BAR, overflow
  and alignment rejections, vidmm seam mapping); `SegmentAllocator`
  hostile alloc/free/try_evict/double-free/wrong-kind sequences
  (alignment, non-overlap, tile-chain contiguity + coalescing,
  free/live accounting identity, pinned eviction refusal,
  `fragmentation_permille` bounds, deterministic replay);
  `VaAllocator` alloc/alloc_at/free (guard-range, overlap,
  double-free, alignment, out-of-range invariants) and
  `plan_map_into_gmmu` against a real `PageTableBuilder`
  (map + lookup + overlap-rejection seam).
- `bar_engine_init_model` (P-Muse-12): `PmcRegister::for_arch`
  totality over every `ArchFamily`; verified legacy masks and
  `EngineResetRequest` validation (CE bounds, zero-mask rejection);
  `resolve_engine_mask` legacy-vs-device-enable rules;
  `emit_engine_reset` exact step sequences and plan-capacity
  fail-closed behavior; `plan_cold_boot` / `plan_tdr_reset` /
  `plan_d3_resume` over random request lists (>16 engines, CE
  rejects, empty TDR) with `VerifyTimer`-terminated plans and
  `encode_bar_plan` bounds at short/exact/large outputs;
  `TimerSample` hi-lo-hi stabilization, retry-budget exhaustion
  (`UnstableTimerRead`), and `timer_elapsed_ns` overflow/wrap
  bounds; `select_boot_firmware_path` over
  arch x WPR-state x lifecycle-state (pre-GSP always direct,
  verified -> GSP-RM, otherwise `WprNotReady`) and
  `append_boot_lifecycle_steps` against `power_lifecycle_model`
  (BootGspRm presence rules, capacity fail-closed).
- `color_cursor_model` (P-Muse-12): 1D LUT validator (monotone,
  non-monotone, corrupt, oversize >1024 entries, bad channel
  counts, empty) plus identity/sRGB builders (endpoints exact,
  outputs re-validate); all 18 YUV CSC selector combinations plus
  RGB (LTD matrix shared across bpc asserted by pointer identity,
  identity passthrough at `i32` extremes, saturating application);
  `CursorSize::from_pixels` totality, `validate_pointer`
  size/hotspot/surface matrix, `clip_cursor` over extreme
  negative/huge positions (visibility/clip consistency, bounds),
  and the cursor plan state machine (set/show/hide/move sequences,
  visible-implies-programmed invariant, deterministic replay).
- `first_workload_model` (P-Muse-15): fault injection at every one of the
  10 `WorkloadStage`s on fresh buffers plus a seeded random 48-run
  fault sequence over reused buffers (rollback-to-zero invariant:
  undone prefix exactly the reversed completed stages,
  `gsp_handles_left == 0`, `hw_queues_left == 0`, no live vidmm alloc;
  completed runs assert the full report digests); byte-identical
  outcomes across fresh buffer pairs per stage; `run_tdr_path` on
  dirty and fresh buffers converging to the same recovered report.
- `irq_demux_model` (P-Muse-15): `IrqTreeMode::for_arch` totality
  oracle over all 11 `ArchFamily`s; `classify` over 512 random
  snapshots (full/huge/small/empty mask words) against an independent
  event-family oracle (claim/count consistency, adapter seam
  totality `to_submit_notify`/`to_hw_notification`/
  `to_present_interrupt`); `ack_and_rearm_steps` determinism, step
  bounds, zero steps when `NotOurs`, register-offset oracle;
  `IrqRing` enqueue/dequeue accounting over 200 snapshots under
  overflow (classified == dequeued + queued + dropped at every step).
- `dma_sg_iommu_model` (P-Muse-15): `DmaMask::from_bits` domain
  (0..70) and `covers` oracle over overflow-edge base/len pairs;
  `max_phys_bits_for_arch_aperture` over every family x aperture;
  `SgExtent::new` zero/misaligned/overflow oracle; hostile
  `ScatterGatherList::push` sequences (capacity 64, DMA-mask and
  GPU-limit refusals never grow the list); `coalesce_sg_runs` exact
  coverage with page-aligned sorted disjoint spans, fail-closed
  `CapacityExceeded` on outputs 0..5, deterministic replay;
  `map_sg_into_gmmu` round-trip (lookup + unmap) against a real
  `PageTableBuilder`, plus misaligned/zero-length spans, misaligned
  and VA-window-overflow bases, and tiny write buffers. One known
  panic is recorded below (`DmaMask::covers(0, 0)`).
- `fence_tracker` (P-Muse-17): `is_stale` wrap-rule oracle (grid +
  1024 random pairs); seeded submit/raise/accept/reset sequences
  against an independent oracle state machine, incl. out-of-range
  nodes (untracked = always accepted, never stored);
- `fifo` (P-Muse-17): `ccsr_binding` / `runlist_command` /
  `userd_words` / `single_channel_runlist` encoder oracles over
  random instance/address/aperture/field grids (alignment, range and
  field-bound refusals); `ring_channel_doorbell` token recording;
- `hardware` (P-Muse-17): `admit_pci_device` / `pci_admitted`
  oracle restatements over random vendor/device/class sweeps plus
  full-table admission agreement;
- `gsp_pointer_controls` (P-Muse-17): `forwards_flat` ==
  `!holds_user_pointer` complementarity, `POINTER_CONTROLS`
  membership, `escape_forwards_flat` oracle over RM_CONTROL-family
  ids and short payloads;
- `panel_edp_psr_model` (P-Muse-15): `validate_timings` oracle over
  256 random timing sets (sanity cap + T12 floor) with
  `PanelSequencer` `BadTimings` agreement; full legal power walk
  incl. the T12 cooldown gate; random panel/PSR event sequences
  (seeded replay equality of encoded op logs and end state, retry
  budget and plan-length bounds, hostile `Rect` extremes incl.
  negative origins); PSR caps gating for PSR1/PSR2 `Enable`, PSR2
  selective-update payload exactness, zero-area dirty-rect no-op;
  brightness domain/nits saturation and `plan_brightness_ramp`
  monotonicity + exact landing + `PlanFull`/`ZeroStep`/
  `OutOfRange` paths; plan encoders against hand-built absurd
  lengths (`usize::MAX`) at output sizes 0..64; `stream_pbn_edp`
  positivity over hostile clock/bpp/rate/lanes/FEC inputs.
- `dxbc` (P-Muse-9): `parse_container` / `decode_container` /
  `decode_shader` over random buffers (lengths `0..=2048` sampled,
  corrupt DXBC headers/totals/counts, tiny output buffers), plus
  hand-built valid VS4.0/PS5.0 containers (the in-crate assembler is
  cfg(test)-only) at every truncation and single-bit flip.
- `shader_vm` (P-Muse-9): `run` over random decoded instruction
  sequences (random opcodes incl. sample/ret/control, operand
  kinds/indices/swizzles/masks, `src_n` past the file end) with
  budgets from 0 to `u32::MAX` — always `Ok`/`Err` within budget,
  never a hang; and decoded-from-container programs executing to
  `Stop::Return` within budget.
- NVCS 26..28 + shader_vm P1-32 (P-Muse-10): `REC_BIND_CB` /
  `REC_STENCIL_STATE` / `REC_CLEAR_STENCIL` through `replay` and
  `refexec::execute` — hand-rolled raw streams for invalid
  slot/unaligned-len/truncated-payload records, valid-stream
  truncations and bit flips, and random mixed streams with draws
  against sentinel-guarded color and D24S8 depth/stencil buffers
  (no writes past either surface); `shader_vm` sequences covering
  `cb0..cb3` byte-slot reads (random slot lengths incl. empty),
  `o0..o3` MRT writes, and `exp`/`log2`/`sincos`/`sample_b` over
  finite/NaN/Inf/subnormal immediates under bounded budgets.
- NVCS 29/30 + shader_vm P1-33 (P-Muse-11):
  `REC_SHADER_RESOURCE_SLOT` / `REC_SAMPLER_SLOT` valid,
  out-of-range (slot > 3, filter > 1, address > 2), truncated and
  bit-flipped streams through `replay` and guarded `execute`, plus
  random mixed slot-record/draw streams; `shader_vm` sequences over
  `o0..o7` MRT writes from `v0..v7` varyings and
  `t0..t3`/`s0..s3` sample/sample_l/sample_b/ld bindings (unbound
  and out-of-range slots, random bound flags and slot arrays,
  finite immediates incl. NaN/Inf/subnormals, budgets
  `0..=u32::MAX` — always terminates `Ok`/`Err`).
- NVCS 31..34 + shader_vm P1-34 (P-Muse-12):
  `REC_BIND_IB` (format 42/57 alignment rules, misaligned/huge
  offsets and lengths), `REC_DRAW_INDEXED_TOPO` (topo 4/5 vs invalid,
  count/start/base-vertex underflow and overflow edges),
  `REC_SCISSOR_RECT` (inverted/huge/negative rects) and
  `REC_BLEND_CONST` (NaN/Inf/huge constants) — valid stream at every
  truncation and single-bit flip, hostile field combinations, and
  random mixed streams through `replay` plus sentinel-guarded
  `execute_shaders` (color and D24S8 depth guards asserted intact);
  `shader_vm` `o0..o7` writes from `v0..v7` and
  `t0..t3`/`s0..s3` sample/sample_l/sample_b/ld under bounded
  budgets (unbound/out-of-range slots, random bound flags).

`src/nvidia/tests/fuzz_flip_completion.rs` (flip-completion contract,
Pi-K2) — `flip_completion_model` (composing `vblank_notify_model`) under
seeded random op sequences (2048 runs x up to ~44 ops: head
arm/disarm/running toggles, `SetVidPnSourceAddress` programs and
refusals, `ControlInterrupt` toggles, hardware vblanks with valid,
not-begun, or invalid-status latch evidence, software ticks, scanline
queries, DPC drains, TDR ticks). Per step: every flip stays in a named
state and every open wait in a named verdict (`Progressing` or
`HeldSilentHang{reason}`); `notify_emitted <= hw_vblank_accepted`;
OS-visible completions only through the CRTC_VSYNC notify;
`SoftwareTimerTick` provably changes nothing (R1 fake-vblank guard);
held-time saturates. Differential recount: an independent chain shadow
replays the same hardware vblanks and its `NotifyInterrupt`/
`CompleteFlip` op counts and Ok/Err outcomes must equal the model's
notify/completion/accepted/shed accounting. Deterministic replay is
byte-identical via `encode_state`. Fixed rehearsals: the guest-evidence
silent hang (flips into a source-less adapter stay named-held through
software-tick floods and TDR ticks past `TdrDelay`, no notify, no
completion) and the healthy gate-5 path (armed+running+enabled
every flip completes on the first matching retrace). Registered in
`tools/run_fuzz_suite.sh`.

`src/nvidia/tests/fuzz_proof_readiness.rs` (C4 seam, Pi-K2) —
`proof_readiness::ProofReadiness` under seeded random sequences
(200 seeds x 200 ops: program/registration ready toggles, bind with
epoch 0..=5, random/wrong-class snapshots, every clear reason, same-PA
rebind, read-only observation). Per step: no panic; getters never
mutate; `ready_to_program` implies both ready bits and a nonzero
epoch; `proof_ready` implies a nonzero epoch and a valid sample; an
unbound state never reports a valid sample, a sampled word, or either
predicate; a sampled word exists only while valid; every clear reason
is total. Registered in `tools/run_fuzz_suite.sh`.

`src/nvidia/tests/fuzz_flip_chain_drains.rs` (T-c/T-c2) — offline
TDR/stop drain proofs for `flip_chain_model::FlipChain` consuming
`HardwareVblank { ts_ns, vsync_boundary, proven_address }` events:
per-token-state drain kind mapping (`Queued`/`CancelledPending` →
`Cancelled`, `SupersededPending` → `Superseded`, never `Flipped` from
a drain), bounded drain (≤ `MAX_PENDING_TOKENS` outcomes; batch-cap
const proof), disable→enable discipline (drained-by-TDR refuses
everything; re-entry only via `restart_after_tdr`), terminal Stop
(`75e564b`: further drains/restart refuse `WrongState` with no
counters moved; fresh `FlipChain::new` is the only re-arm), fence
strictly increasing across restarts, sticky `FlipCounters`
(restart moves none; all six monotone), and `ts_ns` monotonicity
surviving drain+restart — targeted tests plus seeded random streams
(6 × 400 ops, wrong-proven-address and non-monotonic-ts injections)
asserting every invariant after every op, with deterministic replay.
Registered in `tools/run_fuzz_suite.sh`.

`src/nvidia/tests/fuzz_refused_into.rs` — `[V]` consistency
differential for the scratch-batch refusal seam: twin chains driven
through identical seeded random op sequences (submit/ack/vblank/
refuse, 300 seeds x 80 steps), each refusal applied via the by-value
`note_program_refused` on one twin and via `note_program_refused_into`
with a poisoned multi-op stale scratch on the other. Asserts outcome
equality, byte-equal batches on success, scratch untouched on
validation error, and equal counters/pending lengths after every op
(>500 legal refusals exercised across the seed set). Wrapper and
`_into` share the emission core by design, so this pins the scratch
discipline, not refusal legality. Registered in
`tools/run_fuzz_suite.sh`.

`src/nvidia/tests/fuzz_presenter_lifecycle.rs` — `[V]` spec-model
sequence fuzz for the S2 `ScanoutPresenter` lifecycle
(register/resident/submit/ack/refuse/unregister/proof-clear; 120
seeds x 120 steps) against an independent mirror model encoding the
contract order: occupied/format/proof-alias refusals at register
(register clears residency), facade-ordered submit rejections
(ProofPending quarantine, BadPitch, FormatMismatch, BufferInUse/
BufferOnScreen, NotResident), head-only ack legality (double-ack and
refusal-after-accept refuse), exactly-once completion with monotonic
fence, unregister certificates (exact source/VA/alloc/PA fields,
monotonic generation) quarantining the retired identity until
`note_proof_cleared` consumes the exact certificate (stale, consumed,
fabricated, and ts=0 clears refuse; fence advances only on valid
clears). Registered in `tools/run_fuzz_suite.sh`.

`src/nvidia/tests/fuzz_coverage_closers.rs` (P-Ember-B1) — seeded
random + oracle-differential coverage for the modules that had no
fuzz/differential suite (baseline `tools/test_coverage_baseline.json`
shrunk 29 -> 2; only the two crate-root `lib.rs` aggregators remain):
P-Ember-B4 additions in the same file: `fence_tracker` differential
vs an independent RFC1982 serial-number reference (found and fixed
plain-compare wrap bugs in `is_stale`/`fetch_max` accumulation and
the `submitted == 0` sentinel), and a `vblank_notify_model`
sequencing shadow (no `CRTC_VSYNC` before a head is armed, software
ticks frozen, one latched flip per hardware vblank). `fuzz_stop_budget.rs`
(now registered in `tools/run_fuzz_suite.sh`) gained a u128 shadow
differential for elapsed/remaining/deadline/expiry/timeout math.
`dp_train_sequence` (random caps/timings, `validate_plan` shape,
strictly-advancing fallback edges, scalar-code oracles),
`gmmu_v1_model` (PTE/dual-PDE codec round-trips + single-bit
corruptions, builder map/walk/unmap with replay equality, hostile
VA/size attempts), `umd_submit_valid` (random/truncated/corrupt
byte entry points, fence-unchanged-on-rejection, caps/handle
overflow), `hdcp`, `vrr_gsync`, `fan_cooler`, `ada_tensor_unlock`,
`evo_window` (sentinel buffers untouched on rejection),
`gsp_split_turing`, `nvlink`, `ofa_nvjpg`, `rc_watchdog`, `rtd3_pm`,
`sync_timeline` (slot-order shadow), `video_falcon`, `gsp_live`
(queue/log-ring/CC oracles), `ga10x_gfw`, `ga10x_falcon_ctl`,
`ga10x_hs_falcon`, `ga10x_boot`, `ga10x_wpr_meta` (layout chain,
heap monotonicity, register-decode differentials),
`pre_gsp::{falcon,mc,acr,pmu}` (write-sequence oracles, frame
parse fail-closed before MMIO), `wddm_state` (seeded random op
sequences, counter monotonicity, replay equality), and
`first_modeset_model` (random config/sink/EDID runs, trace bounds,
rollback accounting, `hw_gate` differential at the gate stage).

`src/nvidia/tests/fuzz_gate5_inputs.rs` (gate-5 readback provenance,
registered in `tools/run_fuzz_suite.sh`) — seeded fuzz for
`gate5_inputs` + `gate5_aux_read`: garbage/truncated readback bytes
never panic (wrong-length replies map to the typed `Short` errors;
`build_sequence_inputs` without a trained readback can only fail with
a provenance variant), `select_link` lane monotonicity in the board
cap plus payload-carrying re-proof (`available_mbps >= required_mbps`),
exhaustive `source_lane_limit` lane-field nibble, AUX plan chunking
bounds/coverage, reply-eval failure ordering over random bytes, and
`drive_aux_reads` against scripted sinks (`CleanHbr3x4` caps block,
`PostLtAdjustOnce` post-LT bit, `FlakyAux` defer-retry convergence and
`DeferExhausted`/nack/timeout fail-closed).

## Panics found and fixed

The first run found two public decoders that panicked on near-`usize::MAX`
offsets because they added the offset before bounds-checking. Both are fixed
(checked/saturating arithmetic returning the module's existing error) and their
reproducers now run as ordinary tests in `fuzz_decoders.rs`:

| Decoder | Minimal input | Former failure | Test |
|---|---|---|---|
| `dcb::parse_dcb4x` | 64-byte zero buffer, `dcb_offset = usize::MAX` | `attempt to add with overflow` | `dcb4x_huge_offset_returns_err` |
| `ga10x_fwsec::parse_fwsec` | 64-byte zero buffer, `bit_addr = usize::MAX` | `attempt to add with overflow` | `fwsec_huge_bit_addr_returns_err` |
| `refexec::execute` (`raster_draw`) | FF_VERTICES (6 verts) then REC_DRAW with `vertex_count=3`, `start=0x1_0000`, 12-float scratch | `index out of bounds` (`start as u16` truncation) | `refexec_draw_huge_start_returns_corrupt_err` |
| `hdmi_audio_model::encode_eld` | One SAD with `max_channels=0`, `sad_count=1` | `attempt to subtract with overflow` (`sad.max_channels - 1` underflow) | `encode_eld_zero_channels_returns_err` |
| `ga10x_wpr_meta::align_up` / `clamp_heap_to_prescrubbed` | `align_up(u64::MAX, 1<<20)`; `clamp(u64::MAX, u64::MAX, u64::MAX)` | `attempt to add with overflow` (debug panic; release wrapped) — fixed with saturating arithmetic | `fuzz_ga10x_wpr_meta_oracle` |
| `ga10x_hs_falcon::load_hs_ucode` | `imem_va=0xffff_f000`, `phys=0x1000`, `code_offset=0` (also the `dmem_va` arm) | `attempt to subtract with overflow` on the DMA source computation — fixed with wrapping arithmetic (C semantics) | `fuzz_ga10x_hs_falcon_oracle`, `fuzz_ga10x_boot_oracle` |
| `video_falcon::NvencSessionTracker::open_session` | `total_opened=u64::MAX`, then `open_session()` | `attempt to add with overflow` (debug panic) — fixed with `wrapping_add` | `fuzz_video_falcon_oracle` |
| `gmmu_v1_model::encode_pte_v1` (Peer aperture) | Valid Peer PTE with `address` bit 36 set (pfn bit 24) | Logic bug (no panic): address-field mask `0x0fff_fff0` truncated bit 24 although the guard and decoder both use a 25-bit field; `decode(encode(x)) != x` — mask corrected to `0x1fff_fff0` | `fuzz_gmmu_v1_pte_and_pde_codecs` |

Any future decoder panic should be added the same way: first as an
`#[ignore = "known panic: ..."]` reproducer, then un-ignored with the fix.

One open known-panic reproducer remains (P-Muse-15, routed to the
`dma_sg_iommu_model` owner; not fixed here because model sources are
outside this ticket's ownership):

| Site | Minimal input | Failure | Test |
|---|---|---|---|
| `dma_sg_iommu_model::DmaMask::covers` | `DmaMask::default_pci().covers(0, 0)` | `attempt to subtract with overflow` at `dma_sg_iommu_model.rs:114` (`end == 0`, so `end - 1` underflows; release builds wrap to `u64::MAX`) | `dma_mask_covers_zero_zero_probe` (fixed by orchestrator; un-ignored) |

## Design notes

- Integration tests live in `tests/` directories, outside the
  `src/**/src` scan roots, so the panic-site baseline
  (`tools/panic_sites_baseline.json`) is unaffected by this suite.
- Seeds are fixed per test; changing a seed changes the corpus.
  Keep per-case work bounded (no unbounded loops over hostile
  lengths) so the workspace gate stays fast.
- This suite proves absence of panics on the sampled inputs only;
  it is not a proof for all inputs, and it makes no hardware or
  VM claims.

`src/nvidia/tests/fuzz_gsp_rpc_codecs.rs` — GSP-RPC codec paths with
no prior fuzz target: `pack_rpc_chunk_620` (declared-full-length
primary frames) and `pack_gmcapi_620` round-tripped through
`unpack_raw_620` plus manual header decodes, `pack_message_620`
refusals leaving the frame untouched, MCTP/NVDM header-helper and
doorbell-register oracles, `message_checksum` lane-XOR oracle,
`QueueRing` free/reserve/consume accounting (incl. hostile raw
pointers), `BootPhase` transition oracle, R620 `GSP_INIT` TLV
encoder field checks plus encode->decode differential,
`GspSystemInfo`/`GspStaticConfigInfo` round-trips (zero-field
normalization), packed-registry encode vs a manual decoder,
`pack_unlock_registry` byte-identical to the restated canonical
entry list for all 16 flag combinations, and
`ContinuationSplitter`/`ContinuationAssembler` round-trips with
refusal pins (wrong seq/function, tiny output, overshoot drop).
Registered in `tools/run_fuzz_suite.sh`.

`src/common/abi/tests/fuzz_rm_umd_wire.rs` — RM/UMD wire paths with
no prior fuzz target: `decode_get_active_reply` length dispatch
(16 B V16 vs 20 B V20, other lengths `WireError::Length`) against a
manual field oracle, `umd_submit::checksum_of` against an
independent FNV-1a oracle (incl. the one-step extension property),
`is_known_engine_type` / `is_known_format` / `is_known_bind_flags`
discriminant oracles, and NVDU/NVSA/NVSB/NVSC `build`+`verify`:
valid encodings verify, every single-bit flip fails verification,
and `verify()` agrees with the magic/version[/size]+FNV oracle on
random buffers. Registered in `tools/run_fuzz_suite.sh`.

`src/nvidia/tests/fuzz_display_codec_gaps.rs` — display-codec gaps:
`validate_edid` against a composition oracle (base parse +
extension-count presence + per-block `parse_extension`, incl.
checksum-block pinning and every truncation), `monitor_name` /
`preferred_dtd` first-match scans on direct structs and on planted
0xFC/DTD descriptors, `parse_receiver_caps` full DPCD oracle
(every rate code x lane-count byte), `LinkRate` scalar table and
`next_lower` walk, `StatusSample` constructor pins, the
`handle_hpd` truth table over all 256 IRQ vectors, and
`ShortAudioDesc::is_lpcm`. Registered in `tools/run_fuzz_suite.sh`.

`umd/nvdriver-umd/tests/fuzz_surface_scene.rs` — UMD surface/scene
paths with no prior fuzz target: `copy_rect` / `copy_rect_same`
(incl. overlap refusal) / `blt_stretch_nearest` / `blend_over`
against independent clip+convert oracles with full-buffer equality
(refusals write nothing; pitch padding and sentinel tails intact),
`blend_over` exact 8-bit and R10 oracles plus exact-regime F16 pins,
`refexec::execute_scene` clear-rect oracle, hostile/truncated
streams with texture/depth guards, determinism, and
`execute`/`execute_scene` wrapper equivalence, and
`shader_vm::run_cs` raw/structured UAV store-load chains, atomics,
`ISHL`, budget/`OP_SYNC`/flag refusals, and seeded random-stream
determinism. Registered in `tools/run_fuzz_suite.sh`.

`umd/nvdriver-umd/tests/fuzz_umd_logic_validators.rs` — UMD D3D11
logic validators with no prior fuzz target: `query_format`
totality (advertised set, mask known-bits, group bit pins),
`multisample_quality_levels` oracle derived from `query_format`,
counter/private-size invariants, `validate_resource` shape
refusals (`E_INVALIDARG` before format logic) vs capability
refusals (`DXGI_ERROR_UNSUPPORTED`) vs legal `S_OK` shapes over
seeded random descs, and `validate_create_resource_header` early
gates plus its documented max-size mapping. Registered in
`tools/run_fuzz_suite.sh`.

`src/nvidia/tests/fuzz_notifier_bind.rs` (Item 3) —
`notifier_bind_model::NotifierBinder` under seeded random
stage/publish/withdraw/release/tick streams (6 seeds x 600 ops,
bad PAs, failing maps, synthetic/display-only tick sources,
garbage records): invariants asserted after every op (published
VA implies mirrored nonzero epoch and never an unmapped VA;
staged/pending VAs never sampler-visible; refused sources never
read and never mutate readiness; unmaps never exceed maps) with
deterministic replay. Registered in `tools/run_fuzz_suite.sh`.

`src/nvidia/tests/fuzz_rebar_model.rs` — the pure read-only PCIe
Resizable BAR capability decoder (`gpu::rebar_model::decode_bar1_rebar`):
seeded random config buffers of every length `0..=0x420` plus 2048
random lengths, every truncation and sampled single-bit corruptions of a
valid two-entry capability, an exhaustive low-5-bit sweep with
`BAR_SIZE` control bit 13 set (spec OPEN Q1: always `Unknown`, never a
truncated valid size), and 2048 structured extended-capability chains
with hostile next-offset shapes (self-loop, backward, unaligned,
below-base) and random `NBARs`/`BAR_IDX`/`BAR_SIZE` dwords (incl. bit 13
set). Per case: no panic, deterministic replay, `Present` geometry
invariants (cap header re-reads `0x15`, entry dwords in-bounds, control
bit 13 clear, current code advertised, `current_bytes == 1 MiB << code`,
max >= current), and `Absent`/`Unknown` keep the supplied translated BAR1
size exactly. Registered in `tools/run_fuzz_suite.sh`.

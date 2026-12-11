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
  cargo test --release -p nv-win-abi --test fuzz_wire \
    -p nv-win-core --test fuzz_decoders --test fuzz_models && \
  cargo test --release --manifest-path umd/nvdriver-umd/Cargo.toml --test fuzz_cmdstream'
```

The suites also run as part of the normal workspace test gate
(`cargo test --workspace`, debug profile) and add well under a second
of runtime there. Fixed xorshift seeds, no external crates, no
`cargo-fuzz`/`libFuzzer` dependency: the same inputs run every time.
Never run with sudo; no hardware is involved.

## Coverage

`src/common/abi/tests/fuzz_wire.rs` — all 42 public `Wire` decoders
(`PciInfo`, `RmControl`, `RmAlloc`, `RmFree` and the 38 WDDM wire
types in `src/common/abi/src/wddm.rs`, including the macro-generated
one-dword/one-byte-state types). Per type: random buffers of every
length `0..=512`, boundary lengths `SIZE-1/SIZE/SIZE+1`,
round-trip stability (`decode(encode(decode(x))) == decode(x)`),
every single-bit corruption of a valid encoding, and random
multi-byte corruptions.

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
  `ga10x_r570::parse_msg_element`, `GspElfImage::parse` (four
  architectures, both cc modes);
- `gsp_sequencer::Command::decode` (random input plus every opcode
  arm) and `mmu::decode_pte` (all architectures, random bits/pages).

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

## Panics found and fixed

The first run found two public decoders that panicked on near-`usize::MAX`
offsets because they added the offset before bounds-checking. Both are fixed
(checked/saturating arithmetic returning the module's existing error) and their
reproducers now run as ordinary tests in `fuzz_decoders.rs`:

| Decoder | Minimal input | Former failure | Test |
|---|---|---|---|
| `dcb::parse_dcb4x` | 64-byte zero buffer, `dcb_offset = usize::MAX` | `attempt to add with overflow` | `dcb4x_huge_offset_returns_err` |
| `ga10x_fwsec::parse_fwsec` | 64-byte zero buffer, `bit_addr = usize::MAX` | `attempt to add with overflow` | `fwsec_huge_bit_addr_returns_err` |

Any future decoder panic should be added the same way: first as an
`#[ignore = "known panic: ..."]` reproducer, then un-ignored with the fix.

Still open (P-Muse-6, routed to the refexec owner, not fixed here):

| Decoder | Location | Minimal input | Failure |
|---|---|---|---|
| `refexec::execute` (`raster_draw`) | `umd/nvdriver-umd/src/refexec.rs:205` | FF_VERTICES (6 verts) then REC_DRAW with `vertex_count=3`, `start=0x1_0000`, 12-float scratch | `index out of bounds: the len is 12 but the index is 131072` — the guard compares `start as u16` (truncated to 0) but indexes with the full `start` |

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

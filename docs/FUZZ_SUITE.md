# Decoder Fuzz / Robustness Suite

Deterministic, offline fuzz-style robustness tests for the public
decoders in `nv-win-abi` and `nv-win-core` (evidence `[V]`). They feed
hostile input through public APIs only and assert that decoders return
errors instead of panicking — in kernel builds a panic is
`panic = "abort"`, i.e. a bugcheck.

## Running

```text
tools/run_fuzz_suite.sh
# equivalent to:
timeout 600 cargo test --release -p nv-win-abi --test fuzz_wire \
    -p nv-win-core --test fuzz_decoders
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

## Known panics (ignored reproducers)

Two public decoders panic on near-`usize::MAX` offsets because they
add the offset before bounds-checking (overflow checks on in both
debug and the workspace release profile). They are recorded as
`#[ignore]` tests with exact reproducers in `fuzz_decoders.rs` —
run them with `cargo test -p nv-win-core --test fuzz_decoders -- --ignored`
to confirm — and are routed to their owners rather than fixed here:

| Decoder | Location | Minimal input | Failure |
|---|---|---|---|
| `dcb::parse_dcb4x` | `src/nvidia/src/gpu/display/dcb.rs:68` | 64-byte zero buffer, `dcb_offset = usize::MAX` | `attempt to add with overflow` (`dcb_offset + 23`) |
| `ga10x_fwsec::parse_fwsec` | `src/nvidia/src/gpu/ga10x_fwsec.rs:160` | 64-byte zero buffer, `bit_addr = usize::MAX` | `attempt to add with overflow` (`bit_addr + 8`) |

Fixing either is a one-line `checked_add` returning the module's
existing error; un-ignore the corresponding test when done.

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

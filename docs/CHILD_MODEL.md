# Child-device discovery model (pure logic, no WDK FFI)

**[A]** Static analysis only. No VM execution, no hardware execution. This
doc describes `src/nvidia/src/gpu/display/child_model.rs` (plus
`child_model/tests.rs`), the pure heap-free extraction of the
monitor/child-device discovery contract behind
`DxgkDdiQueryChildRelations`, `DxgkDdiQueryChildStatus`,
`DxgkDdiQueryDeviceDescriptor`, and hotplug notification. The KMD keeps
every WDK struct, child-descriptor byte, NTSTATUS literal, and callback;
this module decides the ordered answers and notifications.

WDK public-doc page names cited (no numeric values copied; every numeric
WDK enum/status is UNVERIFIED and kept out of the plan encoding):
"Enumerating child devices of a display adapter",
"DXGK_CHILD_DESCRIPTOR", "DxgkDdiQueryChildStatus",
"DxgkDdiQueryDeviceDescriptor", "DxgkCbIndicateChildStatus",
"DxgkDdiDisplayDetectControl", "Monitor class function driver".
The descriptor-exhaustion NTSTATUS (`0xC0262507` vs `0xC01D0008`, REA
`docs/MONITOR_DISCOVERY_REA.md`) is explicitly UNVERIFIED and modeled only
as `ChildError::DescriptorExhausted`.

## State and answers

**[A]** One child per connector, UID `0x100 + index`, HPD awareness
AlwaysConnected (repo-measured policy). `answer_status` implements the
three-way distinction: never polled → `UnknownYet` (not a disconnect),
polled + present → `Connected`, polled + absent → `Disconnected`.
`query_descriptor` answers `(block_index, block_offset, copy_len)` for a
`(uid, offset, length)` read against the validated block count: reads past
the validated extent yield `DescriptorExhausted`, zero EDID yields
`NoEdid`, disconnected children yield `NotConnected`, zero length yields
`BadLength`. Partial tails are clamped, never over-copied. The KMD does the
byte copy; the model never touches bytes. **[A]**

**[A]** `plan_discovery` takes connector inputs (from DCB/RM connector data
plus validated EDID extent/tag via `edid.rs`) and the previous cache, and
emits the ordered op plan the KMD executes: `Enumerate`, per-child
`ChildDescriptor` + `AnswerStatus`, `CacheEdid`/`InvalidateCache` on
change, `SignalHotplug` exactly on transitions (legacy indicate-child
semantics), and `ReleaseModeSet` when a removal lands with an active mode
set. Re-running identical inputs emits answers but no duplicate signals.
EDID bytes are never parsed here — the caller derives `(blocks, tag)`
through `edid.rs` and the model only compares tags. **[A]**

## Tests

**[A]** Hand-built `[A]` vectors via the real `edid.rs` API: single
connected child (full op order + descriptor math + partial tail + no-EDID /
disconnected / zero-length paths), unknown-yet before first poll, 10-toggle
hotplug storm (first re-assert a no-op, then exactly one signal per
transition), EDID change while connected (invalidate + recache), removal
during an active mode set (invalidate + disconnect signal + release),
two-connectors-one-connected (count 2, split answers), and byte-identical
determinism via `encode_plan`. **[A]**

## Hotplug FSM + EDID generation (D6 extension)

**[A]** `child_model/hotplug.rs` (re-exported from `child_model`) extends
the AlwaysConnected baseline with a pure per-connector `HotplugFsm`
(`HpdSignal::{LevelLow, LevelHigh, ShortPulse}`,
`HotplugState::{Unknown, Connected, Disconnected, DebouncingConnect,
DebouncingDisconnect}`). Caller-tick debounce (zero refused fail-closed;
`HPD_DEFAULT_DEBOUNCE_TICKS` is model policy, not a silicon claim) keeps the
last stable answer during transient levels; a short pulse (IRQ_HPD-class)
never changes the stable connection and bumps the monotonic EDID generation
and refetch flag when connected. Non-monotonic timestamps and generation
u64 overflow fail closed with no state mutation. `EdidStamp` carries
`{generation, blocks, tag}`; `validate_edid_stamp` and `accept_edid` reject
stale generations (`StaleEdidGeneration`) so old sink bytes can never serve
a new connection, and `connector_input` maps the *stable* state + validated
stamp into the existing `ConnectorInput` for `plan_discovery`. The legacy
`plan_discovery`/`encode_plan` path is untouched; AlwaysConnected starts
connected and ignores hotplug signals so its plan bytes stay identical
(pinned by `always_connected_fsm_matches_legacy_plan_byte_for_byte`). **[A]/[V]**

## Not verified

- Numeric `DXGK_CHILD_DESCRIPTOR` bytes, child-type/HPD codes, ACPI IDs,
  and all NTSTATUS mappings are UNVERIFIED and excluded by design.
- The modern connector-change (`IndicateConnectorChange`/`QueryConnectionChange`)
  path is future work; the plan currently emits legacy hotplug signals.
- I2C/DDC transport, link training, and mode-set contents live in
  `dp_link_model.rs`, `edid.rs`/`mode_list.rs`, and `vidpn_model.rs`.
- Pixels on a monitor remain KMD + VM work. **[A]**

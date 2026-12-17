# MST topology + VCPI routing model (pure logic, no AUX I/O)

**[A]** Static analysis only. No VM execution, no hardware execution. This
doc describes `src/nvidia/src/gpu/display/mst_topology_model.rs` (plus
`mst_topology_model/tests.rs`): DP 1.2+ sideband message framing, the
deterministic VCPI timeslot allocator with PBN math, and the multi-monitor
head/SOR/endpoint routing planner. The KMD owns every AUX transaction; this
module builds bytes and decides allocations.

## Sideband framing

**[A]** Relative addresses pack nibbles big-endian, two per byte, behind a
nibble-count byte (max 7 model nibbles). Packets carry a 3-byte header
(SOM/EOM/sequence flags, body length, CRC-4) plus request code, body, and a
trailing CRC-8. Named requests: `LINK_ADDRESS`, `ENUM_PATH_RESOURCES`,
`ALLOCATE_PAYLOAD`, `QUERY_PAYLOAD`, `CLEAR_PAYLOAD_ID_TABLE`,
`CONNECTION_STATUS_NOTIFY`, `REMOTE_DPCD_READ/WRITE`, `POWER_UP/DOWN_PHY`;
message bodies cover port entries (number, MST/DDPS flags, GUID),
path-resource PBN pairs, allocate requests (port, VCPI, PBN), and
connect/disconnect notifications. The NOUVEAU reference tree has no MST
sideband code to cite, so every numeric request ID, header bit position,
and CRC polynomial is an explicit UNVERIFIED model choice — round-trip
tested here, never asserted as wire behavior. **[A]**

## VCPI allocator

**[A]** Payload Bandwidth Number per stream: `ceil(required_mbps * 64 /
link_payload)`, where link payload comes from `dp_link_model`
(`available_mbps` for the trained rate/lanes, scaled by 250/256 with FEC —
policy factor, UNVERIFIED). Slots 1..63 are first-fit allocated
contiguously per stream, freed by VCPI id with swap-remove density, and
holes are reused on the next allocate (compaction by reuse). Oversize PBN,
empty requests, table-full, and unknown-VCPI frees all fail closed with
`SlotsExhausted`/`TooManyStreams`/`UnknownVcpi`, never a panic. **[A]**

## Routing planner

**[A]** Up to 4 heads (`0..4`) map onto SST endpoints (empty RAD) and MST
RAD leaves. Invariants, all enforced before any slot is touched:
single-owner SOR (no two heads share one SOR), one VCPI allocation per
stream, no slot overlaps, RAD depth within the model bound, endpoint
present and known. Hot-unplug releases by omission: `release_endpoint`
frees every VCPI id on the removed endpoint/SOR branch so head, SOR, and
slots all return to the pool for the next plan. **[A]**

## Tests

**[A]** Hand-built `[A]` vectors: RAD round-trips plus over-long/truncated
rejection, framing round-trips with header- and body-CRC corruption,
all five message-body codecs, VCPI alloc/free/reuse, full-table and
stream-count exhaustion, PBN spot checks (1080p60 vs 4K60, FEC monotonic),
four-head SST routing with a no-overlap proof, two-stream MST routing with
SOR-conflict/head-count/endpoint errors, branch-unplug release and slot
reuse, and byte-identical determinism via `encode_plan`. **[A]**
Regression tests **[V]**: `encode_sb_port` writes the reserved byte 2 as 0
even into a garbage-filled buffer, and a failed `plan_routes` (later-request
SOR conflict or unknown endpoint) leaves the caller's `VcpiTable` exactly
unchanged — allocations are staged on a copy and committed only on success.

## Not verified

- Every wire numeric (request IDs, header bits, CRC polys, GUID width, RAD
  depth cap, PBN/FEC factors) is UNVERIFIED by design; re-verify against
  the VESA DP MST sections before any KMD use.
- NVIDIA GSP-RM MST control IDs/layouts are unknown to this model and must
  stay symbolic until REA'd; nothing here issues RM controls.
- LTTPR repeaters, DSC-compressed streams, MST audio, and eDP panels are
  out of scope.
- A lit multi-monitor desktop remains KMD + VM work. **[A]**

## Pinning table (WI-10 audit, Phase A)

**[A]** Audit-first status for every numeric request ID, header bit position,
CRC polynomial/seed, and RAD/PBN/VCPI layout constant in
`src/nvidia/src/gpu/display/mst_topology_model.rs`. All verdicts are
`UNVERIFIED-RETAIN-CORE-ONLY`: the permitted clean-room sources contain no
pinned public DP MST section text for these wire values and nouveau carries
no MST sideband code, so nothing here may reach a hardware-ready/attach
verdict pre-gate-5. The table is checked mechanically against the model's
`pub const` IDs and `SbRequest` variants (each exactly once below).

| Item | Value / layout (model choice) | Verdict | Basis / note |
|---|---|---|---|
| `MAX_RAD_NIBBLES` | 7 nibbles max RAD depth | `UNVERIFIED-RETAIN-CORE-ONLY` | model bound; no cited DP section |
| `MAX_SB_PORTS` | 8 ports per LINK_ADDRESS reply | `UNVERIFIED-RETAIN-CORE-ONLY` | model bound; no cited DP section |
| `MAX_VCPI_SLOTS` | 63 usable slots (slot 0 reserved, 64 total) | `UNVERIFIED-RETAIN-CORE-ONLY` | public concept only; no pinned section text |
| `MAX_VCPI_ALLOCS` | 8 tracked VCPI allocations | `UNVERIFIED-RETAIN-CORE-ONLY` | model bound; no cited DP section |
| `MAX_ROUTE_HEADS` | 4 routable heads | `UNVERIFIED-RETAIN-CORE-ONLY` | model bound; local 0..4 heads |
| `MAX_SB_BODY` | 64-byte sideband body cap | `UNVERIFIED-RETAIN-CORE-ONLY` | model cap; no cited DP section |
| `LINK_ADDRESS_PORT_STRIDE` | 11 bytes per port entry | `UNVERIFIED-RETAIN-CORE-ONLY` | model layout; no cited DP section |
| `SbRequest::LinkAddress` | request code `0x01` | `UNVERIFIED-RETAIN-CORE-ONLY` | symbolic model value; round-trip only |
| `SbRequest::EnumPathResources` | request code `0x02` | `UNVERIFIED-RETAIN-CORE-ONLY` | symbolic model value; round-trip only |
| `SbRequest::AllocatePayload` | request code `0x03` | `UNVERIFIED-RETAIN-CORE-ONLY` | symbolic model value; round-trip only |
| `SbRequest::QueryPayload` | request code `0x04` | `UNVERIFIED-RETAIN-CORE-ONLY` | symbolic model value; round-trip only |
| `SbRequest::ClearPayloadTable` | request code `0x05` | `UNVERIFIED-RETAIN-CORE-ONLY` | symbolic model value; round-trip only |
| `SbRequest::ConnStatusNotify` | request code `0x06` | `UNVERIFIED-RETAIN-CORE-ONLY` | symbolic model value; round-trip only |
| `SbRequest::RemoteDpcdRead` | request code `0x07` | `UNVERIFIED-RETAIN-CORE-ONLY` | symbolic model value; round-trip only |
| `SbRequest::RemoteDpcdWrite` | request code `0x08` | `UNVERIFIED-RETAIN-CORE-ONLY` | symbolic model value; round-trip only |
| `SbRequest::PowerUpPhy` | request code `0x09` | `UNVERIFIED-RETAIN-CORE-ONLY` | symbolic model value; round-trip only |
| `SbRequest::PowerDownPhy` | request code `0x0a` | `UNVERIFIED-RETAIN-CORE-ONLY` | symbolic model value; round-trip only |
| `SbRequest::from_code` | maps `0x01..=0x0a`, others `None` | `UNVERIFIED-RETAIN-CORE-ONLY` | inverse of symbolic model table |
| `SbPacket.byte0.SOMT` | bit 7 (`0x80`) SOM flag | `UNVERIFIED-RETAIN-CORE-ONLY` | model header layout |
| `SbPacket.byte0.EOMT` | bit 6 (`0x40`) EOM flag | `UNVERIFIED-RETAIN-CORE-ONLY` | model header layout |
| `SbPacket.byte0.SEQ` | bits 1:0 sequence (always 0 in single chunk) | `UNVERIFIED-RETAIN-CORE-ONLY` | model header layout |
| `SbPacket.byte1.body_len` | byte 1 = body length | `UNVERIFIED-RETAIN-CORE-ONLY` | model header layout |
| `SbPacket.byte2.crc4` | byte 2 low nibble = CRC4 over bytes 0..1 | `UNVERIFIED-RETAIN-CORE-ONLY` | model header layout |
| `SbPacket.byte3.request_code` | byte 3 = `SbRequest` code | `UNVERIFIED-RETAIN-CORE-ONLY` | model header layout |
| `SbPacket.crc8_fold` | trailing byte = CRC8 over request code + body | `UNVERIFIED-RETAIN-CORE-ONLY` | model trailer layout |
| `crc4_itu.poly_seed` | CRC-4/ITU poly `0x3`, init `0` over header | `UNVERIFIED-RETAIN-CORE-ONLY` | model choice; not spec-cited |
| `crc8_smbus.poly_seed` | CRC-8/SMBUS poly `0x07`, init `0` over body | `UNVERIFIED-RETAIN-CORE-ONLY` | model choice; not spec-cited |
| `Rad.packing` | `[nibble_count][packed nibbles]`, high nibble first | `UNVERIFIED-RETAIN-CORE-ONLY` | model choice; no cited DP section |
| `SbPort.flags.peer_mst_capable` | flag byte bit 1 (`0x02`) | `UNVERIFIED-RETAIN-CORE-ONLY` | model layout |
| `SbPort.flags.ddps` | flag byte bit 0 (`0x01`) | `UNVERIFIED-RETAIN-CORE-ONLY` | model layout |
| `SbPort.reserved_byte` | byte 2 always written 0 | `UNVERIFIED-RETAIN-CORE-ONLY` | model layout; regression-pinned |
| `SbPort.guid_truncated8` | GUID bytes 3..=10 (8-byte truncation) | `UNVERIFIED-RETAIN-CORE-ONLY` | model subset; full GUID unverified |
| `PathResources.layout` | 4 bytes: full_pbn u16 LE, avail_pbn u16 LE | `UNVERIFIED-RETAIN-CORE-ONLY` | model layout |
| `AllocatePayloadReq.layout` | 4 bytes: port u8, vcpi u8 (0 refused), pbn u16 LE | `UNVERIFIED-RETAIN-CORE-ONLY` | model layout |
| `ConnStatusNotify.layout` | 10 bytes: guid[8], port u8, flags u8 | `UNVERIFIED-RETAIN-CORE-ONLY` | model layout |
| `ConnStatusNotify.flags.connected` | flag byte bit 0 (`0x01`) | `UNVERIFIED-RETAIN-CORE-ONLY` | model layout |
| `ConnStatusNotify.flags.legacy` | flag byte bit 1 (`0x02`) | `UNVERIFIED-RETAIN-CORE-ONLY` | model layout |
| `stream_pbn.formula` | `ceil(required_mbps * 64 / link payload)`, min 1 | `UNVERIFIED-RETAIN-CORE-ONLY` | model PBN units; no cited section |
| `stream_pbn.fec_scale` | FEC availability `* 250 / 256` policy factor | `UNVERIFIED-RETAIN-CORE-ONLY` | policy factor; UNVERIFIED |
| `VcpiTable.used_layout` | bool slots array 0..=63, slot 0 reserved | `UNVERIFIED-RETAIN-CORE-ONLY` | model layout |
| `VcpiTable.next_vcpi` | 1-based next id, wraps to 1 skipping 0 | `UNVERIFIED-RETAIN-CORE-ONLY` | model choice |
| `VcpiTable.alloc_contiguous` | first-fit contiguous run in 1..=63 | `UNVERIFIED-RETAIN-CORE-ONLY` | model choice |
| `encode_plan.packing` | per route 4 LE u32: head, endpoint, sor, `(vcpi<<16)\|(slot_start<<8)\|slot_len` | `UNVERIFIED-RETAIN-CORE-ONLY` | determinism encoding only; never wire bytes |

### WI-10 guard

- **[A]** Kernel MST sideband transactions: **zero**. The only kernel
  references to `mst_topology_model` are the log-only single direct-stream
  RAD (`Rad::direct` + `encode_rad` + `crc4_itu`) inside
  `dxgk_ddi_query_child_relations`, pinned by
  `src/nvidia/tests/mst_audit_pins.rs`; no `pack_message`, VCPI allocator,
  or route planner is reachable from `kernel-wddm`.
- **[A]** SST-first invariant: single direct stream remains the only served
  topology; multi-stream relations / VCPI programming / branch power are
  BLOCKED-G5.
- **[A]** No item above may flow into a hardware-ready/attach verdict;
  `SPEC-DERIVED-CITED` requires a public DP spec section citation not
  present in the permitted clean-room sources today, so none is claimed.

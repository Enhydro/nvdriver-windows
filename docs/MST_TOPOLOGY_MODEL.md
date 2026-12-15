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

# Escape / user-reachable DDI security review

Static, read-only review of `53cb4966` (`docs: G5-7 design rulings …`).
Every claim below was verified by reading the cited code on that commit.
No VM, GPU, or hardware run was performed; all evidence is `[A]`
(static analysis of this repository's clean-room sources).

## Scope and trust model

Reviewed surfaces (all in `kernel-wddm/src` unless noted):

- `DxgkDdiEscape` (`dxgk.rs:6711`) and its pointer-bearing pre-handlers
  (GR/BUS/CLK get-info, generic `RM_CONTROL` bounce), plus the final
  `dispatch_escape` fall-through (`dxgk.rs:7072`).
- D3DKMTEscape private-data codecs in `src/common/abi`
  (`escape_params.rs`, `umd_submit.rs`, `user_range.rs`, `wddm.rs`).
- `SubmitCommand` / private-driver-data parsing and the pure validators
  (`kernel-wddm/src/dxgk/umd_private.rs`, `src/nvidia/src/gpu/umd_submit_valid.rs`).
- `CreateAllocation` / `OpenAllocation` private data (`dxgk.rs:4432`, `4806`).
- `QueryAdapterInfo` / caps (`dxgk.rs:3861` + `rmapi::{fill_*}`, `src/nvidia/src/rmapi/mod.rs`),
  `SetPowerComponentFState` slot, `SetPowerState`.
- The `\\.\NvAdminDevice` surface (`kernel-wddm/src/admin.rs`), because it is
  a direct user-mode entry to the same RM dispatch core.
- GSP-RM forwarding (`kernel-wddm/src/gsp_session.rs`, `rmapi::dispatch_nvl_escape_with_gsp`).

Trust boundary used throughout (standard WDDM): fields of the
dxgkrnl-owned DDI argument blocks are trusted to have been validated by
dxgkrnl (it probes/copies user buffers before calling the KMD). Fields
that are *embedded inside a copied buffer* and later interpreted by this
driver as pointers, counts, or sizes are **not** re-validated by dxgkrnl
and are treated here as attacker-controlled. The admin device has no
dxgkrnl mediation at all.

## Findings summary

| ID | Severity | Surface | One-line |
|---|---|---|---|
| F1 | HIGH | `DxgkDdiEscape` pointer-bearing handlers | Embedded user pointers dereferenced with raw `copy_nonoverlapping`; start-only range check, no probe/SEH/end check |
| F2 | HIGH | GSP-RM forwarding (all `RM_CONTROL` paths) | Denylist, not allowlist; user controls execute under the driver's internal GSP handles |
| F3 | HIGH | RM handle ownership (`RmServer`) | `h_client==0` bypass, requested-handle squatting, cross-client eviction on recycle |
| F4 | HIGH | `CreateAllocation`/`OpenAllocation` size math | `(raw + 0xfff)` overflow panics → bugcheck; model layer has no size cap |
| F5 | MED | `QueryAdapterInfo(QuerySegment4)` | Caller-supplied descriptor pointer/stride used as a raw kernel write target with no validation |
| F6 | MED | `QueryAdapterInfo` output fills | Several fills never zero the output buffer (uninitialised remainder) |
| F7 | HIGH | `\\.\NvAdminDevice` | Plain `IoCreateDevice`, no SD/privilege check; any opener reaches RM control + klog read/clear |
| F8 | MED | Escape/admin → GSP RPC | 500 ms busy-poll executed under DISPATCH_LEVEL spinlocks on user request |
| F9 | MED | `CreateAllocation` loop | Unbounded `num_allocations` loop; no unwind of wrappers/state on mid-loop failure |
| F10 | LOW | `SetPowerComponentFState` / `SetPowerState` | No handler registered (verified-safe/absent); power-state values validated in the model |
| F11 | LOW | Assorted validator/offset inconsistencies | Dormant gaps: unchecked NVSA size, NVDU not checked in `CreateDevice`, NVSA not checked in `OpenAllocation`, admin GR reply offsets, unchecked `need` add on one path |
| F12 | LOW | `WddmState::create_allocation` | Table-full returns `Ok` with a phantom, unstored handle |

## F1 (HIGH) — `DxgkDdiEscape` dereferences embedded user pointers without probe/SEH/end-check

**Where.** `kernel-wddm/src/dxgk.rs`:

- GR get-info: start-only check `:6837`, raw copies `:6826`, `:6846`, `:6851`.
- BUS get-info: `:6888`, `:6913-6917`, `:6948-6952` (check `:6900`).
- CLK get-info: per-entry `wrapping_add` `:6966`, raw copies `:6969`, `:6981` (check `:6963`).
- Generic `RM_CONTROL` (`0x0500_0024`) bounce: check `:7001-7003`
  (`psize <= 65536` and start-in-range only), raw copies `:7021-7025`, `:7051-7055`.

Every check is of the form
`ptr >= 0x10000 && ptr < 0x0000_7fff_ffff_0000` applied to the *start*
address only. There is no end-of-range check
(`ptr + len <= USER_VA_MAX`, cf. the checked-add predicate
`nv_win_abi::user_range::is_valid_user_range`, `user_range.rs:13-21`),
no `ProbeForRead`/`ProbeForWrite`, no SEH, and no `MmCopyVirtualMemory`.
The safe wrappers exist and are used by the admin path
(`kernel-wddm/src/nt.rs:537-599` `copy_from_user`/`copy_to_user`, used at
`admin.rs:239,280,283,316,438,457-495`); the dxgk escape path does not use them.

**Counterexamples** (all reachable from any caller that can issue a
`D3DKMTEscape` with the NVL signature, `dxgk.rs:6802/6864/6993`):

1. Unmapped start: GR escape, `eid=0x0500_0024`, `cmd=0x2080_1201`,
   `psize=16`, params header `{count=1, uptr=0x0001_0000}`. `0x10000`
   passes the check; `copy_nonoverlapping` at `:6846` faults on an
   uncommitted user page at PASSIVE_LEVEL with no SEH → bugcheck.
2. Ceiling-crossing: `count=64`, `uptr=0x0000_7fff_fffe_ff00`.
   Bytes = 512, end = `0x0000_7fff_ffff_0100`, i.e. 0x100 past the
   `0x0000_7fff_ffff_0000` ceiling the check purports to enforce.
3. CLK: `uptr=0x0000_7fff_fffe_ff00`, `count=32`; entry 31 is computed
   with `wrapping_add` (`:6966`) and copied at `:6969/:6981` after
   earlier entries already wrote through `uptr`.
4. Generic bounce: `params_uptr=0x0000_7fff_fffe_f000`, `psize=0x10000`
   passes `:7001-7003`; copy at `:7021-7025` crosses the ceiling.

**Fix.** Replace every raw copy with `nt::copy_from_user` /
`copy_to_user` (which validate the full range with `checked_add` and
copy via `MmCopyVirtualMemory`, fault-safe), exactly as `admin.rs` does;
delete the `wrapping_add` in the CLK loop in favour of
`checked_add` per entry; apply the same full-range validation in the
pure parsers (`escape_params::pointer_list`, `escape_params.rs:127-134`,
currently checks only `ptr != 0`).

**Test.** `src/common/abi/tests/escape_security.rs::f1_…` (`#[ignore]`, F1):
the pointer-list parsers must reject ceiling-crossing `(count, ptr)`
pairs. Fails today (parsers return `Some`). The dxgk inline copies still
require the kernel-side switch to `copy_*_user` described above —
the parser test pins the shared contract, not the kernel copy sites.

## F2 (HIGH) — GSP-RM passthrough is a denylist with internal-handle substitution

**Where.**

- `src/nvidia/src/gpu/gsp_pointer_controls.rs:156-158`:
  `forwards_flat(abi, cmd) = !holds_user_pointer(abi, cmd)` — i.e.
  *every* command not in the two NvP64 tables (~69 IDs) and
  `POINTER_CONTROLS` (13 IDs) is forwardable, including unknown and
  mutating commands. There is no allowlist anywhere on this path.
- `kernel-wddm/src/gsp_session.rs:2477-2482` (`dispatch_escape`):
  any `RM_CONTROL_INLINE` escape whose cmd is "flat" is forwarded
  before any client/object validation.
- `kernel-wddm/src/gsp_session.rs:2168-2186`
  (`forward_rm_control_live`): the caller's `(h_client, h_object)` are
  discarded and replaced with the driver's own
  `static_info.internal_client` / `internal_device` /
  `internal_subdevice` handles.
- `kernel-wddm/src/admin.rs:366-377`: same forwarding from the admin
  device, gated only by cmd family `0x0080`/`0x2080` and `forwards_flat`.
- `src/nvidia/src/rmapi/mod.rs:2099-2105`
  (`dispatch_nvl_escape_with_gsp`): forwards when the local handler did
  not answer `OK` — including when it answered `INVALID_CLIENT`.
- Same function, `:2080-2121`: `RM_ALLOC_INLINE`, `RM_FREE`,
  `RM_MAP_MEMORY_DMA`, `RM_UNMAP_MEMORY_DMA` payloads are forwarded to
  GSP-RM verbatim (user-supplied handles/classes), with no allowlist.

**Counterexample.** `RM_CONTROL_INLINE` escape with `h_client=0`,
`h_object=0`, `cmd=0x2080_e0af` (`NV2080_CTRL_CMD_PERF_LIMITS_SET_STATUS`,
a mutating control; locally it is a no-op accept at
`controls.rs:1223-1230` with the comment "forwarded to GSP-RM on
Turing+"). `0x2080_e0af` is in neither denylist, so `forwards_flat`
is true and the control executes on live GSP-RM as the internal
client. `0x2080_1208` (`GR_SET_CTXSW_ZCULL_MODE`, `controls.rs:1178`)
and any unknown `0x2080_xxxx` cmd behave the same. Via
`dispatch_nvl_escape_with_gsp`, an `RM_FREE` escape naming the
internal client/object handles frees them on GSP-RM (handles are the
driver's pre-allocated shadow handles, not per-caller).

**Fix.** Replace the denylist with an explicit allowlist of read-only,
flat commands that may be forwarded; require a validated caller
`(h_client, h_object)` (see F3) and translate to per-client shadow
handles — never the internal handles — for user-originated escapes;
default-deny `RM_ALLOC_INLINE`/`RM_FREE`/`MAP_MEMORY_DMA` forwarding
unless the translated handles are provably the caller's own.

**Test.** `src/nvidia/tests/escape_security.rs::f2_…` (`#[ignore]`, F2):
`forwards_flat` must be false for `0x2080_e0af`, `0x2080_1208`, and an
unknown `0x2080_ffff`. Fails today (all true).

## F3 (HIGH) — RM ownership checks are bypassable in `RmServer`

**Where** (`src/nvidia/src/rmapi/mod.rs`, one server shared by all
callers/processes — no per-process binding exists anywhere in the
escape/admin paths):

- (a) `dispatch_control_params`, `:708-713`: both ownership checks are
  gated on `h_client != 0`. With `h_client=0` any caller reaches
  `dispatch_rm_control_with_gpu_id` with any `h_object`. (`has_client`
  itself correctly rejects 0, `:268-270`; the gate defeats it.)
- (b) `alloc_root`, `:286-293`: a caller-supplied nonzero `requested`
  handle is installed with **no duplicate check**. Two clients can
  hold the identical handle value; either can then free/control the
  other's objects (`free_object` `:354`, `dup_object` `:386` check
  only handle equality).
- (c) Capacity recycle evicts *other* clients: `alloc_object`
  `:326-333` frees the oldest other client's objects and client slot
  when the 1024-entry object table is full; `alloc_root` `:276-280`
  recycles slot 0 (oldest client) when the 128-entry client table is
  full. An attacker client can therefore evict a victim client by
  filling the tables. (Existing test
  `client_and_object_slots_recycle_at_capacity_without_panicking`,
  `:2291-2311`, pins the recycle behaviour as intended availability
  logic — in a shared server it is a cross-client integrity issue.)

**Counterexamples.** (a) `RmServer::new()` (no clients);
`dispatch_control_params(None, 0, 0xDEAD_BEEF, 0x2080_e0af, &mut [0;4])`
returns `OK` today instead of `INVALID_CLIENT`.
(b) Two `RM_ALLOC_INLINE` escapes (class `NV01_ROOT_CLIENT`) with
`h_new=0xC1D0_0001`: both succeed; the second caller then issues
`RM_FREE h_root=0xC1D0_0001` and destroys the first client's objects.
(c) Victim allocates a root client; attacker (own client) allocates
1024 objects; attacker's next alloc evicts the victim client slot.

**Fix.** Remove the `h_client != 0` gates (require `has_client`
unconditionally; if specific stock controls legitimately arrive with
`h_client=0`, allowlist those cmd IDs explicitly). Reject duplicate
handles in `alloc_root`; bind `(h_client, h_object)` ownership to the
calling process/context (or at minimum make handles unguessable
per-client secrets and never caller-selected). Recycle only the
caller's own leaked entries (or the globally oldest *inactive*
client after a lease), never an arbitrary other live client.

**Tests.** `src/nvidia/tests/escape_security.rs::f3a_…` (h_client=0),
`f3b_…` (duplicate root handle), `f3c_…` (victim eviction) — all
`#[ignore]`, F3. Each fails today.

## F4 (HIGH) — allocation page-rounding overflow panics (bugcheck) from user private data

**Where.** `kernel-wddm/src/dxgk.rs`:

- `CreateAllocation`, `:4529-4531`: `alloc_size = (raw_sz + 0xfff) & !0xfff`
  where `raw_sz` is `u64_at(pdata, 0x116)` (`sz_hi`) or
  `u64_at(pdata, 0xce)` (`sz_lo`) from UMD private driver data
  (`private_driver_data_size >= 0x120`, NVL magic, `:4491-4500`).
- `OpenAllocation`, `:4858-4862`: same expression on the same fields.
- `CreateAllocation` foreign path, `:4572`: `(info.size as u64) + 0xfff`
  (dxgkrnl-supplied size; less directly user-controlled).

The kernel is built `--release` (`tools/build_sys.ps1:23`) with
`overflow-checks = true` (`kernel-wddm/Cargo.toml:26`), and the panic
handler is `KeBugCheckEx` (`kernel-wddm/src/lib.rs:38-43`). A wrapping
`+ 0xfff` therefore bugchecks; with checks off it would wrap to a
small undersized allocation. (The std-allocation expression at
`:4488` multiplies two `u32`s into `u64` and cannot overflow; the
WARP path at `:4580-4581` caps at 1 GiB first. The saturating
precedent already exists at `:5120`.)

Downstream, the model layer imposes no cap either:
`WddmState::create_allocation` (`src/nvidia/src/wddm_state.rs:305-342`)
accepts any `desc.size` (saturating-align at `:320-321`) with no VRAM
budget check.

**Counterexample.** `CreateAllocation` with one allocation,
`private_driver_data_size=0x120`, NVL magic at `+0x00`, and
`sz_hi = 0xFFFF_FFFF_FFFF_F001` at `+0x116`: `(raw_sz + 0xfff)`
overflows → panic → bugcheck before any validation. Same bytes via
`OpenAllocation` (`+0xce`/`+0x116` selection at `:4851-4857`).

**Fix.** `raw_sz.checked_add(0xfff)` (reject or clamp to a documented
max allocation size), mirroring `:5120`; add a size-vs-segment cap in
`WddmState::create_allocation`.

**Test.** `src/nvidia/tests/escape_security.rs::f4_…` (`#[ignore]`, F4):
`create_allocation` with `size = 1<<62` must return `Err`. Fails
today (returns `Ok`). The kernel-side panic itself is pinned by the
kernel-cfg ignored test `f4_kernel_…` in `dxgk.rs` (type-check only —
see "Tests" note below).

**Fix landed [A][V].** Size math moved into the pure core:
`page_round_up_checked` (`src/nvidia/src/wddm_state.rs`) uses
`checked_add(0xfff)`, returns `NvStatus::INVALID_ARGUMENT` on overflow,
and rejects any rounded size above `MAX_WDDM_ALLOCATION_SIZE` (30 GiB).
`WddmState::create_allocation` now uses checked align-up with the same
cap, replacing the former saturating form. The kernel seat
(`kernel-wddm/src/dxgk.rs`, `CreateAllocation` and `OpenAllocation`)
calls the checked helper at every rounding site, so the `+ 0xfff`
panic path is gone. WDK basis (public Microsoft Learn, cited in the
code comment, not re-fetched in this lane): `DXGK_SEGMENTDESCRIPTOR`
`Size`/`CommitLimit` bound what any reported segment can commit, and
`DXGKDDI_CREATEALLOCATION` documents `STATUS_INVALID_PARAMETER` for
arguments that prevent completion.
Residuals: the 30 GiB cap also denies host-backed `ExistingSysMem`
allocations above 30 GiB (conservative, not WDK-mandated); the cap is
not a measured VRAM budget. Host tests (`escape_security.rs`, F4 cases
un-ignored) pin the model half; the kernel panic site is type-checked
only (`kernel-wddm` host check), not executed in a VM. No VM or
hardware run `[ ]`.

## F5 (MED) — `QuerySegment4` writes through an unvalidated caller pointer

**Where.** `kernel-wddm/src/dxgk.rs:3969-4009`: `desc_ptr` is read from
the output buffer at `+0x08` and `stride` from `+0x20` (both
caller-provided, per the comment at `:3969`), then two segment
descriptors are written via
`from_raw_parts_mut(desc_ptr, stride)` and
`from_raw_parts_mut(desc_ptr.add(stride), stride)` (`:3993`, `:4001-4003`).
Only `stride >= 0x58` is checked (`:3991`): no upper bound on stride,
no `checked_add` on `desc_ptr + stride`, no check that `desc_ptr`
lies inside the output allocation.

**Counterexample (at the KMD boundary).** `QuerySegment4`,
`output_data_size=0x28`, output bytes `+0x08 = 0xFFFF_FFFF_FFFF_F000`
(or any unmapped/kernel address), `+0x20 = 0x58`:
`fill_segment_descriptor4` writes the descriptor at that address.
With `stride = u64::MAX-0x1000`, `desc_ptr.add(stride)` is UB
overflow. Caveat: exploitability from user mode depends on the
dxgkrnl contract for the `+0x08` field (dxgkrnl is expected to set it
to its own descriptor array); **this driver performs no validation of
its own**, so any path by which the field is caller-influenced is an
arbitrary kernel write of known descriptor contents. Severity is MED
pending confirmation of that contract; the missing checks are
unconditional in our code.

**Fix.** Validate `desc_ptr` is inside `[out, out + output_data_size)`
(or equals the dxgkrnl-provided array base by contract), require
`0x58 <= stride` and `desc_ptr + 2*stride` within the allocation using
checked arithmetic; otherwise return `INVALID_PARAMETER` without
writing descriptors.

**Test.** Kernel-cfg ignored test `f5_kernel_…` in `dxgk.rs`
(type-check only; no host-runnable harness exists for the KMD — see
note below).

## F6 (MED) — several `QueryAdapterInfo` fills never zero the output buffer

**Where** (`src/nvidia/src/rmapi/mod.rs`):

- `fill_gpu_mmu_caps` (`:1773-1790`): encodes only `QueryGpuMmuCaps::SIZE`
  (0x18) bytes; any tail beyond that is left untouched. No `fill(0)`.
- `fill_query_segment4_header` (`:1915-1933`): writes only `+0x00`,
  `+0x10`, `+0x14`, `+0x18`, `+0x20`; holes at `+0x04..0x08` and
  `+0x1c..0x20` retain prior contents. (The `+0x08` pointer field is
  intentionally preserved for dxgkrnl — see F5.)
- `fill_umdriver_private_vram` non-compact path (`:1442-1767`): writes
  fields across the 0xCDF8/0xC115 buffers with **no `fill(0)`** —
  unlike the compact branch (`:1393`, `out.fill(0)`). The code relies
  on the comment at `:1444` that dxgkrnl passes a zeroed buffer.
- Kernel branches that write only 4 bytes and return SUCCESS with the
  remainder untouched: `NumPowerComponents` (`dxgk.rs:3949`),
  `DisplayDriverCapsExt` (`dxgk.rs:4087`), `WddmDeviceCaps`
  (`dxgk.rs:4283`).

Other fills in the same file do zero first (`fill_driver_caps_baseline`
`:1866`, `fill_page_table_level_desc` `:1802`, `fill_node_metadata`
`:1834`, `fill_segment_descriptor4` `:1947`), so the inconsistency is
pinpointed, not systemic. Impact: if dxgkrnl's output buffer is a
recycled kernel allocation, the untouched remainder is copied back to
the user-mode caller (information disclosure); if it is the caller's
own buffer, reserved fields are nondeterministically caller-valued
(correctness). The driver must not depend on dxgkrnl zeroing.

**Fix.** `out.fill(0)` at the top of each fill (preserving the
documented preserved fields in the segment header, computed before
zeroing), and in the three 4-byte kernel branches.

**Tests.** `src/nvidia/tests/escape_security.rs::f6_…` (`#[ignore]`, F6):
pre-fill buffers with `0xAA`, call each fill, assert untouched regions
are zero. Fails today for `fill_gpu_mmu_caps`, `fill_query_segment4_header`,
and `fill_umdriver_private_vram`.

## F7 (HIGH) — `\\.\NvAdminDevice` has no driver-imposed access control

**Where** (`kernel-wddm/src/admin.rs`):

- Devices are created with plain `IoCreateDevice` (`:758-766`,
  `:778-786`; signature at `nt.rs:397-405` has no security-descriptor
  parameter), `exclusive=0`. The constant is named
  `FILE_DEVICE_SECURE_OPEN` and its comment (`:31`) cites stock
  `nvlddmkm.sys` passing it to `IoCreateDeviceSecure` — this driver
  never calls `IoCreateDeviceSecure` and passes no SDDL.
- `IRP_MJ_CREATE`/`IRP_MJ_CLOSE` complete `SUCCESS` unconditionally
  (`:675`); a search of `kernel-wddm/src` finds no privilege/SID/access
  check anywhere in the dispatch.
- Any opener can therefore issue `IOCTL_NV_ADMIN_ESCAPE` (RM control /
  alloc / free escapes, §F2-F3) and the klog ioctls: `READ_KLOG`
  (`:545-555`) copies the kernel log ring to the caller
  (`klog.rs:150-171`; records include raw pointers, e.g. `Seg4Arg`
  `desc_ptr` at `dxgk.rs:3972`), and `CLEAR_KLOG` (`:540-544`) erases it.

**Counterexample.** Unprivileged `CreateFileW("\\\\.\\NvAdminDevice")`
followed by `DeviceIoControl(IOCTL_NV_ADMIN_READ_KLOG)` (log
disclosure), `CLEAR_KLOG` (audit-log destruction), or an
`IOCTL_NV_ADMIN_ESCAPE` NVOS54 buffer (RM_CONTROL dispatch,
`admin.rs:198-512`).

Caveat: the OS default security descriptor for a plain
`IoCreateDevice` object still applies at open time; the finding is
that *this driver* imposes none (no secure-device SDDL restricting to
SYSTEM/admin), unlike the stock pattern its own comment cites.

**Fix.** Create the device with `IoCreateDeviceSecure` and an
admin-only SDDL; additionally gate `READ_KLOG`/`CLEAR_KLOG` and the
escape ioctl behind a privilege check in the CREATE dispatch.

**Test.** Kernel-cfg ignored test `f7_kernel_…` in `dxgk.rs`
(type-check only — IRP dispatch is not host-linkable; see note below).

## F8 (MED) — user-triggerable 500 ms busy-poll under DISPATCH_LEVEL spinlocks

**Where.** Escape/admin dispatch acquires `state_lock` raised to DPC
(`dxgk.rs:7073`, `:7030`; `admin.rs:342`, `:588`) and then calls GSP
forwarding, whose receive loop busy-polls hardware for up to 500 ms
(`gsp_session.rs:2085-2162`, deadline `saturating_add(500_000)`;
`recv_msg_620` polls at `:424-433`). The spinlock is held for the
whole poll. Any escape/admin caller that reaches a flat control
(F2) can thus pin a CPU at DISPATCH_LEVEL for ~0.5 s per call and
block every other escape/admin/DPC contender on `state_lock`;
repeated calls are a machine-wide stall (and a DPC-watchdog risk).

**Fix.** Perform the copy/marshal at PASSIVE_LEVEL (as the admin
bounce already does for user copies), drop `state_lock` around the
RPC wait (re-validate under lock after), or hand the RPC to a worker;
at minimum do not busy-poll under a spinlock.

**Test.** Kernel-cfg ignored test `f8_kernel_…` (type-check only).

## F9 (MED) — `CreateAllocation`: unbounded count loop, no failure unwind

**Where.** `dxgk.rs:4446-4451` builds a slice of
`num_allocations` entries with no cap; the loop (`:4454`) allocates a
state entry (`:4619`) and a pool wrapper (`:4637`) per iteration.
Both failure exits — model error (`:4630`) and pool-null (`:4644-4646`)
— return immediately **without unwinding** wrappers/state entries
created for earlier iterations of the same call (whether dxgkrnl
destroys them on failure is a contract point this handler does not
establish). A large `num_allocations` also loops unboundedly at
PASSIVE_LEVEL (the model table-full case returns phantom `Ok`
handles, F12, so the loop does not even stop at capacity).

**Fix.** Cap `num_allocations` (documented bound, e.g. 1024); on any
mid-loop failure, destroy the entries/wrappers created by this call
before returning the error.

**Test.** `src/nvidia/tests/escape_security.rs::f9_…` (`#[ignore]`, F9)
pins the model-layer half (table-full must error, see F12); the kernel
loop cap/unwind is covered by kernel-cfg ignored test `f9_kernel_…`.

**Fix landed [A][V].** `validate_create_allocation_count`
(`src/nvidia/src/wddm_state.rs`) rejects `NumAllocations == 0` with
`INVALID_ARGUMENT` and any count above `MAX_WDDM_CREATE_ALLOCATION_COUNT`
(= this driver's 1024-entry table) with `INSUFFICIENT_RESOURCES`; the
kernel seat validates before forming the info slice. The model now
refuses a full table instead of returning a phantom handle (F12), and
`SubmitValidator::unregister_alloc` (`umd_submit_valid.rs`) lets the seat
undo each registration. `unwind_create_allocation` (`dxgk.rs`, PASSIVE_LEVEL [D])
destroys the wrappers and state entries created earlier in the same call
on every mid-loop failure exit. WDK basis (public Microsoft Learn, cited in
code comments, not re-fetched in this lane): `DXGKARG_CREATEALLOCATION.NumAllocations`
is the element count of `pAllocationInfo`, and Learn publishes no numeric
maximum, so the bound is this driver's own table capacity, not a WDK limit.
Residuals: whether dxgkrnl itself destroys allocations after a failed
`CreateAllocation` is still not established by this handler, so the unwind
is local-only and could double-free if that contract differs. The
`tools/irql_baseline.json` shrink (create/open allocation IRQL docs) is `[A]`.
Host tests cover the model half (count bound, table-full error); the
kernel loop and unwind are type-checked only, with no VM or hardware run `[ ]`.

## F10 (LOW, verified) — `SetPowerComponentFState` absent; `SetPowerState` validated

- Slot `+0x238` is `_reserved_238: Pvoid` (`dxgk.rs:1038-1039`) and the
  registration table (`dxgk.rs:1389-1480`, verified by search) never
  assigns a `SetPowerComponentFState` handler. There is no code path
  for this DDI to review; dxgkrnl will not call a null slot it was not
  given. (If runtime power components are ever enabled, this slot
  needs a handler with F-component index bounds checks.)
- `DxgkDdiSetPowerState` (`dxgk.rs:3667-3715`) passes
  `device_power_state` to `present_gate::note_power` (safe match,
  default `None`, `present_gate.rs:275-280`) and to
  `WddmState::set_power_state`, which rejects values outside `1..=4`
  (`wddm_state.rs:466-473`). No finding.

## F11 (LOW) — assorted dormant gaps

- `validate_alloc` (`umd_submit_valid.rs:203-205`) checks `size_bytes != 0`
  only — no upper bound vs caps/VRAM. Currently dormant in the kernel:
  `CreateAllocation` ignores the NVSA `size_bytes` entirely
  (`umd_alloc_ok` only registers the handle, `dxgk.rs:4700-4704`; the
  allocated size comes from the NVDA/std/foreign paths).
- `validate_submit` (`umd_submit_valid.rs:247-252`) checks
  `cmd_gpu_va` alignment/nonzero but not `cmd_gpu_va + cmd_len`
  overflow/range. Dormant: `SubmitCommand` validates the NVSB envelope
  then ignores `cmd_gpu_va/cmd_len/fence_value` from it, using the DDI
  arg's `submission_fence_id` instead (`dxgk.rs:6290-6356`) — the
  validator's monotonic-fence state and the executed fence can diverge.
- NVDU envelopes are validated in `CreateContext` (`dxgk.rs:5891`) but
  not in `CreateDevice` (`dxgk.rs:4369-4408`); NVSA envelopes are not
  validated at all in `OpenAllocation` (`dxgk.rs:4806-4869` — no
  `inspect_alloc_private` call), which also exposes the F4 arithmetic.
- Admin GR-info reply writes the RmControl reply and status at wrong
  offsets (`admin.rs:294-296`: `buf[NVL_ESC_HEADER_BYTES..…]` / `buf[0x2c..]`
  instead of the `payload_off` / `NvAdminIoctlHeader::SIZE + 0x2c` used
  by every sibling return) and returns `hdr.size` instead of `total`.
  Correctness/integrity of the caller's own buffer only.
- `dispatch_nvl_escape_with_gsp` computes
  `let need = RmControlInlineHeader::SIZE + ch.params_size as usize`
  (`rmapi/mod.rs:2100`) with plain `+` (safe on x64 usize, unlike the
  checked add at `gsp_session.rs:2474`). Inconsistent, not exploitable.
- `umd_private::copy_prefix` (`umd_private.rs:99-118`) raw-copies from
  a dxgkrnl-supplied `(ptr, len)`; correct under the trust model in the
  preamble, listed here because it is the one raw-copy helper that
  could be reused with a user `(ptr, len)`.

## F12 (LOW) — `WddmState::create_allocation` returns phantom handles at capacity

`src/nvidia/src/wddm_state.rs:338-341`: if no slot is free the entry
is silently not stored, yet `Ok(entry)` (with a fresh handle) is
returned. Callers (the `CreateAllocation` loop, F9) then wrap and
publish a handle `describe_allocation` cannot find. Fix: return
`Err(INSUFFICIENT_RESOURCES)` when no slot is free (as
`create_context` does at `:379-381`).

## Verified-safe surfaces (no finding)

- WARP `MSCB_Escape` shapes (`warp_mscb_escape`, `dxgk.rs:6678-6709`):
  exact-length matches before every field write; foreign escapes
  otherwise return `NOT_SUPPORTED` without touching RM state.
- Pure NVL escape dispatch: `total_size` vs buffer checked before
  slicing (`rmapi/mod.rs:1102-1107`); `handle_control_inline` uses
  `checked_add` + length gate (`:728-734`).
- `parse_nvos54_request` (`escape_params.rs:92-116`): checked total,
  minimum-length and signature gates; admin bounce copies use the
  fault-safe wrappers (F1 contrast).
- UMD envelope validators: `checked_mul` count math
  (`umd_private.rs:209-226,298-315`), patch-range checked add
  (`umd_submit_valid.rs:305-310`), monotonic fence, handle ownership
  table with fail-closed overflow (`:121-146`).
- `SubmitCommandVirtual` GPFIFO extraction loop is bounded by the
  actual private-data length and a 64-entry cap (`dxgk.rs:6411-6422`),
  and `read_d3d_gpfifo` caps the GPU-VA read count at the 256-entry
  scratch (`hw_exec.rs:2624`).
- `fill_driver_caps_baseline`, `fill_page_table_level_desc`,
  `fill_node_metadata`, `fill_segment_descriptor4` zero-fill first.

## Fuzz-target coverage

Deterministic seed fuzzers present (host workspace crates only;
`kernel-wddm` is excluded from the workspace and has no harness):

| Surface | Fuzz target | Notes |
|---|---|---|
| `escape_params` parsers, `user_range` | **yes** | `src/common/abi/tests/escape_diff.rs:738,717` |
| UMD submit validators (`validate_*_bytes`) | **yes** | `src/nvidia/tests/fuzz_coverage_closers.rs:510` |
| `dispatch_escape` / `dispatch_nvl_escape` (random bytes) | **yes (shallow)** | `src/nvidia/tests/fuzz_decoders.rs:132` — random `size` field usually rejects at the length gate before deep dispatch |
| `gsp_pointer_controls` predicates | **yes** | `src/nvidia/tests/fuzz_models.rs:6134` |
| `fill_gr_info_entries` | **yes** | `src/nvidia/tests/fuzz_decoders.rs:835` |
| `DxgkDdiEscape` pointer-bearing branches (F1) | **NO** | kernel-inline; pure parsers are fuzzed, the kernel copies are not reachable from any host target |
| Admin device dispatch (`admin.rs`, F7/F8, GR-offset bug F11) | **NO** | kernel-only, `MmCopyVirtualMemory` paths |
| `QueryAdapterInfo` `fill_*` (F6) | **NO** | unit tests exist; no random-input target (verified by search of `src/nvidia/tests`) |
| `CreateAllocation`/`OpenAllocation` private-data math (F4/F9) | **NO** | kernel-inline arithmetic |
| `dispatch_control_params` ownership (F3) | **NO (direct)** | only shallow random-buffer coverage via `dispatch_escape` |
| `QuerySegment4` descriptor write (F5) | **NO** | kernel-inline raw pointer |
| `SubmitCommandVirtual` NVDA/GPFIFO parse | **NO** | kernel-inline |
| `SetPowerComponentFState` | n/a | no handler exists (F10) |

## Tests added with this review

One commit adds ignored regression tests named by finding ID. Pure-crate
tests are host-runnable and **fail today** (verified by running them
with `--ignored` before committing):

- F1: `src/common/abi/tests/escape_security.rs`
- F2, F3, F4 (model cap), F6, F9/F12 (model capacity):
  `src/nvidia/tests/escape_security.rs`

Kernel-only behaviours (F4 panic site, F5, F7, F8, F9 loop) have
`#[cfg(test)]` ignored tests in `kernel-wddm/src/dxgk.rs`. Per
`docs/KERNEL_WDDM_HOST_CHECK.md` the kernel crate cannot link on this
host, so those tests are type-checked (`cargo check --tests`, known
unwinding-message rule) but not executed here; they are written
against production code paths/constants so they can run under a
Windows test harness. This limitation is recorded rather than papered
over with replica-only assertions in the host crates.

# Power, AER, and multi-GPU coexistence spec

**Evidence class: `[A]` design/static analysis only.** No VM or hardware
execution. Base tree `53cb4966`; every `file:line` cite was re-grepped
against that tree for this spec. The h4 power-wiring spec on branch
`h4-power-wiring-spec` at `39978f89`
(`docs/POWER_LIFECYCLE_KERNEL_WIRING_SPEC.md`, not on this base) is
mapped in §5; nothing here assumes it has landed. Clean-room sources
only: this repository, public Microsoft Learn pages (every URL in §10),
and `AGENTS.md` §2 safety rules. No proprietary NVIDIA code, binary,
or header was consulted.

## 0. Verdict in one paragraph

**[A]** `DxgkDdiSetPowerState` is installed and reachable, but the pure
`power_lifecycle_model` is consulted for logging only, never executed:
the KMD hand-sequences a vblank drain on D3 and a fresh vblank chain on
D0, and returns the separate `wddm_state` status. `ActionType`
(sleep/hibernate/shutdown) and `DeviceUid` are discarded, so S3, S4,
and fast-startup hybrid shutdown are indistinguishable in the handler
today. PCIe ASPM/L1 has zero code in the tree (grep §3), AER has zero
KMD handling (the OS `pci.sys`/WHEA path owns it, §4), and there is no
linked-adapter (LDA) formation code — but per-adapter contexts plus
`SupportNonVGA=TRUE` make plain multi-GPU coexistence (our RTX 3070
plus any other vendor's GPU) the designed case, with one singleton
hazard in the admin-device active-adapter pointer (§6). Two contract
corrections from adversarial review bound everything below: the
installed surprise-removal handler is OS-gated off by the caps this
tree writes (§4), and the D0 entry seat (post-display ownership +
visibility-false) is entirely absent from the handler (§§1–2).

## 1. `DxgkDdiSetPowerState` and D-state transitions

### 1.1 Public contract (Microsoft Learn)

- `DEVICE_POWER_STATE` enumerates `PowerDeviceUnspecified=0`,
  `PowerDeviceD0=1`, `PowerDeviceD1=2`, `PowerDeviceD2=3`,
  `PowerDeviceD3=4`, `PowerDeviceMaximum=5`; D0 is the working state,
  D3 the lowest-powered sleeping state
  ([`_DEVICE_POWER_STATE`](https://learn.microsoft.com/en-us/windows-hardware/drivers/ddi/wdm/ne-wdm-_device_power_state)).
- `DxgkDdiSetPowerState` takes a `DEVICE_POWER_STATE` and a
  `POWER_ACTION` (`PowerActionSleep`, `PowerActionHibernate`,
  `PowerActionShutdown`, …). For D1/D2/D3 the driver saves the context
  needed to return to D0, then enters the state; for D0 it restores
  that context. It "should never fail"; it may return only an NTSTATUS
  passing `NT_SUCCESS` (Requirements: `PASSIVE_LEVEL`). On D0, do not
  rely on `ActionType`. For a VGA-enabled adapter entering hibernation it
  should save context and let the bus driver power the adapter down so
  hibernation progress stays displayable
  ([`DXGKDDI_SET_POWER_STATE`](https://learn.microsoft.com/en-us/windows-hardware/drivers/ddi/dispmprt/nc-dispmprt-dxgkddi_set_power_state),
  [`POWER_ACTION`](https://learn.microsoft.com/en-us/windows-hardware/drivers/ddi/wdm/ne-wdm-power_action)).
- WDDM threading Level Three guarantees SetPowerState (like
  Start/Stop/TDR) is called single-threaded with the hardware idle, no
  DMA in flight, and video memory evicted — except
  `DxgkDdiQueryAdapterInfo`, which may run concurrently with
  SetPowerState **or `DxgkDdiQueryChildRelations`** and must be
  synchronized accordingly
  ([Threading and Synchronization Level Three](https://learn.microsoft.com/en-us/windows-hardware/drivers/display/threading-and-synchronization-third-level)).
- **D0 entry seat (WDDM 1.2+).** On a `PowerDeviceD0` SetPowerState
  request the driver *should* call `DxgkCbAcquirePostDisplayOwnership`
  (IRQL `<= APC_LEVEL`); on PnP start it *must* call it from within
  `DxgkDdiStartDevice`, and when resuming D0 after hibernation it
  *must* call it from within `DxgkDdiSetPowerState` — while the same
  page also says the KMD "can optionally call" it. That
  must/should/optional spread is real and must be surfaced, not
  flattened. During both SetPowerState-to-D0 and StartDevice the
  driver must set every active VidPN source visibility to FALSE:
  sync signals continue, the pipeline sends black pixels, and the OS
  sets visibility true at the first rendered frame. After hibernation
  the OS resumes the adapter via SetPowerState with
  `DeviceUid == DISPLAY_ADAPTER_HW_ID`
  ([`DXGKDDI_SET_POWER_STATE`](https://learn.microsoft.com/en-us/windows-hardware/drivers/ddi/dispmprt/nc-dispmprt-dxgkddi_set_power_state),
  [`DXGKCB_ACQUIRE_POST_DISPLAY_OWNERSHIP`](https://learn.microsoft.com/en-us/windows-hardware/drivers/ddi/dispmprt/nc-dispmprt-dxgkcb_acquire_post_display_ownership),
  [Plug and Play in WDDM 1.2 and Later](https://learn.microsoft.com/en-us/windows-hardware/drivers/display/plug-and-play--pnp--start-and-stop-cases),
  [Seamless State Transitions](https://learn.microsoft.com/en-us/windows-hardware/drivers/display/seamless-state-transitions-in-wddm-1-2-and-later)).
- Since Windows 8, D3 splits into D3hot (still detectable on the bus,
  software-commandable) and D3cold (main power removed, bus cannot
  detect the device); a device may enter/exit D3cold in S0 only with
  the D3cold support interface and firmware cooperation
  ([Device Power States](https://learn.microsoft.com/en-us/windows-hardware/drivers/kernel/device-power-states),
  [Supporting D3cold in a Driver](https://learn.microsoft.com/en-us/windows-hardware/drivers/kernel/supporting-d3cold-in-a-driver)).
- Runtime idle power is a separate, optional mechanism: F-states via
  `DxgkDdiSetPowerComponentFState` plus `DxgkDdiPowerRuntimeControlRequest`,
  reported through `DXGK_DRIVERCAPS` power components and
  `DXGKQAITYPE` power queries; explicitly optional for WDDM 1.2+
  ([GPU Power Management of Idle States and Active Power](https://learn.microsoft.com/en-us/windows-hardware/drivers/display/gpu-power-management-of-idle-and-active-power),
  [`DXGKDDISETPOWERCOMPONENTFSTATE`](https://learn.microsoft.com/en-us/windows-hardware/drivers/ddi/d3dkmddi/nc-d3dkmddi-dxgkddisetpowercomponentfstate)).

### 1.2 What this tree does today `[A]`

| Seat | Anchor | Behaviour |
|---|---|---|
| DDI registration | `kernel-wddm/src/dxgk.rs:916` (field, `+0x058` asserted `:1198`), assignment `:1392` | Installed in `DRIVER_INITIALIZATION_DATA` |
| Handler | `kernel-wddm/src/dxgk.rs:3667-3716` | Klogs `DdiPower`/`SetPwr` (`:3673-3680`), null-context → `STATUS_INVALID_PARAMETER` (`:3681-3683`), consults model under `state_lock` (`:3690-3696`), D3→`stop_vblank(permit=true)` (`:3699-3701`), D0→fresh `VblankChainState::init_in_place` overwrite (`:3702-3714`), returns `wddm_state.set_power_state` (`:3715`) |
| Model consult | `kernel-wddm/src/dxgk/kmdod/present_gate.rs:275-309` (`note_power`) | Only `1→SetPowerD0`, `4→SetPowerD3`; D1/D2 and any other value return `None` (no `PwrPlan` line). Synchronous merge with `PowerComplete`; `BadTransition` → `(from, 0xFFFF, 0, 0)` at `:284` while the DDI proceeds |
| Status store | `src/nvidia/src/wddm_state.rs:466-473` | Range-checks `1..=4`, else `INVALID_ARGUMENT`; stores the raw value. Tests at `:813-815` pin D3/D0 OK and `9` invalid |
| Pure model | `src/nvidia/src/gpu/power_lifecycle_model.rs:25-52` (states/events), `:265-336` (`transition`) | `RunningD0→TransitioningD3→(PowerComplete)→SleepingD3→ResumingD0→RunningD0`; idempotent same-state requests return empty plans (`:293-299`); `submissions_allowed` only in `RunningD0` (`:260-262`); `DRAIN_TIMEOUT_MS=5000` (`:21`) is a policy default, not a measured OS timeout (`docs/POWER_LIFECYCLE_MODEL.md:67-71`) |
| Scanout join | `src/nvidia/src/gpu/display/present_model.rs:1045-1050` (`SleepKind::{D3Hot,S3,S4}`), `:1265` (`sleep`), `:1285` (`wake`) | All three sleep kinds share uniform mechanics (drain, drop residency, preserve scanout intent); deeper firmware differences explicitly UNVERIFIED (`:1040-1044`) |

Consequences, stated plainly `[A]`:

1. **D1/D2 are pass-through.** No model event, no vblank seat, no
   saved-context logic: only `wddm_state.power_state` moves
   (`dxgk.rs:3688-3689` comment admits this). The public contract
   requires save-context-then-enter for D1/D2/D3 alike; today a D1/D2
   request followed by D0 would restore nothing because nothing was
   saved. Whether dxgkrnl ever sends D1/D2 to a display adapter is
   **OPEN-Q1** (§8). The Learn-consistent options are narrower than
   they look: a logged internal deny still returning SUCCESS, or a
   D3-equivalent seat — an error return is not a free option because
   the DDI "should never fail" (§1.1). Choosing needs the KMD lead.
2. **`DeviceUid` and `ActionType` are discarded** (`_hardware_uid`,
   `_action_type` at `dxgk.rs:3669,3671`; only klogged at `:3674-3680`).
   Child-device power requests therefore hit the adapter seat, and
   sleep vs hibernate vs shutdown cannot be distinguished (§2).
3. **The model plan is never executed.** `QuiesceSubmissions`,
   bounded `DrainFences`, `ForcePreempt`, save/blank-head steps are
   computed and length-logged (`PwrPlan` at `dxgk.rs:3695`) while real
   execution is the vblank seat only. The hardware-completion poller
   and EVO kick path are not stopped on D3 (h4 spec §1, re-verified
   against `53cb4966`). This is the consult-vs-authority gap §5 maps.

### 1.3 F-states: correctly absent, keep it that way until modeled

The `dxgk_ddi_set_power_component_f_state` slot exists
(`kernel-wddm/src/dxgk.rs:1038`, `+0x238` slot 71) and is never
assigned (grep count 0 for the assignment on this tree) `[A]`. That is
consistent: `DXGKQAITYPE_NumPowerComponents` returns `0`
(`kernel-wddm/src/dxgk.rs:3944-3951`), so no power components are
advertised and the OS has nothing to idle-transition. Do not install
a stub returning SUCCESS for F-state requests the model cannot
represent; absent slot plus zero components is the honest deny
(h4 spec §2/C6). The page also gates the call itself: the OS calls
F-state only if `DXGK_DRIVERCAPS.SupportRuntimePowerManagement` is
TRUE (zero-filled here, §6.1), requires `<= DISPATCH_LEVEL`, warns
the callback may arrive simultaneously on multiple threads (zero
level), and returns `STATUS_INVALID_PARAMETER` on failure
([`DXGKDDISETPOWERCOMPONENTFSTATE`](https://learn.microsoft.com/en-us/windows-hardware/drivers/ddi/d3dkmddi/nc-d3dkmddi-dxgkddisetpowercomponentfstate)).
**OPEN-Q2** (§8) stands for the absent-slot question only.

## 2. System sleep/resume: S3, S4, and fast startup

### 2.1 Public contract (Microsoft Learn)

- System states S0 (working) through S5 (shutdown); S1–S4 are sleeping
  states that retain enough context to return without an OS restart,
  S3 is standby (RAM retained), S4 is hibernate (context in the
  hibernation file, longest wake latency)
  ([System Power States](https://learn.microsoft.com/en-us/windows-hardware/drivers/kernel/system-power-states),
  [`_SYSTEM_POWER_STATE`](https://learn.microsoft.com/en-us/windows-hardware/drivers/ddi/wdm/ne-wdm-_system_power_state)).
- The power manager maps system state to device state per device
  capabilities (working→D0, hibernate/shutdown→D3 in the standard
  table); a display miniport sees this only as `DxgkDdiSetPowerState`
  D-state plus `ActionType`, never as an Sx value directly. The
  `IRP_MN_SET_POWER` contract exposes *target* vs *effective* system
  state for transitions such as hybrid sleep (target S3, effective S4)
  and hybrid shutdown (target S5, effective S4)
  ([`IRP_MN_SET_POWER`](https://learn.microsoft.com/en-us/windows-hardware/drivers/kernel/irp-mn-set-power)).
- Fast startup is a hybrid shutdown: apps are closed and the session
  is logged off as in shutdown, but the kernel/drivers are hibernated
  (effective S4) so the next boot is a resume of the driver state;
  drivers are notified of an S5 target while the actual state is S4
  ([Delivering a great startup and shutdown experience](https://learn.microsoft.com/en-us/windows-hardware/test/weg/delivering-a-great-startup-and-shutdown-experience)).

### 2.2 Mapping onto this tree `[A]`

| Transition | What reaches the KMD | Tree behaviour today |
|---|---|---|
| S3 sleep → resume | SetPowerState D3 (`PowerActionSleep`), later D0 | D3: model logs quiesce+save/blank plan, vblank drained as stop (`dxgk.rs:3699-3701`). D0: fresh vblank chain overwrite (`:3702-3714`); `present_model::wake` (`present_model.rs:1285`) requires nothing queued while asleep, else `SessionDirty`. Missing on every D0 leg: the §1.1 visibility-FALSE/black seat and post-display Acquire — grep finds no `AcquirePostDisplayOwnership` in `kernel-wddm/src`/`src` `[A]` |
| S4 hibernate → resume | Shutdown leg: SetPowerState D3 (`PowerActionHibernate`). Resume leg: **SetPowerState D0 with `DeviceUid == DISPLAY_ADAPTER_HW_ID`** (seamless-transitions page, §1.1) — not an undecided Stop/Start-or-D0 | **Indistinguishable from S3** — `_action_type` and `_hardware_uid` discarded (`dxgk.rs:3669,3671`), so the HW_ID trigger the Acquire seat keys on is thrown away. Learn says a VGA adapter entering hibernation must not power itself down (bus driver does it, §1.1). The D3 seat is *not* MMIO-free: `stop_vblank(permit=true)` clears the PDISP enable bit with a `bar0.read32/write32` on a `HardwareHead` source (`kernel-wddm/src/vblank_chain.rs:1766-1775`). That is an interrupt-enable poke, not a power-plane/BAR-remap poke, so the VGA-hibernate conclusion may still hold — but the pin must say so in those words, per source kind (contrast the surprise seat `permit=false`, `dxgk.rs:7791`, which genuinely skips MMIO) `[A]` |
| Fast-startup shutdown → boot | Shutdown leg: SetPowerState D3 with hybrid-shutdown semantics (target S5, effective S4; §2.1). Boot leg: hibernation resume, i.e. SetPowerState D0 (`DeviceUid == DISPLAY_ADAPTER_HW_ID`) with driver state restored, not a PnP StartDevice cold start | Shutdown leg is the same blind D3 seat. Resume leg hits the same fresh-chain overwrite (`dxgk.rs:3703-3713`), which assumes expired plain-data state — true after a D3 drain, unproven when the vblank chain was hibernated live; and the must-from-within-SetPowerState Acquire call (§1.1) has no seat at all. **OPEN-Q3** |
| S5 shutdown | SetPowerState D3 with `PowerActionShutdown` **in addition to** StopDevice/RemoveDevice sequencing (`dxgk.rs:2223` / `:2373`) — the miniport sees both legs | Stop path is budget-bounded with poller-alive skip (§5). The earlier draft of this row ("Stop/Remove, not SetPowerState") was wrong and is corrected here: the shutdown action arrives through the same discarded `_action_type` (`dxgk.rs:3671`), so a true S5 leg and a fast-startup hybrid leg are indistinguishable in the handler today `[A]` |

The pure model already encodes the right shape: `SleepKind::{D3Hot,S3,S4}`
share one mechanics pin at the `present_model` level
(`present_model.rs:1040-1050`), and `power_lifecycle_model` collapses
all of them to `SetPowerD3`/`SetPowerD0` (`power_lifecycle_model.rs:44-45`).
What is missing is (a) discriminating on the discarded
`ActionType`/`DeviceUid` (the `DISPLAY_ADAPTER_HW_ID` D0 trigger,
§1.1) as decision inputs rather than klog trivia, (b) the D0 seat
itself — visibility FALSE/black plus Acquire from within
SetPowerState on hibernation resume (§1.1) — and (c) a ruling on
whether the D0 fresh-chain overwrite is safe when the chain was
hibernated live. Offline-provable as pins once ruled (§7 P3/P4).

`rtd3_pm` (`src/nvidia/src/gpu/rtd3_pm.rs:1-13`) models runtime D3hot/
D3cold and S3 VRAM preservation (`SelfRefresh` vs `EvacuateToSysmem`,
`:57-78`; `enter_s3` `:102-110`; `resume_to_d0` `:112-123`) but has
**no KMD caller** (grep: no `rtd3_pm` reference in `kernel-wddm/src`)
`[A]`. Until wired inside the D3 plan (§5), D3cold/S0ix claims would
be dishonest: `docs/POWER_LIFECYCLE_MODEL.md:74-75` already scopes
D3cold and multi-adapter out.

## 3. PCIe ASPM and link power states (L0s/L1)

**[A] Tree state: zero ASPM code.** Grep over `kernel-wddm/src`,
`src/nvidia/src`, `src/common/abi/src`, and `packaging/` for `ASPM`,
`L1PM`, `CLKREQ`, `PCI_EXPRESS_LINK_CONTROL`, and link-control writes
returns no hits (the sole `link_control` hit is an unrelated RM-link
transport test name). The KMD never reads or writes the PCIe Link
Control register, never touches `_OSC`, and never installs an ASPM
policy. Link state power management is therefore entirely owned by
BIOS/firmware (capabilities), `pci.sys`, and the Windows power-plan
setting — which is the correct ownership split:

- The PCIe Link Capabilities register advertises supported ASPM
  levels (`L0sEntrySupport`, `L1EntrySupport`, `L0sAndL1EntrySupport`,
  …) and the Link Control register's `ActiveStatePMControl` field
  selects `L0sAndL1EntryDisabled` / `L0sEntryEnabled` /
  `L1EntryEnabled` / `L0sAndL1EntryEnabled`
  ([`PCI_EXPRESS_LINK_CAPABILITIES_REGISTER`](https://learn.microsoft.com/en-us/windows-hardware/drivers/ddi/miniport/ns-miniport-_pci_express_link_capabilities_register),
  [`_PCI_EXPRESS_LINK_CONTROL_REGISTER`](https://learn.microsoft.com/en-us/windows-hardware/drivers/ddi/ntddk/ns-ntddk-_pci_express_link_control_register)).
- **[A] design judgement (not stated on the two register pages
  above):** `pci.sys` is treated as the ASPM arbiter during
  enumeration/power transitions, and a function driver poking Link
  Control directly could desynchronize a root port shared with other
  devices — including the other GPU in a multi-GPU host (§6). The
  register pages define the fields only; they say nothing about
  arbitration or shared-root-port hazards, so this ownership claim
  stays tagged `[A]` until an arbitration page is cited. PCIe L1
  substates (L1.1/L1.2, CLKREQ#)
  are a PCIe-spec mechanism below this register interface; Windows
  exposes no supported public per-driver API in the cited pages to
  force substate entry, so this spec makes no substate claim.
  **OPEN-Q4.**

Rules for any future ASPM work `[A]` (design, no code proposed here):

1. Read-only first: a pure-model decoder for Link Capabilities/Control
   words (own function only) that *records* the negotiated ASPM level
   into klog at StartDevice/D0; zero writes. Offline-provable with
   synthetic register words.
2. Never write Link Control from the KMD; if ASPM must be disabled
   for a bring-up gate, that is a firmware/OS-support decision (the
   `_OSC` path lives in `pci.sys`/the platform power engine), not a
   miniport register poke. Record the ruling in the gate model, not
   in MMIO.
3. BAR/MMIO must not be touched while the link is in L1 on the D0
   re-entry path beyond what the bus driver guarantees; the existing
   D0 seat only rewrites plain-data vblank state (`dxgk.rs:3703-3713`)
   and does not depend on link state — keep it that way until a
   link-aware seat is designed and VM-verified by the KMD lane.

Host-side evidence already exists on the Linux side of the VFIO host:
the preflight reads PCIe link speed/width and AER counters read-only
(`docs/HOST_SAFETY_PREFLIGHT.md:35-49`). That is host evidence, not a
guest KMD feature, and must not be conflated with one.

## 4. PCIe AER error reporting and recovery

### 4.1 Public contract (Microsoft Learn)

- For PCIe Advanced Error Reporting, the **PCI bus driver**
  (`pci.sys`) discovers the AER error sources and reports them to the
  OS; the platform error handler (PSHED) only adds detail when asked.
  AER endpoints, bridges, and root ports are distinct source types
  ([Error Source Discovery](https://learn.microsoft.com/en-us/windows-hardware/drivers/whea/error-source-discovery),
  [`_WHEA_ERROR_SOURCE_DESCRIPTOR`](https://learn.microsoft.com/en-us/windows-hardware/drivers/ddi/ntddk/ns-ntddk-_whea_error_source_descriptor)).
- A PCIe error record carries a `WHEA_PCIEXPRESS_ERROR_SECTION`
  containing a snapshot of the originating device's
  `PCI_EXPRESS_AER_CAPABILITY` (correctable/uncorrectable status and
  severity registers, header log)
  ([`WHEA_PCIEXPRESS_ERROR_SECTION`](https://learn.microsoft.com/en-us/windows-hardware/drivers/ddi/ntddk/ns-ntddk-_whea_pciexpress_error_section),
  [`PCI_EXPRESS_AER_CAPABILITY`](https://learn.microsoft.com/en-us/windows-hardware/drivers/ddi/miniport/ns-miniport-_pci_express_aer_capability),
  [Error Records](https://learn.microsoft.com/en-us/windows-hardware/drivers/whea/error-records)).
  There is **no WDDM DDI AER callback**: a display miniport is not
  notified per-error by AER; it learns about unrecoverable device
  failure through the normal PnP/power/TDR machinery below.
- Function-level reset through `GUID_DEVICE_RESET_INTERFACE_STANDARD`
  is restricted to one device and invisible to others, whereas
  platform-level reset reports the device missing from the bus; the
  interface is the sanctioned recovery primitive, queried via
  `IRP_MN_QUERY_INTERFACE` on the device's own PDO
  ([Working with the GUID_DEVICE_RESET_INTERFACE_STANDARD](https://learn.microsoft.com/en-us/windows-hardware/drivers/kernel/resetting-and-recovering-a-device),
  [`_DEVICE_RESET_INTERFACE_STANDARD`](https://learn.microsoft.com/en-us/windows-hardware/drivers/ddi/wdm/ns-wdm-_device_reset_interface_standard)).
- The WDDM recovery callbacks are timeout-driven, not AER-driven:
  `DxgkDdiResetFromTimeout` guarantees the GPU is not reading/writing
  memory when it returns, and `DxgkDdiRestartFromTimeout` returning
  failure bug-checks the OS
  ([`DXGKDDI_RESETFROMTIMEOUT`](https://learn.microsoft.com/en-us/windows-hardware/drivers/ddi/d3dkmddi/nc-d3dkmddi-dxgkddi_resetfromtimeout),
  [`DXGKDDI_RESTARTFROMTIMEOUT`](https://learn.microsoft.com/en-us/windows-hardware/drivers/ddi/d3dkmddi/nc-d3dkmddi-dxgkddi_restartfromtimeout)).
  Surprise removal is the PnP-side terminal path
  ([`DXGKDDI_NOTIFY_SURPRISE_REMOVAL`](https://learn.microsoft.com/en-us/windows-hardware/drivers/ddi/dispmprt/nc-dispmprt-dxgkddi_notify_surprise_removal)).
- **Surprise-removal gating and returns.** The OS calls
  `DxgkDdiNotifySurpriseRemoval` **only if**
  `DXGK_DRIVERCAPS.SupportSurpriseRemovalInHibernation` is set to 1.
  It is a *level-zero* DDI (IRQL `PASSIVE_LEVEL`): it may be called
  with pending GPU workload and while the driver is inside other DDI
  functions, and hardware access after it may hard-hang. Returns are
  per `DXGK_SURPRISE_REMOVAL_TYPE`
  ([`_DXGK_SURPRISE_REMOVAL_TYPE`](https://learn.microsoft.com/en-us/windows-hardware/drivers/ddi/dispmprt/ne-dispmprt-_dxgk_surprise_removal_type)):

  | RemovalType | Return contract (Learn) |
  |---|---|
  | `DxgkRemovalPnPNotify` (removed while running) | Mark the device gone in own context, touch no hardware, return `STATUS_SUCCESS`; OS continues cleanup DDIs. Any failure → **immediate bugcheck** |
  | `DxgkRemovalHibernation` (detected at resume) | `STATUS_SUCCESS` expected. POST device: graceful reboot regardless of status. Non-POST, only `SupportSurpriseRemovalInHibernation` set: failure → graceful reboot. Also `SupportSurpriseRemoval` set: status ignored, OS continues stopping the device |
  | Error return / gating cap unset / handler absent (any type) | dxgkrnl calls no further `DxgkDdiXxx` functions and attempts a reboot; precall allocations are not released |

  ([`DXGKDDI_NOTIFY_SURPRISE_REMOVAL`](https://learn.microsoft.com/en-us/windows-hardware/drivers/ddi/dispmprt/nc-dispmprt-dxgkddi_notify_surprise_removal)).

### 4.2 What the KMD may and must not do `[A]`

Tree state: `git grep AER` over `kernel-wddm/src`, `src/nvidia/src`,
and `src/common/abi/src` returns **zero hits** — no AER handler, no
WHEA registration `[A]` (an earlier draft cited a `wddm.rs:1699`
parenthetical that does not reproduce; the conclusion stands).
That absence is correct by default and must stay the default until a
seat is deliberately designed. Separately, the surprise-removal
handler itself is **unreachable per Learn today**: the caps blob is
zero-filled (`src/nvidia/src/rmapi/mod.rs:1866`) and only
`SupportSurpriseRemoval` at `+0x238` is set (`:1905`); the gating
`SupportSurpriseRemovalInHibernation` member stays 0 and is written
nowhere in the tree (grep zero hits), so per §4.1 the OS never calls
`dxgk.rs:7773`. And if it ever were called, the handler takes
`state_lock` via `lock_raise_to_dpc()` (`dxgk.rs:7785`) inside a
level-zero callback that may arrive while other DDIs hold that same
lock — re-entrant acquisition is unanalysed and unpinned. Enabling
surprise removal (set the gating cap, pin the caps offset from the
WDK layout, audit the level-zero lock path) is **OPEN-Q10** and is
the first item of P4 (§7), ahead of any poller fix — the poller is in
fact stopped only in Stop/Remove (`dxgk.rs:2262`, `:2399`), not in
the surprise handler, but that fix is moot until the handler is
reachable at all `[A]`:

| Error class | KMD may | KMD must never |
|---|---|---|
| Correctable (replayed/tolerated by hardware) | Optionally count/log own-function AER status in a *diagnostic* read at a quiesced seat (StartDevice/D0/TDR), attributed to this function only | Clear root-port or bridge AER registers; assert/error-inject; treat as TDR; run any reset |
| Nonfatal uncorrectable | Log; let `pci.sys`/WHEA own completion/recovery; if dxgkrnl calls TDR/surprise paths, follow §5 ordering | Secondary-bus reset the downstream bus (resets every sibling function — the other GPU included); FLR a function it does not own |
| Fatal uncorrectable / device missing | Distinguish two states. *AER-fatal, no DDI yet:* log only; the OS/WHEA decides — there is no KMD return to give, "honest failure upward" does not exist at this point. *Surprise-notified:* CPU-only bookkeeping per the §4.1 per-type table (PnPNotify → mark gone, no hardware touch, `STATUS_SUCCESS`, because failure bugchecks immediately; Hibernation → `STATUS_SUCCESS`, because failure paths reboot) | Touch BAR0/MMIO after removal; rebind/reset the shared GPU hoping it returns; silently fabricate completions; return failure from a PnPNotify surprise call expecting a graceful path |

The one reset primitive the tree already uses is the sanctioned one,
and its constraints are exactly the §4.1 contract: `try_function_level_reset`
queries `GUID_DEVICE_RESET_INTERFACE_STANDARD` on the GPU's own PDO at
`PASSIVE_LEVEL` with BAR0 unmapped first (`kernel-wddm/src/pci.rs:182-191`),
and the Version-2 bus-specific selection tries only
`FunctionLevelDeviceResetInPlace` (bit 5) then
`FunctionLevelDeviceReset` (bit 0) — **secondary-bus reset is
deliberately NOT selected** because "it resets the whole downstream
bus, touching devices outside this function"
(`kernel-wddm/src/pci.rs:306-323`, D18 ruling; baselined by the PCI
bus-touch audit, `docs/PCI_BUS_TOUCH_AUDIT.md`). Per `AGENTS.md` §2:
never force a PCI bus reset on a GPU shared with or bound to another
driver — many boards cannot recover without a cold power cycle
(`AGENTS.md:186`). Any AER-recovery proposal that needs a reset must
reuse this FLR-only path and must pass the bus-touch audit with a
shrink-only (or explicitly re-baselined) diff.

Host-side, the Linux preflight already treats AER counters
(`aer_dev_correctable/nonfatal/fatal` per passed-through function) as
read-only evidence: nonzero counters are data for the human, unreadable
counters fail the scorecard (`docs/HOST_SAFETY_PREFLIGHT.md:35-49`).
Guest-KMD AER logging, if ever added, must be reconciled with that
host view (same function, same counters) rather than inventing a
second source of truth. **OPEN-Q5:** whether correctable-error
*rate* should feed any gate decision is a human ruling — this spec
recommends evidence-only, never an automatic reset trigger.

AER is not TDR. Conflating them is the main design hazard: TDR
recovers a hung GPU that still owns its channels; AER fatal errors
mean the OS may already consider the device gone, in which case the
only legal KMD moves are the CPU-only surprise/stop seats. The model
already encodes that split: `TdrReset` assumes a live GPU
(`power_lifecycle_model.rs:248-256`, every step but preempt/abandon
requires the device), while `SurpriseRemoval` plans contain zero
GPU-touching steps by construction (`power_lifecycle_model.rs:238-246`,
`requires_gpu()` `:99-117`; core tests assert zero from all seven live
states, `docs/POWER_LIFECYCLE_MODEL.md:50-57`).

## 5. How the pure model and the h4 wiring spec map onto the code

Two design layers exist and must not be conflated:

- **Pure model** (`docs/POWER_LIFECYCLE_MODEL.md`, describing
  `src/nvidia/src/gpu/power_lifecycle_model.rs`): owns the state
  graph, ordered plans, the surprise-removal no-MMIO invariant, and
  `submissions_allowed`. It deliberately excludes numeric WDK
  status/IRP/IRQL values (`docs/POWER_LIFECYCLE_MODEL.md:10-14,67-76`).
- **h4 wiring spec** (branch `h4-power-wiring-spec` @ `39978f89`,
  `docs/POWER_LIFECYCLE_KERNEL_WIRING_SPEC.md`): maps each DDI seat
  to its model consult/execution gap and ranks wiring commits C1–C7
  (markers → submit-gate matrix → D1/D2 explicitness → stop/reset
  ordering pins → F-state deny → authoritative flip). Its anchors
  were re-grepped for this spec and hold on `53cb4966`:
  `dxgk_ddi_set_power_state` `dxgk.rs:3667`,
  `dxgk_ddi_stop_device` `:2223`, `dxgk_ddi_remove_device` `:2373`,
  `dxgk_ddi_reset_from_timeout` `:7177`,
  `dxgk_ddi_restart_from_timeout` `:7236`,
  `dxgk_ddi_notify_surprise_removal` `:7773`,
  `note_power/note_stop/note_tdr/note_surprise`
  `present_gate.rs:275/313/339/327`. The Start/Stop pair belongs to
  the same Level Three guarantee as SetPowerState (§1.1)
  ([`DXGKDDI_START_DEVICE`](https://learn.microsoft.com/en-us/windows-hardware/drivers/ddi/dispmprt/nc-dispmprt-dxgkddi_start_device),
  [`DXGKDDI_STOP_DEVICE`](https://learn.microsoft.com/en-us/windows-hardware/drivers/ddi/dispmprt/nc-dispmprt-dxgkddi_stop_device)).

Current mapping `[A]` (the consult-vs-authority gap, per seat):

| DDI | Model consulted | Executed by hand | Gap |
|---|---|---|---|
| SetPowerState (`dxgk.rs:3667`) | `note_power` → `PwrPlan` lengths (`present_gate.rs:275-309`) | vblank stop/fresh-chain (`dxgk.rs:3697-3714`); status from `wddm_state` (`:3715`) | Plan steps never run; poller/kick not drained on D3; `BadTransition`→`0xFFFF` log-only (`present_gate.rs:284`) |
| StopDevice (`dxgk.rs:2223`) | `note_stop` → `StopPlan` (`present_gate.rs:313-323`) | `stop_trace` phases: vsync stop → vblank drain → bounded poller join → channel/GSP teardown → BAR unmap → `reset_for_restart` | Correspondence of phase order to model teardown order `[5,4,3,2,1,1]` is by construction, unpinned (h4 C4) |
| RemoveDevice (`dxgk.rs:2373`) | same skeleton via `stop_vblank(permit=false)` | as Stop, then frees context | EN-clear permit differs; no MMIO on remove path must stay pinned |
| Reset/RestartFromTimeout (`dxgk.rs:7177`/`:7236`) | `note_tdr` → `TdrPlan` c=0/1 (`present_gate.rs:339-353`) | retire staged flips **before** fence fixups; restart failure leaves chain Stopped (honest, no silent fresh chain) | Retire-before-announce and K3 EN-clear-before-permit-clear unpinned (h4 C5); `BadTransition`→`0xFFFF` (`present_gate.rs:351`) |
| NotifySurpriseRemoval (`dxgk.rs:7773`) | `note_surprise` → `SrpPlan` (plan_len, gpu_steps) (`present_gate.rs:327-336`) | `stop_vblank(permit=false)` software-only, `clear_active_adapter_ctx`, SUCCESS; `_removal_type` discarded (`:7775`) | **Unreachable per Learn (§4.2): gating cap `SupportSurpriseRemovalInHibernation` never set.** Level-zero re-entry vs `lock_raise_to_dpc` (`:7785`) unanalysed; per-type returns (§4.1) unencoded (handler returns SUCCESS unconditionally, which happens to be the safe shape for both types); poller not stopped here (only Stop/Remove, `:2262`/`:2399`); `gpu_steps=0` logged, not asserted in KMD (core-asserted only) |
| StartDevice (`dxgk.rs:1799`) | **none** — no `note_start` on this tree | full hand bring-up; lifecycle re-anchored by `reset_for_restart` at Stop end | Model `StartDevice→StartComplete` events (`power_lifecycle_model.rs:42-43`) have no KMD driver; anchoring is **OPEN-Q6** (h4 §5). Also missing: must-call AcquirePostDisplayOwnership from within StartDevice and visibility-FALSE/black (§1.1) — grep zero hits `[A]` |

Hook points for the two deferred power models, per h4 §5 (re-stated so
this spec stands alone): `panel_edp_psr_model` sequencing belongs
between `PowerUpToD0` and `RestoreHeadState`/`UnblankHeads` in the D0
plan; `rtd3_pm`/D3cold belongs after `BlankHeads` in the D3 plan;
waits must be returned as plan steps, never slept inline at raised
IRQL. Both sequence only after h4 C1–C5 land. Panel model anchors:
`src/nvidia/src/gpu/display/panel_edp_psr_model.rs:96` (`PanelState`),
`:189` (`MAX_LINK_RETRIES=3`); `rtd3_pm` anchors §2.2. The scanout
join already anticipates the D3 seat:
`present_model::sleep` (`present_model.rs:1265`) runs the merged
`SetPowerD3+PowerComplete` transition and drops residency while
preserving scanout intent for wake — host-tested, not KMD-executed.

Three status stores coexist today — model lifecycle in `PresentGate`,
`wddm_state.power_state`, and vblank-chain state — and h4's stated
goal (model authoritative for *decisions*, `wddm_state` as NTSTATUS
mapper only) must not flip until the model-error→NTSTATUS mapping is
verified on the public DDI pages (h4 §6, **OPEN-Q7**). This spec
inherits that prohibition.

## 6. Multi-adapter, linked adapters, and mixed-vendor coexistence

### 6.1 Per-adapter isolation that already works `[A]`

- **One context per adapter.** `WddmAdapterContext`
  (`kernel-wddm/src/dxgk.rs:260`) is allocated per AddDevice
  (`:1738`, allocation `:1750`) and handed to every DDI as
  `miniport_device_context`; StartDevice binds the per-adapter
  `DXGKRNL_INTERFACE`/LUID/BARs into *that* context (`:1799-1858`).
  Two of our GPUs therefore get two independent contexts, two
  `wddm_state` stores, two `PresentGate` lifecycles.
- **INF binds only our devices.** Every match line is
  `PCI\VEN_10DE&DEV_xxxx` under one install section
  (`packaging/inf/nvdriver_wddm.inf:29-73`), including the RTX 3070
  (GA104) at `:63` (`DEV_2484`). A non-NVIDIA GPU matches a different
  vendor INF and a different driver stack; our KMD never enumerates,
  resets, or powers it (the PCI bus-touch audit,
  `docs/PCI_BUS_TOUCH_AUDIT.md`, is the standing proof obligation).
- **Secondary-adapter posture is already claimed honestly.**
  `fill_driver_caps_baseline` sets `SupportNonVGA=TRUE` at `+0x218`
  ("secondary GPU alongside VirtIO fallback display",
  `src/nvidia/src/rmapi/mod.rs:1901-1903`) and `SupportSurpriseRemoval=TRUE`
  at `+0x238` (`:1905`) — with the §4.2 caveat that the gating
  `SupportSurpriseRemovalInHibernation` member stays 0, so the
  surprise handler is unreachable per Learn despite this bit.
  `QueryAdapterInfo(NumPowerComponents)` returns
  0 (`dxgk.rs:3944-3951`), so a second GPU's power policy cannot be
  disturbed through our F-state surface (there is none, §1.3).
- **Power is per-context.** `note_power`, vblank seats, and stop
  budgets all hang off the per-adapter context; a D3 on adapter A
  cannot, by construction, stop adapter B's vblank chain. Host-side,
  the VFIO preflight likewise treats each passed-through function
  (default `0000:08:00.0` + `.1`, the GPU's graphics/audio functions)
  independently (`docs/HOST_SAFETY_PREFLIGHT.md:35-39`).

### 6.2 The singleton hazard `[A]`

One global breaks the per-adapter story for *reporting*, not for
isolation: `ACTIVE_ADAPTER_CTX` is a single `AtomicPtr`
(`kernel-wddm/src/admin.rs:40`); `set_active_adapter_ctx`
(`:46-48`) is called at StartDevice completion (`dxgk.rs:2205`), so
with two adapters the **last started wins**;
`clear_active_adapter_ctx` (`admin.rs:51-58`) clears only on pointer
match (Stop `dxgk.rs:2239`, Remove `:2387`, surprise `:7792`). The
`\Device\NvAdminDevice` surface (admin identity/escape routing built
on that pointer, `admin.rs:35-43`) therefore reports one adapter in a
two-GPU host, and `ADMIN_RM_SERVER` (`admin.rs:36`) has the same
single-slot shape. This is acceptable for today's single-3070 VM
bring-up and dishonest as a multi-adapter claim. Ranked fix is
offline-provable (§7 P6): key the active pointer by adapter LUID
(already stored per context, `dxgk.rs:1817-1818`) or demote it to
"last-started, diagnostic only" in its own doc comment — but do not
silently keep claiming per-adapter admin reporting. **OPEN-Q8** until
the KMD lead rules which.

### 6.3 Linked display adapters (LDA): not formed, do not claim

- Learn: physical adapters in an LDA link share one process VA space
  with per-GPU page tables; all must agree on
  `GpuMmuCaps.VirtualAddressBitCount` (clamp to the smallest);
  dxgkrnl queries GpuMmu/page-table-descriptor caps *per physical
  adapter*; `DxgkDdiCreateDevice` is called for the logical adapter
  in the IoMmu model
  ([Linked Display Adapter](https://learn.microsoft.com/en-us/windows-hardware/drivers/display/linked-display-adapter),
  [`DXGKDDI_QUERYADAPTERINFO`](https://learn.microsoft.com/en-us/windows-hardware/drivers/ddi/d3dkmddi/nc-d3dkmddi-dxgkddi_queryadapterinfo),
  [`DXGK_PHYSICAL_MEMORY_CAPS`](https://learn.microsoft.com/en-us/windows-hardware/drivers/ddi/d3dkmddi/ns-d3dkmddi-dxgk_physical_memory_caps)).
- Tree: grep for LDA formation (`MultiAdapter`, `LinkedAdapter`,
  link/unlink adapter DDIs) over `kernel-wddm/src` and
  `src/nvidia/src` returns no formation code `[A]`. The only LDA
  artifact is the capability *bit definition*
  `VIDPN_HW_CAP_DRIVER_LINKED_ADAPTER_OUTPUT = 1<<4`
  (`src/common/abi/src/wddm_args.rs:90-101`), consumed only by the
  pure `vidpn_model` capability-word helper and its tests
  (`src/nvidia/src/gpu/display/vidpn_model.rs:237`,
  `tests.rs:264`) — i.e. "driver emulates linked-adapter output in
  software" is representable in the model, and the KMD handler is
  wired with a constant-zero mask: `vidpn_hw_capability_word(0)`
  always (`kernel-wddm/src/dxgk.rs:7650`). `fill_driver_caps_baseline` zeroes the whole blob
  first (`src/nvidia/src/rmapi/mod.rs:1862-1867`), so no LDA claim
  leaks into `DXGK_DRIVERCAPS` accidentally.
- Mixed-vendor LDA is doubly out: LDA links form inside one vendor's
  miniport (dxgkrnl links physical adapters exposed by the same
  driver); a 3070 on `nvdriver_wddm.sys` plus e.g. an Intel/AMD GPU on
  its own stack is **multi-adapter coexistence** (§6.1), never an LDA
  link. Any future LDA work must first clamp VA-bit-count across the
  link and add per-physical-adapter caps queries — design `[A]`, no
  code claimed.

### 6.4 Coexistence rules (binding on future work) `[A]`

1. Our driver touches only PDOs whose INF match is `VEN_10DE` (§6.1);
   power, FLR, and AER-diagnostic seats are own-function only (§3/§4).
2. A second GPU (ours or theirs) must survive our D3/D0, Stop, TDR,
   and surprise seats untouched: no shared root-port writes, no bus
   resets, no global lock held across another adapter's transition
   (the `state_lock` is per-context; the admin singleton lock,
   `admin.rs:41`, guards only admin-device state).
3. The host GPU / fallback display keeps the console while our 3070
   runs as `SupportNonVGA` secondary — already the caps posture
   (`rmapi/mod.rs:1901-1903`); do not regress it to claim VGA
   ownership without the post-display-ownership machinery entry
   (`dxgk.rs:7695`, delegating to StopDevice `:7708`) being designed.
4. All multi-adapter claims stay `[A]` until a two-adapter VM run is
   actually executed and tagged by the KMD lane; this spec is not
   that evidence.

## 7. Ranked offline-provable steps (host-only, smallest first)

Each step is provable without a VM or GPU: pure-model tests, text
pins over existing seats, or grep/audit gates. None of them claims
hardware behaviour. Landing order inherits h4 C1–C7 (§5); P-numbers
below are this spec's slice of that order plus its AER/ASPM/LDA
additions.

| # | Step | Offline proof |
|---|---|---|
| P1 | **Pin the power markers.** `PwrPlan.to=0xFFFF` ⇔ model `BadTransition`; D1/D2 produce no `PwrPlan` line today (documented absence, h4 C3); `SrpPlan.gpu_steps=0` from every live state | Parity/pin tests RED under marker-swap mutants; existing core lifecycle vectors (`power_lifecycle_model/tests.rs`) stay green |
| P2 | **Pin submit gating.** `submissions_allowed` false in every non-`RunningD0` state × every submit-seat call site (h4 C2) | Harness enumerates all `LifecycleState` values against the seat predicate; fuzz model already asserts the predicate (`src/nvidia/tests/fuzz_models.rs:1240`) |
| P3 | **Surface discarded inputs.** Log `DeviceUid`/`ActionType` as decision fields in `note_power` (still no behaviour change) so S3/S4/fast-startup legs become distinguishable in klog | Pin: klog record present with decoded action on D3; `wddm_state` range behaviour unchanged (`wddm_state.rs:466-473` tests) |
| P4 | **First: surprise reachability + level-zero lock audit (§4.2, Q10). Then rule + pin D1/D2, hibernate/D0, and Start seats.** (a) Set-the-gating-cap decision with WDK-pinned `DXGK_DRIVERCAPS` offset, or record unreachable-by-design; audit `lock_raise_to_dpc` (`dxgk.rs:7785`) re-entry under level-zero surprise, encode the §4.1 per-type returns, stop the poller or pin why not. (b) D1/D2: logged internal deny still returning SUCCESS, or D3-equivalent seat (never a free error return, §1.2). (c) D0 seat: discriminate `DeviceUid == DISPLAY_ADAPTER_HW_ID`, visibility-FALSE/black during SetPowerState-D0 and StartDevice, AcquirePostDisplayOwnership must-from-within-SetPowerState on hibernation resume (`<=APC_LEVEL`; surface the must/should/optional spread, §1.1). (d) Pin the D3 seat as *no power-plane/BAR-remap poke; PDISP EN-clear expected on `HardwareHead`* (`vblank_chain.rs:1766-1775`, §2.2), and D0 fresh-chain overwrite only after Stop/D3-drained states | Text pins over `dxgk.rs:3667-3716` and `:7773-7795`; caps-offset layout test; model transition vectors for `SetPowerD1/D2` if added; grep pin: no stale "no BAR poke" wording |
| P5 | **ASPM/AER read-only decoders (pure model).** ASPM capabilities/control word decoder recording negotiated level; AER capability/status word decoder classifying correctable/nonfatal/fatal for logging only. Zero register writes, zero new DDIs | Host unit tests over synthetic register words (all ASPM levels, each AER class, malformed lengths); grep pin: no `PCI_EXPRESS_LINK_CONTROL` write path, no secondary-bus-reset selection (`pci.rs:306-323` unchanged) |
| P6 | **De-singleton or demote the admin active pointer.** Key `ACTIVE_ADAPTER_CTX` (`admin.rs:40`) by per-context LUID (`dxgk.rs:1817-1818`), or re-document it as last-started diagnostic-only (Q8 ruling first) | Two-context host harness: start A, start B, clear A → B still reported; audit script pass |
| P7 | **Stop/reset ordering pins + GPU-step assertion in KMD log path** (h4 C4/C5): `stop_trace` phase order = model teardown order; TDR retire-before-announce; surprise `gpu_steps=0` asserted at the seat, not only in core tests | Text pins RED if a phase is hoisted/dropped (mutant-checked) |
| P8 | **Authoritative flip (largest, last, h4 C7).** Model decides; `BadTransition` blocks with the verified NTSTATUS mapping (Q7); D3 executes or explicitly pins-sufficient the poller/kick drain. Precondition: pin the IRQL/return table from the cited pages (§9) — SetPowerState/Reset/Restart `PASSIVE_LEVEL` ("should be made pageable" where stated), FState `<=DISPATCH_LEVEL`, surprise `PASSIVE_LEVEL` + level-zero, Acquire `<=APC_LEVEL`; SetPowerState returns bounded to `NT_SUCCESS`-passing values | Full offline gates on the exact SHA; KMD-lane Windows gate before any landing claim — never from this spec |

LDA work is intentionally **not** in this ranking: it needs a caps
design (VA-bit-count clamp, per-physical queries, logical-adapter
CreateDevice) plus a two-same-vendor-GPU VM run to mean anything.
Sequencing it before P1–P8 would put the largest claim on the
weakest evidence.

## 8. OPEN questions (never guessed)

- **Q1.** Does dxgkrnl ever send D1/D2 to a display adapter, and if
  so must the seat save context (Learn §1.1), logged-deny-while-
  returning-SUCCESS, or go D3-equivalent? Decides P4.
- **Q2.** Once `NumPowerComponents=0` and `SupportRuntimePowerManagement`
  stays 0 (§1.3), is the absent F-state slot (`dxgk.rs:1038`,
  unassigned) contract-complete, or must an explicit deny handler be
  installed (h4 C6)? Verify on the F-state page (§10 URL list)
  before touching the table.
- **Q3.** Hibernate/fast-startup resume *is* SetPowerState D0 with
  `DeviceUid == DISPLAY_ADAPTER_HW_ID` (§§1.1, 2.2) — settled. What
  remains: (a) is the vblank chain live at that D0 (making the
  overwrite at `dxgk.rs:3703-3713` state-destroying) or drained;
  (b) KMD-lead ruling on the Acquire must/should/optional spread
  (§1.1) and its `<=APC_LEVEL` seat inside a handler that currently
  raises to DISPATCH under `state_lock` (`dxgk.rs:3692`). Decides P4.
- **Q4.** Does Windows expose any supported per-driver ASPM/L1-substate
  control beyond `pci.sys` arbitration (§3)? Assumed no; verify
  against the Link Control register page before any ASPM write design.
- **Q5.** Should correctable-AER rate ever gate anything (§4.2)?
  Recommendation: evidence only. Human ruling required.
- **Q6.** Should StartDevice drive model `StartDevice→StartComplete`
  (`power_lifecycle_model.rs:42-43`), or is `reset_for_restart` the
  intended anchor (h4 §5)? Decides P1/P2 harness shape.
- **Q7.** Model-error → NTSTATUS mapping for the authoritative flip
  (h4 §6). No numeric value is asserted anywhere in this spec.
- **Q8.** Admin active-adapter pointer: LUID-keyed map vs documented
  last-started diagnostic (§6.2). Decides P6.
- **Q9.** D3 drain sufficiency: is submit-gate flip + vblank drain
  enough, or must the poller/kick drain on D3 (h4 §1/§8.5)? Needs
  KMD-lead ruling plus `docs/STOP_DEVICE_LATENCY.md` evidence.
- **Q10.** Surprise removal: set `SupportSurpriseRemovalInHibernation`
  (offset pinned from the WDK `DXGK_DRIVERCAPS` layout, not guessed)
  and audit the level-zero `state_lock` path (`dxgk.rs:7785`), or
  keep the handler unreachable-by-design and say so? Decides P4(a).

## 9. Not verified

- No VM run, no hardware run, no sleep/resume cycle was executed for
  this spec. Every hardware-adjacent sentence is `[A]` (static) or a
  cited public contract; host tests cited were read, not re-run here.
- IRQL/return contracts pinned from the cited pages' Requirements
  tables (§10), not left wholesale OPEN: StartDevice/StopDevice/
  RemoveDevice/SetPowerState/ResetFromTimeout/RestartFromTimeout at
  `PASSIVE_LEVEL` (Restart "should be made pageable"),
  `SetPowerComponentFState` at `<=DISPATCH_LEVEL` + zero-level,
  NotifySurpriseRemoval at `PASSIVE_LEVEL` + level-zero, Acquire at
  `<=APC_LEVEL`. Returns: SetPowerState bounded to `NT_SUCCESS`-
  passing values (§1.1); FState `STATUS_INVALID_PARAMETER` on
  failure (§1.3); surprise per-type table (§4.1); Restart failure
  bugchecks (§4.1). Numeric NTSTATUS *values* beyond those the pages
  name are still not asserted; the in-tree `lock_raise_to_dpc` scopes
  (`dxgk.rs:3692`, `:7785`) must be re-checked against these entry
  IRQLs at P4/P8 — the surprise scope in particular sits inside a
  level-zero callback (§4.2).
- D3cold/RTD3, ASPM enablement, AER recovery beyond FLR, LDA
  formation, and two-adapter admin reporting are all **unimplemented**
  (§§2–4, §6); their absence is documented, not papered over.

## 10. Microsoft Learn URLs cited

Accessed 2026-12-14 for this spec (public pages only):

- DEVICE_POWER_STATE: https://learn.microsoft.com/en-us/windows-hardware/drivers/ddi/wdm/ne-wdm-_device_power_state
- DXGKDDI_SET_POWER_STATE: https://learn.microsoft.com/en-us/windows-hardware/drivers/ddi/dispmprt/nc-dispmprt-dxgkddi_set_power_state
- POWER_ACTION: https://learn.microsoft.com/en-us/windows-hardware/drivers/ddi/wdm/ne-wdm-power_action
- Threading and Synchronization Level Three: https://learn.microsoft.com/en-us/windows-hardware/drivers/display/threading-and-synchronization-third-level
- Device Power States (D3hot/D3cold): https://learn.microsoft.com/en-us/windows-hardware/drivers/kernel/device-power-states
- Supporting D3cold in a Driver: https://learn.microsoft.com/en-us/windows-hardware/drivers/kernel/supporting-d3cold-in-a-driver
- GPU Power Management of Idle States and Active Power: https://learn.microsoft.com/en-us/windows-hardware/drivers/display/gpu-power-management-of-idle-and-active-power
- DXGKDDISETPOWERCOMPONENTFSTATE: https://learn.microsoft.com/en-us/windows-hardware/drivers/ddi/d3dkmddi/nc-d3dkmddi-dxgkddisetpowercomponentfstate
- System Power States: https://learn.microsoft.com/en-us/windows-hardware/drivers/kernel/system-power-states
- _SYSTEM_POWER_STATE: https://learn.microsoft.com/en-us/windows-hardware/drivers/ddi/wdm/ne-wdm-_system_power_state
- IRP_MN_SET_POWER: https://learn.microsoft.com/en-us/windows-hardware/drivers/kernel/irp-mn-set-power
- Delivering a great startup and shutdown experience: https://learn.microsoft.com/en-us/windows-hardware/test/weg/delivering-a-great-startup-and-shutdown-experience
- PCI_EXPRESS_LINK_CAPABILITIES_REGISTER: https://learn.microsoft.com/en-us/windows-hardware/drivers/ddi/miniport/ns-miniport-_pci_express_link_capabilities_register
- _PCI_EXPRESS_LINK_CONTROL_REGISTER: https://learn.microsoft.com/en-us/windows-hardware/drivers/ddi/ntddk/ns-ntddk-_pci_express_link_control_register
- Error Source Discovery (WHEA): https://learn.microsoft.com/en-us/windows-hardware/drivers/whea/error-source-discovery
- _WHEA_ERROR_SOURCE_DESCRIPTOR: https://learn.microsoft.com/en-us/windows-hardware/drivers/ddi/ntddk/ns-ntddk-_whea_error_source_descriptor
- WHEA_PCIEXPRESS_ERROR_SECTION: https://learn.microsoft.com/en-us/windows-hardware/drivers/ddi/ntddk/ns-ntddk-_whea_pciexpress_error_section
- PCI_EXPRESS_AER_CAPABILITY: https://learn.microsoft.com/en-us/windows-hardware/drivers/ddi/miniport/ns-miniport-_pci_express_aer_capability
- Error Records (WHEA): https://learn.microsoft.com/en-us/windows-hardware/drivers/whea/error-records
- Working with GUID_DEVICE_RESET_INTERFACE_STANDARD: https://learn.microsoft.com/en-us/windows-hardware/drivers/kernel/resetting-and-recovering-a-device
- _DEVICE_RESET_INTERFACE_STANDARD: https://learn.microsoft.com/en-us/windows-hardware/drivers/ddi/wdm/ns-wdm-_device_reset_interface_standard
- DXGKDDI_RESETFROMTIMEOUT: https://learn.microsoft.com/en-us/windows-hardware/drivers/ddi/d3dkmddi/nc-d3dkmddi-dxgkddi_resetfromtimeout
- DXGKDDI_RESTARTFROMTIMEOUT: https://learn.microsoft.com/en-us/windows-hardware/drivers/ddi/d3dkmddi/nc-d3dkmddi-dxgkddi_restartfromtimeout
- DXGKDDI_NOTIFY_SURPRISE_REMOVAL: https://learn.microsoft.com/en-us/windows-hardware/drivers/ddi/dispmprt/nc-dispmprt-dxgkddi_notify_surprise_removal
- _DXGK_SURPRISE_REMOVAL_TYPE: https://learn.microsoft.com/en-us/windows-hardware/drivers/ddi/dispmprt/ne-dispmprt-_dxgk_surprise_removal_type
- DXGKCB_ACQUIRE_POST_DISPLAY_OWNERSHIP: https://learn.microsoft.com/en-us/windows-hardware/drivers/ddi/dispmprt/nc-dispmprt-dxgkcb_acquire_post_display_ownership
- Plug and Play in WDDM 1.2 and Later: https://learn.microsoft.com/en-us/windows-hardware/drivers/display/plug-and-play--pnp--start-and-stop-cases
- Seamless State Transitions in WDDM 1.2 and Later: https://learn.microsoft.com/en-us/windows-hardware/drivers/display/seamless-state-transitions-in-wddm-1-2-and-later
- DXGKDDI_START_DEVICE: https://learn.microsoft.com/en-us/windows-hardware/drivers/ddi/dispmprt/nc-dispmprt-dxgkddi_start_device
- DXGKDDI_STOP_DEVICE: https://learn.microsoft.com/en-us/windows-hardware/drivers/ddi/dispmprt/nc-dispmprt-dxgkddi_stop_device
- Linked Display Adapter: https://learn.microsoft.com/en-us/windows-hardware/drivers/display/linked-display-adapter
- DXGKDDI_QUERYADAPTERINFO: https://learn.microsoft.com/en-us/windows-hardware/drivers/ddi/d3dkmddi/nc-d3dkmddi-dxgkddi_queryadapterinfo
- DXGK_PHYSICAL_MEMORY_CAPS: https://learn.microsoft.com/en-us/windows-hardware/drivers/ddi/d3dkmddi/ns-d3dkmddi-dxgk_physical_memory_caps






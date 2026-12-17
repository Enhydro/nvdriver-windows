# INF packaging review: `nvdriver_wddm.inf` vs public Microsoft requirements

Evidence tag: `[A]` static review (no VM, no GPU, no Windows run).
Base: `main` @ `53cb4966`. Reviewed files:
`packaging/inf/nvdriver_wddm.inf` (282 lines),
`docs/INF_PCI_COVERAGE.md`, `tools/package_driver.ps1`,
`tools/test_sign.ps1`, `tools/stage_umd_inf.py`,
`tools/check_inf_hygiene.py`, `tools/gen_inf_pci_ids.py`,
`docs/UMD_HANG_AUDIT.md`, `src/nvidia/src/hardware.rs`.

> **Pinned-probe warning (binding).** This review **does not change**
> `packaging/inf/nvdriver_wddm.inf`. The tracked template's SHA-256
> at base `53cb4966` is
> `904cb9747cb53e3727f7a999658802e866d595e21878465a141e7f0bd678d856`
> (verified this session; also recorded in
> `docs/STAGE_B_FLIP_WIRING_PLAN.md:1136`). Every corrected-INF text
> below is a **proposal diff in this document only**. Applying any of
> it changes the probe package hash and therefore needs an explicit
> orchestrator decision + re-pin + re-sign of the `.cat`. Do not
> apply by accident.

## Method and limits

- Public Microsoft Learn docs only (URLs inline). No proprietary
  NVIDIA INF, binary, header, or decompilation was consulted; the
  clean-room rule in `AGENTS.md` applies to this review itself.
- Local checks re-run read-only: `tools/check_inf_hygiene.py`
  (5/5 PASS), `tools/gen_inf_pci_ids.py --check`
  (`in_inf=95 in_core=95 missing=0 extra=0`), plus a local parse
  confirming 95 model keys and 100 `[Strings]` definitions
  (95 `*_DESC` + 5 general: `ProviderName`, `DiskName`,
  `ServiceDesc`, `AdapterDesc`, `ChipDesc`), zero
  missing/orphan/duplicate string keys.
- `infverif.exe` / `inf2cat.exe` cannot run on this Linux host, so
  findings that need the Windows INF parser are marked
  "verify with InfVerif on the VM builder" rather than claimed
  proven. Nothing here is `[V]` on Windows.

## What is correct (static review `[A]`; no InfVerif run)

- `[Version]` (`:5-12`): `Signature="$WINDOWS NT$"` (required
  value, case-insensitive), `Class=Display` +
  `ClassGUID={4d36e968-e325-11ce-bfc1-08002be10318}` (the
  system-defined Display class GUID), `Provider=%ProviderName%`,
  undecorated `CatalogFile=nvdriver_wddm.cat` (acceptable: one
  catalog for the whole package), `PnpLockdown=1`.
  <https://learn.microsoft.com/en-us/windows-hardware/drivers/install/inf-version-section>
  <https://learn.microsoft.com/en-us/windows-hardware/drivers/display/installing-display-miniport-and-user-mode-display-drivers>
- `DriverVer=12/06/2026,20.0.16.2171` (`:10`): valid
  `mm/dd/yyyy,w.x.y.z` form, real date, every component `< 65535`,
  non-zero. See F7 for the operational caveat.
  <https://learn.microsoft.com/en-us/windows-hardware/drivers/install/inf-driverver-directive>
- `[Manufacturer]` decoration `NTamd64.10.0...17763` (`:25,27`):
  syntactically correct OS-range decoration (x64, build ≥ 17763 =
  Windows 10 1809), matching the WDDM 2.1+ "different OS install
  section" requirement.
  <https://learn.microsoft.com/en-us/windows-hardware/drivers/install/inf-models-section>
- Software settings under the DDInstall section via `AddReg`
  (`:143,148-158`) with `HKR` roots → PnP software key, as required
  for Vista+.
  <https://learn.microsoft.com/en-us/windows-hardware/drivers/display/adding-software-registry-settings>
- Service install (`:170-179`): `AddService` flag `0x2`
  (`SPSVCINST_ASSOCSERVICE`, exactly one associated service),
  `ServiceType=1` (`SERVICE_KERNEL_DRIVER`), `StartType=3`
  (`SERVICE_DEMAND_START`, correct for a PnP function driver not
  required at boot), `ServiceBinary=%13%\nvdriver_wddm.sys`.
  <https://learn.microsoft.com/en-us/windows-hardware/drivers/install/inf-addservice-directive>
- `DefaultDestDir=13` (`:15`): run-from-DriverStore for the KMD,
  recommended for Windows 10 1709+.
  <https://learn.microsoft.com/en-us/windows-hardware/drivers/install/inf-destinationdirs-section>
  <https://learn.microsoft.com/en-us/windows-hardware/drivers/develop/run-from-driver-store>
- `[SourceDisksNames]`/`[SourceDisksFiles]`/`CopyFiles` are
  internally consistent; the hygiene gate's `copyfiles` check
  passes and no proprietary `.sys/.dll/.bin/.fw` file is *copied*.
- MSI keys (`:163-168`) use the standard
  `Interrupt Management\MessageSignaledInterruptProperties`
  shape. No finding beyond the provenance wording in F9.

## Findings

Severity: **HIGH** = can hang/fail a boot or mis-claim hardware;
**MED** = wrong behaviour on a supported path or packaging trap;
**LOW** = hygiene/maintainability.

### F1 — HIGH — Tracked INF ships stock NVIDIA UMD names it does not contain

- Where: `packaging/inf/nvdriver_wddm.inf:155-157`.
- Evidence: `InstalledDisplayDrivers="nvwgf2umx"×4`,
  `UserModeDriverName="nvwgf2umx.dll"×4`,
  `OpenGLDriverName="nvoglv64.dll"`; `CopyFiles` (`:142-146`)
  copies only `nvdriver_wddm.sys`. Eight `nvwgf2umx` tokens and
  one `nvoglv64` token in the file (counted this session).
- Why it is wrong: Microsoft requires the named UMD DLL to be
  copied by the INF into System32 (bare-name form) or, for
  run-from-DriverStore, named by full `%13%\...` path
  (<https://learn.microsoft.com/en-us/windows-hardware/drivers/display/loading-a-user-mode-display-driver>,
  <https://learn.microsoft.com/en-us/windows-hardware/drivers/display/wddm-2-1-features>).
  Here the names are neither shipped nor ours. Two failure modes,
  both already analysed in `docs/UMD_HANG_AUDIT.md` H3 (`:87-96`):
  (a) a stock UMD left on the VM loads and speaks NVIDIA-private
  formats to our KMD; (b) no such DLL exists → the #160 dwm
  crash-loop precedent (`UMD_HANG_AUDIT.md:21-29`). It also breaks
  the clean-room intent: a fresh clone's INF *references*
  proprietary payloads by name even though it copies none.
- Why the gate did not catch it: `tools/check_inf_hygiene.py`
  deliberately exempts `AddReg`-target sections from the
  clean-room filename scan (`:22-29,202-211`), so 5/5 PASS is
  compatible with F1. The exemption is documented, but it means
  "hygiene PASS" must never be quoted as "INF references no stock
  binaries".
- Fix (proposal in §3): delete `:155-157` for the no-UMD probe
  package (DWM falls back to the Microsoft Basic Render Driver;
  `UMD_HANG_AUDIT.md:165-195` reaches the same conclusion), or
  keep the staged rewrite to *our* `nvdriver_umd64.dll` via
  `tools/stage_umd_inf.py` and never package the tracked text
  verbatim. Decide at package time, not in the tracked template.

### F2 — HIGH — `FeatureScore=CF` is not a documented value

- Where: `packaging/inf/nvdriver_wddm.inf:141` (comment `:140`).
- Evidence: Microsoft prescribes `F6` for vendor-supplied WDDM
  drivers, `F8` for in-box WDDM, `FC` for the Windows 2000 display
  model; the display class installer keys install eligibility and
  driver rank off this directive on Windows 7+.
  <https://learn.microsoft.com/en-us/windows-hardware/drivers/display/setting-the-driver-feature-score>
  `CF` matches none of the three (it reads as the two hex digits
  transposed). This review cannot run InfVerif here, so treat
  "class installer rejects/misranks" as the risk to falsify on the
  VM builder, not as proven boot failure.
- Fix: `FeatureScore=F6` (vendor WDDM). One-line change; include
  in the §3 diff. Verify with InfVerif (`/w` = error level)
  before re-pinning the probe hash.

### F3 — HIGH — 95 PCI IDs are claimed; only GA104 is display-modelled

- Where: models `:29-137`; coverage claim
  `docs/INF_PCI_COVERAGE.md:14-18` (95/95, 0 missing, 0 extra).
- Evidence (layered, `[A]`):
  1. *Admission parity* `[V]`: the INF's 95 IDs exactly equal the
     core's two admission tables combined — `PRODUCTS`
     (`src/nvidia/src/hardware.rs:44`, 81 entries) plus
     `CMP_UNLOCK_PRODUCTS` (`:505`, 14 entries);
     `admit_pci_device` (`:593`) searches both. Combined
     breakdown (parse-verified): Maxwell1 5, Maxwell2 7,
     Pascal 14, Volta 9, Turing 13, Ampere 20, Ada 11, Hopper 4,
     Blackwell1 3, Blackwell2 8, Rubin 1; routes: PreGsp 35,
     BothGsp 44, GspOnly 16. `gen_inf_pci_ids.py --check` guards
     this equality. This part is real and good.
  2. *Functional modelling* `[A]`: family-level pure models exist
     (engine classes, IRQ trees, GMMU v1/v2/v3, channels), but the
     display/EVO hardware path — method streams
     (`evo_method_stream.rs`: "GA104 C67D/C67E"), ctxdma, head
     readback (`head_readback.rs`: "for GA104 (Ampere)"),
     first-modeset — is GA104-scoped, with GA104 =
     `10DE:2484` (RTX 3070) as the only GA104 SKU modelled
     (`rmapi/mod.rs:112`, `controls.rs:236-244`). No per-device
     VM proof exists for the other 94 IDs, gates 1–6 notwithstanding.
  3. *GSP-only subset*: Hopper/Blackwell/Rubin (16 IDs,
     `Route::GspOnly`) cannot start without GSP firmware, which
     the package does not ship (clean-room: firmware comes from
     the user's own system at runtime). Matching them in PnP
     installs a KMD that can only fail on that device; `[A]`
     inference (no PnP fallback rule cited here): that match
     also displaces the inbox Basic Display fallback.
- The brief's rule ("no ID may be claimed unless the core models
  that device", GA104 `2484` first) is therefore **not met** by
  the tracked template, even though the narrower
  admission-parity rule in `INF_PCI_COVERAGE.md` is met. The
  coverage doc's numbers are correct; reading them as "95
  supported GPUs" would be an over-claim. (Documentation
  suggestion: rename the metric in prose to "admission-table
  parity", keep the numbers.)
- Fix: probe INF claims `PCI\VEN_10DE&DEV_2484` first and, until
  per-arch VM proof lands, only that ID (the two GA104 CMP IDs
  `220A/220C` name headless mining cards; claiming a display
  driver for them needs its own justification). Expand one
  architecture at a time behind the existing hw-gate
  deny-by-default posture. The full 95-ID block belongs in a
  gated release INF, generated by `gen_inf_pci_ids.py`, not in
  the disposable-probe template.

### F4 — MED — Staged-UMD path uses DIRID 11 + bare names, not run-from-DriverStore

- Where: `tools/stage_umd_inf.py:191-207` (UMD → DIRID 11 =
  System32), `:233-244` (registry ← bare `nvdriver_umd64.dll`
  ×4); `tools/package_driver.ps1:55-66` invokes it.
- Evidence: Microsoft's WDDM 2.1+ pattern copies KMD and UMD
  binaries to DIRID 13 and registers full `%13%\name.dll` paths
  in `UserModeDriverName`/`UserModeDriverNameWow`
  (<https://learn.microsoft.com/en-us/windows-hardware/drivers/display/wddm-2-1-features>,
  <https://learn.microsoft.com/en-us/windows-hardware/drivers/develop/run-from-driver-store>).
  The stager's own comment (`stage_umd_inf.py:10-15`) explains the
  System32 choice as a loader-search workaround. `[A]` That may
  be necessary for the D3D runtime's bare-name `LoadLibrary`, but
  it is undocumented against Microsoft guidance and puts the UMD
  outside the DriverStore copy-on-write/PnpLockdown story.
- Fix (needs VM evidence either way): try DIRID 13 +
  `%13%\nvdriver_umd64.dll` registration first; keep DIRID 11
  only with a recorded VM result showing the runtime will not
  load the full path. Do not change silently — this is exactly
  the class of change that re-pins the probe hash (F1 interplay).

### F5 — MED/LOW — No `*Wow` registry values; x64-only story unstated

- Where: `:151-158` (no `UserModeDriverNameWow`,
  `OpenGLDriverNameWow`).
- Evidence: the 4-slot `UserModeDriverName` form encodes
  (9, 10, 11, Wow-era) slots per Microsoft
  (<https://learn.microsoft.com/en-us/windows-hardware/drivers/display/enabling-support-for-the-direct3d-version-11-ddi>);
  WoW values are only required when a 32-bit UMD is shipped. The
  package ships no UMD at all (tracked) / x64-only (staged), so
  absence is *consistent* — but nothing in the INF or coverage
  doc says "x64-only, no WoW payload", and a future 32-bit UMD
  added without Wow values would silently not load in 32-bit
  processes.
- Fix: one comment line in the INF (`; x64-only package: no
  UserModeDriverNameWow until a 32-bit UMD ships`) or add the
  Wow values when a Wow DLL exists. LOW unless a Wow UMD is
  planned, then MED.

### F6 — MED — `inf2cat /os:10_VB_X64` does not cover the INF's OS floor

- Where: `tools/package_driver.ps1:111`.
- Evidence: the models section admits build ≥ 17763 (1809), but
  the catalog is generated for a single later OS token
  (`10_VB_X64` = Win10 2004/20H2–22H2 x64). Microsoft: an
  undecorated `CatalogFile=` catalog "applies to the entire
  driver package" **for the OS versions listed in `/os`** — the
  signed scope is exactly that list, nothing wider
  (<https://learn.microsoft.com/en-us/windows-hardware/drivers/devtest/inf2cat>).
  `[A]` So the risk is not validation on every admitted OS; it
  is the opposite — the single-token catalog silently narrows
  the signed scope to VB-era-and-listed builds vs the INF's
  ≥17763 floor (1809–1909 installs sit outside the `/os` list),
  and narrows what was actually signability-tested.
- Fix: pass the full admitted list from the current token
  table — `/os:10_RS5_X64,10_19H1_X64,10_VB_X64,10_CO_X64,10_NI_X64,10_GE_X64,10_25H2_X64`
  (add `ServerRS5_X64`/`ServerFE_X64`/`Server2025_X64` if Server
  is in scope) — or decorate `CatalogFile` per platform.
  (<https://learn.microsoft.com/en-us/windows-hardware/drivers/devtest/inf2cat>)
  Re-verify token names against the installed kit before
  signing; do not carry guessed tokens into a signed package.

### F7 — MED — `DriverVer` version does not encode any valid WDDM segmentation; date must move with every package change

- Where: `:10` (`DriverVer=12/06/2026,20.0.16.2171`).
- Evidence (versioning): for display drivers the version is
  **not** free-form. Microsoft requires
  `AA.BB.CCCCC.DDDDD` where AA = driver-model version of the
  most capable device in the INF (20 = WDDM 2.0, 21 = WDDM 2.1
  in the published table), BB (WDDM 1.2+) = highest D3D Feature
  Level (17 = FL 11_0, 18 = 11_1, 19 = 12_0, 20 = 12_1, 21 =
  12_x), and INF/.sys/.dll file versions must match; an HLK
  playlist test enforces this for Win10 >10586 / WDDM 2.1+.
  <https://learn.microsoft.com/en-us/windows-hardware/drivers/display/wddm-2-1-features>
  Current `20.0.…` therefore encodes AA=20 (WDDM 2.0) with
  **BB=0, which matches no Feature Level row** — while the INF
  header (`:1`) and service description (`:184`) claim
  "WDDM 3.3", and the KMD base reports `DXGKDDI_WDDMv2_6`
  (`kernel-wddm/src/dxgk.rs:4280-4281`). `[A]` The version
  number contradicts the driver-model story in three places;
  pick the AA/BB that match the caps actually reported and
  stamp them into INF *and* `.sys` together. (An earlier
  draft suggested a neutral `1.0.<build>.0` scheme — withdrawn:
  AA=1 fits no display row and would fail the pattern above.)
- Evidence (date/process):
  <https://learn.microsoft.com/en-us/windows-hardware/drivers/install/inf-driverver-directive>:
  the date "must be the most recent date of any file in the
  driver package"; Inf2Cat's own docs repeat that a current
  stamp is required for replacement installs
  (<https://learn.microsoft.com/en-us/windows-hardware/drivers/install/using-inf2cat-to-create-a-catalog-file>).
  Any fix from F1–F6 also invalidates the existing signed `.cat`
  (single-byte INF change invalidates the signature:
  <https://learn.microsoft.com/en-us/windows-hardware/drivers/install/catalog-files>),
  so date **and** version must bump together with re-catalog +
  re-sign. MED as process (LOW only if this INF were never
  re-signed — it must be, per F6).
- Fix: choose AA/BB from the WDDM-versioning table to match
  the `WDDMVersion`/FL caps the KMD actually reports (verify
  on the VM; do not copy the "3.3" prose claim), keep
  CCCCC.DDDDD as the vendor build counter, stamp date+version
  at packaging time (`stampinf` or scripted bump in
  `package_driver.ps1`) across INF and `.sys` together, never
  hand-edited once per epoch.

### F8 — LOW — `ErrorControl=0` hides load failure; `LoadOrderGroup=Video` is unneeded for PnP

- Where: `:177-178`.
- Evidence: `ErrorControl=0` (`SERVICE_ERROR_IGNORE`) means a
  KMD that fails to load produces no user-visible warning;
  Microsoft's service-install example uses `1`
  (`SERVICE_ERROR_NORMAL`)
  (<https://learn.microsoft.com/en-us/windows-hardware/drivers/install/inf-addservice-directive>).
  `LoadOrderGroup` "is unnecessary for devices with WDM drivers
  or for exclusively PnP devices" per the same page.
- Fix: `ErrorControl=1`; drop `LoadOrderGroup` (or keep with a
  comment citing a legacy dependency). Note `ErrorControl=0`
  is a documented legal value — `=1` is alignment with
  Microsoft's service-install examples, not an InfVerif
  expectation; still verify with InfVerif on Windows.

### F9 — LOW/MED — Provenance comments cite the proprietary INF

- Where: `:2` ("Audited against 621.47 nv_dispi.inf…"), `:24`,
  `:140`, `:164` ("matching 621.47…").
- Evidence: the file's own header (`:1-3`) claims clean-room
  authorship "without copying any proprietary NVIDIA INF
  entries", but the body comments present derivation from a
  specific proprietary INF as the authority. Under the repo's
  clean-room rule the INF must read as our own text justified by
  public Microsoft docs and our own observations. `[A]` Product
  *names* in `[Strings]` (facts keyed by PCI ID, suffixed
  `(nvdriver-windows)`) are not a problem; authority-by-proprietary-INF
  comments are.
- Fix: reword to "shaped per Microsoft Learn display-INF
  documents; values verified on disposable VM boots" (no `[V]`
  claim until a boot records them). Included in §3.

### F10 — LOW — No upgrade `DelReg`; optional software keys absent

- Where: DDInstall `:139-143` (only `CopyFiles`/`AddReg`).
- Evidence: Microsoft best practice pairs `AddReg` with `DelReg`
  cleanup for upgrades and lists common software keys
  (`VgaCompatible`, `Acceleration.Level`, `CapabilityOverride`)
  as supported-but-optional
  (<https://learn.microsoft.com/en-us/windows-hardware/drivers/display/adding-software-registry-settings>).
  Absence is legal; stale values from a previous install are the
  risk.
- Fix: add a `DelReg` section removing our own prior keys when
  the upgrade path matters; otherwise record "fresh-install-only
  probe package" in the INF header. LOW for a disposable VM.

### F11 — MED (tooling) — `test_sign.ps1` alone cannot produce an installable package

- Where: `tools/test_sign.ps1:31` (signs only the `.sys`);
  contrast `tools/package_driver.ps1:130-139` (signs `.sys` +
  `.cat` + optional CPL/UMD).
- Evidence: PnP validates the package via the signed catalog
  covering INF + copied files
  (<https://learn.microsoft.com/en-us/windows-hardware/drivers/install/catalog-files>);
  a `.sys`-only signature leaves the INF unsigned. `test_sign.ps1`
  also creates the cert in `Cert:\CurrentUser\My` (`:21-27`)
  while `package_driver.ps1` uses `Cert:\LocalMachine\My` with
  `/sm` (`:121-126,137`) — inconsistent privilege expectations
  (LocalMachine needs elevation; failure mode is a late throw).
- Fix: deprecate the standalone signer in favour of
  `package_driver.ps1 -Sign`; if kept, make it sign the `.cat`
  too and align the cert store + subject default
  (`test_sign.ps1` default subject differs from
  `package_driver.ps1:18`).

### F12 — LOW (tooling) — `package_driver.ps1` host-UMD staging path

- Where: `tools/package_driver.ps1:69-94` (`-StageHostUmdData`).
- Evidence: this branch copies host DriverStore NVIDIA companion
  data (`nvcubins.bin`, `nvldumdx.dll`, …) into a gitignored
  staged package and rewrites stock paths into the staged INF.
  It is mutually exclusive with `-IncludeUmd` (`:27-29`, good),
  but it is the one packaging path that *materialises*
  proprietary binaries next to our package. `[A]` Keeping it
  behind an explicit opt-in switch is the right shape; the risk
  is accidental use on the probe path.
- Fix: leave the switch; add a header warning + a gate-script
  assertion that probe packaging never passes it (or prints
  `PACKAGE_HOST_UMD=1` loudly when it does). No behaviour change
  proposed here.

## PCI-ID verdict (summary of F3)

| Layer | Claim | Status |
|---|---|---|
| Admission-table parity (INF ↔ `hardware.rs`) | 95 = 95, 0/0 | **Pass** `[V]` (local rerun) |
| Family pure models (engine/IRQ/GMMU/channels) | per-`ArchFamily` | Present `[A]`, not per-device proof |
| GA104 display modelling (`2484`) | EVO C67D/C67E etc. | **Modelled** `[A]` |
| Other 94 IDs as *supported devices* | — | **Not claimed by evidence**; F3 |

## Corrected INF proposal (diff only — do not apply to the pinned probe)

Safe subset (F1 no-UMD probe form, F2, F8, F9). F3/F4/F6/F7 are
deployment/packaging decisions flagged above and deliberately
**not** folded into this textual diff; F4 in particular needs VM
evidence. Applying even this subset changes the `.inf` hash and
requires a new catalog + signature (F7).

```diff
--- a/packaging/inf/nvdriver_wddm.inf
+++ b/packaging/inf/nvdriver_wddm.inf
@@ -1,6 +1,7 @@
-; Clean-room Windows WDDM 3.3 INF for nvdriver-windows
-; Audited against 621.47 nv_dispi.inf WDDM service/FeatureScore/MSI/UMD registry contract
-; without copying any proprietary NVIDIA INF entries, binaries, or firmware.
+; Clean-room Windows WDDM INF for nvdriver-windows (pure-Rust KMD).
+; Shaped per public Microsoft Learn display-INF documents; no
+; proprietary INF text, binaries, or firmware are included.
+; x64-only package: no UserModeDriverNameWow until a 32-bit UMD ships.
@@ -138,8 +139,8 @@
 [NvDriver_WDDM_Install]
-; FeatureScore CF = WDDM 3.x full display/compute miniport (matches 621.47 nv_dispi.inf)
-FeatureScore = CF
+; Vendor-supplied WDDM driver: F6 per Microsoft display-INF guidance.
+FeatureScore = F6
 CopyFiles    = NvDriver_KMD_CopyFiles
 AddReg       = NvDriver_WDDM_AddReg
@@ -148,13 +149,12 @@
 [NvDriver_WDDM_AddReg]
-; Standard WDDM Display class software keys (zero proprietary binaries bundled;
-; optional UMD delegation paths point to System32/DriverStore if stock UMDs are installed on the VM)
+; Standard WDDM Display-class software keys. No UMD is registered by
+; this package: DWM falls back to the Microsoft Basic Render Driver
+; until the clean-room UMD is staged (tools/stage_umd_inf.py).
 HKR,, HardwareInformation.AdapterString, 0x00000000, %AdapterDesc%
 HKR,, HardwareInformation.ChipType,      0x00000000, %ChipDesc%
 HKR,, HardwareInformation.DacType,       0x00000000, "Integrated RAMDAC"
 HKR,, FeatureTestControl,                0x00010001, 0x00000000
-HKR,, InstalledDisplayDrivers,           0x00010002, "nvwgf2umx","nvwgf2umx","nvwgf2umx","nvwgf2umx"
-HKR,, UserModeDriverName,                0x00010002, "nvwgf2umx.dll","nvwgf2umx.dll","nvwgf2umx.dll","nvwgf2umx.dll"
-HKR,, OpenGLDriverName,                  0x00010002, "nvoglv64.dll"
+HKR,, VgaCompatible,                     0x00010001, 0x00000000
 HKR,, OpenGLVersion,                     0x00010001, 0x00001000
@@ -160,7 +160,7 @@
 [NvDriver_MSI_AddReg]
-; MSI-X / MSI enablement matching 621.47 nv_msiSupport_addreg (MSISupported=1, MessageNumberLimit=1)
+; Standard MSI property keys (MSISupported=1, MessageNumberLimit=1).
@@ -172,9 +172,8 @@
 [NvDriver_Service_Install]
 DisplayName    = %ServiceDesc%
 ServiceType    = 1 ; SERVICE_KERNEL_DRIVER
 StartType      = 3 ; SERVICE_DEMAND_START
-ErrorControl   = 0 ; SERVICE_ERROR_IGNORE
-LoadOrderGroup = Video
+ErrorControl   = 1 ; SERVICE_ERROR_NORMAL
 ServiceBinary  = %13%\nvdriver_wddm.sys
```

Notes on the diff:

- `OpenGLVersion` is kept (harmless with no OpenGL driver
  registered); drop it too if InfVerif flags an orphan. The
  `VgaCompatible` addition is optional — include only if the
  orchestrator wants the documented software-key shape; it is
  the one non-minimal hunk.
- `DriverVer` (`:10`) intentionally unchanged in the diff: bump
  date+version at package time per F7, together with F6's
  Inf2Cat OS list. Stamping it here would just go stale again.
- F3's GA104-only models block is **not** shown as a 94-line
  deletion diff: generate it from `gen_inf_pci_ids.py` output
  (`packaging/inf/generated/pci_ids.proposed.inc`) filtered to
  `DEV_2484` at packaging time, so the tracked template and the
  probe package can diverge deliberately and visibly.

## Future release path (no action taken)

Three rungs, in increasing commitment. Microsoft's comparison:
<https://learn.microsoft.com/en-us/windows-hardware/drivers/dashboard/driver-signing-offerings>

1. **Test-signing (current, VM-only).** Self-signed cert →
   `bcdedit /set testsigning on` in the disposable VM (Secure
   Boot must be disabled; "Test Mode" watermark; every kernel
   image still needs a signature, and with HVCI/Memory
   Integrity on, even test certs must sign the binary).
   <https://learn.microsoft.com/en-us/windows-hardware/drivers/install/the-testsigning-boot-configuration-option>
   Correct for bring-up; loads nowhere else, by design.
2. **Attestation signing (Partner Center).** Microsoft signs
   without HLK testing. Loads on Windows 10+ retail systems
   including Secure Boot / HVCI trusted configurations, but is
   **not** Windows-Certified, cannot go to Windows Update
   retail (CoDev/Test audiences only), and Windows Server
   2016+ refuses attested drivers. Requires an **EV code-signing
   certificate** (hardware-backed) held by the submitter.
   <https://learn.microsoft.com/en-us/windows-hardware/drivers/dashboard/driver-signing-offerings>
3. **HLK/WHQL (Hardware Lab Kit → dashboard → Windows Update).**
   Full compatibility testing; the only route to retail Windows
   Update and to Server. Needs an HLK controller/client rig and
   passing results per OS/architecture. Same Partner Center
   programme; EV cert still required to submit.
   Plus, for Secure-Boot-on *development* testing without
   changing trust policy globally: **preproduction signing** —
   dashboard-signed with the WHQL/WHCP preproduction signature,
   test machines provisioned with the Microsoft test keys via
   `EnableUefiSbTest.exe` (Secure Boot stays on; HVCI/KMCI/UMCI
   remain supported; retail systems not provisioned simply
   refuse the driver).
   <https://learn.microsoft.com/en-us/windows-hardware/drivers/install/preproduction-driver-signing-and-install>

Security-policy implications to plan around, none of which
several current scripts exercise:

- **Secure Boot:** unsigned and test-signed kernel code does
  not load with Secure Boot on (test-signing requires it off,
  or a preproduction-provisioned test DB). Any bare-metal goal
  therefore implies rungs 2–3.
- **HVCI / Memory Integrity:** requires properly signed
  binaries (attestation/HLK trust, or test-signing with
  Secure Boot off for dev); also constrains kernel code
  (no unsigned sections, W^X pages) — a pure-Rust build must
  still pass HVCI compatibility review before rung 2/3 trust
  is useful.
  <https://learn.microsoft.com/en-us/windows-hardware/test/hlk/testref/driver-compatibility-with-device-guard>
- **Driver blocklist (WDAC/App Control recommended rules):**
  enabled by default since Windows 11 22H2 and enforced with
  Memory Integrity; blocks known-vulnerable drivers by hash/
  signer rules. A new unsigned/test-signed driver is blocked
  regardless; a future signed driver could additionally be
  blocklisted if flagged — another reason the release path
  needs a named signer identity (below), not ad-hoc certs.
  <https://learn.microsoft.com/en-us/windows/security/application-security/application-control/app-control-for-business/design/microsoft-recommended-driver-block-rules>

**What the user would need to provide (nothing requested now):**
an EV code-signing certificate on its hardware token; a
Microsoft Partner Center (Hardware Dev Center) account with
driver-submission rights; for WHQL, HLK hardware + lab time;
for preproduction testing, a sacrificial test machine whose
Secure Boot keys may be cleared/re-provisioned. Until those
exist, test-signing inside disposable VMs is the ceiling — and
is sufficient for gates 1–6.

## Verification

Read-only, re-run this session `[A]/[V]` (host, Linux):

```text
python3 tools/check_inf_hygiene.py            # 5/5 PASS (see F1 caveat)
python3 tools/gen_inf_pci_ids.py --check      # in_inf=95 in_core=95
sha256sum packaging/inf/nvdriver_wddm.inf     # 904cb974… (unchanged)
```

Still to run on a Windows builder (not done here): `infverif`
at `/w` level, `inf2cat` with the F6 OS list, and a VM install
of the §3 proposal to confirm F2/F4 behaviour before any
re-pin. No VM, GPU, signing, or host change was made for this
review. `[A]`

At the next package attempt (required before retrying the guest
`pnputil` add-driver stage): run `infverif /v` on the exact packaged
`target\package\nvdriver_wddm.inf` and hash-record the sibling
`target\package\nvdriver_wddm.cat` from the same directory (InfVerif
takes `.inf` files only), set guest SetupAPI `LogLevel` to
`0x2000ffff`, and preserve/capture `%windir%\inf\setupapi.dev.log`
on any non-zero `pnputil /add-driver` exit (e.g. `-536870656` =
`0xE0000100` `ERROR_WRONG_INF_STYLE`). Offline static lint is now
`python3 tools/check_inf_lint.py` (tests:
`tests/parity/test_inf_lint.py`); it cannot prove guest acceptance
by itself. Lint is wired fail-closed into `tools/validate_all.ps1`
(step 5/7, before the `.sys` build) and into the scorecard as parity
check #38 (`inf_lint` in `tools/run_offline_parity_checks.py`, zero
errors enforced with no baseline). `tools/package_driver.ps1` lints
each staged INF copy (plain, `-IncludeUmd`, `-StageHostUmdData`) and
`tools/stage_umd_inf.py` reports lint alongside hygiene; the final
staged copy gets optional `infverif /v` when `infverif.exe` is on
PATH, otherwise printing `[SKIPPED] infverif /v` (never silent). References: [InfVerif](https://learn.microsoft.com/en-us/windows-hardware/drivers/devtest/infverif),
[Running InfVerif from the command line](https://learn.microsoft.com/en-us/windows-hardware/drivers/devtest/running-infverif-from-the-command-line),
[PnPUtil Return Values](https://learn.microsoft.com/en-us/windows-hardware/drivers/devtest/pnputil-return-values),
[Setting SetupAPI Logging Levels](https://learn.microsoft.com/en-us/windows-hardware/drivers/install/setting-setupapi-logging-levels). `[A]`

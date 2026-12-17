# HVCI / VBS compatibility spec for `nvdriver_wddm.sys` `[A]`

**Status: SPEC ONLY `[A]`.** Static analysis of this tree at base
`53cb4966` against public Microsoft Learn pages only. No build was run
for this document, no `.sys` was produced or inspected, and nothing here
is VM- or hardware-verified (`[VM]`/`[H]` absent by construction). Where
a claim needs a built image to settle, it is marked **OPEN**, not
guessed. Line numbers below are at base `53cb4966`.

## 0. Verdict in one paragraph

The load-critical HVCI basics are already right at source and link
level: NX pool via `ExAllocatePool2(POOL_FLAG_NON_PAGED)`, no
executable-pool request anywhere in `kernel-wddm/src`, `/INTEGRITYCHECK`
plus the four gated `DllCharacteristics` bits, and a kernel-only import
allowlist by DLL. The gaps are (a) the PE gate cannot prove the
section-level rules HVCI actually states (no RWX section, page-multiple
section alignment), because it parses sections and import function
names and then checks neither; (b) there is no CFG (`/GUARD:CF`) and no
CET shadow-stack mark (`/CETCOMPAT`) in the link line, so the driver
cannot claim either mitigation and, for kernel-mode hardware-enforced
stack protection, joins the not-marked population that feature exists
to exclude; and (c) DMA remapping is neither opted into in the INF nor
routed through a DMA-adapter interface, which matters only where
Kernel DMA Protection applies (externally exposed PCIe ports). Ranked
offline-provable fixes are in §5; none needs hardware.

## 1. What each platform feature requires of a kernel driver

### 1.1 HVCI (memory integrity) `[A]`

Learn's driver page "Implement Memory Integrity Compatible Code"
states the driver-side contract verbatim:

- opt in to NX by default;
- use NX allocation APIs/flags (`NonPagedPoolNx` in C terms);
- **no section that is both writable and executable**;
- do not directly modify executable system memory;
- no dynamic code in kernel; do not load data files as executable;
- **section alignment is a multiple of `0x1000` (`PAGE_SIZE`)**.

It then lists DDIs "impacted" by memory integrity, including the legacy
pool family (`ExAllocatePoolWithTag`, quota variants, lookaside-list
initializers), `MmAllocateContiguousMemory*`,
`MmMapIoSpace`/`MmMapLockedPages*`, `MmProtectMdlSystemAddress`,
`ZwAllocateVirtualMemory`, `ZwCreateSection`/`ZwMapViewOfSection`
(and `Nt*` aliases), `MmCopyMemory`, and CLFS marshalling. "Impacted"
means those calls behave differently or fail under HVCI unless the NX
contract above is met; it is not a ban list. The current
`POOL_FLAGS` page defines `POOL_FLAG_NON_PAGED=0x40` as "Non paged pool
NX" and the separate `POOL_FLAG_NON_PAGED_EXECUTE=0x80` as the
executable variant — requesting the latter is the allocation-level
equivalent of an RWX section.

### 1.2 VBS `[A]`

Virtualization-based security is a platform property, not a driver
property: the hypervisor hosts a secure kernel in VTL1, isolated from
the VTL0 normal kernel. A driver makes no VBS opt-in call; its
obligations are exactly HVCI's (§1.1) plus the stack-protection
prerequisite in §1.6, both of which require VBS to be on. Conversely,
nothing a driver does can substitute for VBS being enabled.

### 1.3 Signing, Secure Boot, and the vulnerable-driver blocklist `[A]`

Three separate mechanisms, often conflated:

1. **Signature required.** 64-bit Windows loads only signed kernel
   code. With HVCI enabled a test-signed binary still needs *a*
   signature (any test cert with `TESTSIGNING ON`); unsigned is not
   supported. `/INTEGRITYCHECK` (`FORCE_INTEGRITY`) makes the loader
   refuse the image if its signature is absent or invalid, which is
   why the flag must accompany whatever signing path is chosen.
2. **Secure Boot gates the test path.** The `TESTSIGNING` BCD value can
   be protected by Secure Boot policy ("The value is protected by
   Secure Boot policy and cannot be modified"), so test-signing a
   Secure-Boot-on machine means disabling Secure Boot in firmware
   first. Production signing via the Hardware Dev Center / WHQL needs
   no such change. Since April 2026 cross-signed CAs are no longer
   trusted by default for kernel signing; the documented alternatives
   are HDC/WHCP certification or, for platform owners, App Control
   custom kernel signers (policy chained to the Secure Boot PK/KEK,
   Secure Boot must stay on).
3. **Blocklist is by known-bad identity/behaviour, not by maker.**
   The Microsoft recommended driver block rules target drivers with
   known exploitable vulnerabilities, malware behaviour, or
   circumvention of the security model. Since Windows 11 22H2 the
   blocklist is on by default, and it is also enforced under HVCI.
   A new clean-room driver is not on it by hash; the exposure is
   behavioural (e.g. arbitrary-memory primitives), which is a code
   property, not a PE property.

### 1.4 Kernel DMA protection / DMA remapping `[A]`

Kernel DMA Protection uses the IOMMU to block *externally exposed*
PCIe peripherals (Thunderbolt, USB4, CFexpress, user-accessible M.2)
from DMA until sign-in/unlock, **unless** the driver is DMA-remapping
compatible. Compatibility is an explicit opt-in, not an inference:
per-device `HKR,"DMA Management","RemappingSupported",0x00010001,1`
in the INF device section (Windows 24H2+; the legacy per-driver
`DmaRemappingCompatible` key is for ≤23H2), optionally with
`RemappingFlags`. Drivers are expected to perform DMA through the
WDF/WDM/NDIS DMA interfaces so the kernel owns the IOMMU domain.
An internal (non-externally-exposed) GPU on a fixed PCIe slot is
outside this feature's blocking path; an eGPU on Thunderbolt is not.

### 1.5 Control Flow Guard (CFG) `[A]`

Learn's `/guard` page: pass `/guard:cf` to the compiler **and**
`/GUARD:CF` to the linker; `/DYNAMICBASE` is also required. CFG
inserts a check before every indirect call against a compile-time
target bitmap stored in the image (load-config CFG table + FID
table), sets `IMAGE_DLLCHARACTERISTICS_GUARD_CF (0x4000)`, and shows
as "CF Instrumented / FID table present" in `dumpbin /headers
/loadconfig`. Linker flag alone, without compiler instrumentation,
produces no checks. CFG is an exploit mitigation expectation for
kernel code on CFG-aware systems; HVCI itself does not state CFG as a
load requirement. This spec ranks it below the HVCI section rules for
that reason.

### 1.6 CET shadow stacks / kernel-mode hardware-enforced stack protection `[A]`

Kernel-mode Hardware-enforced Stack Protection extends CET shadow
stacks (Intel CET / AMD shadow stacks) to kernel stacks: every `CALL`
pushes a shadow copy, a mismatched `RET` bugchecks. Prerequisites are
Windows 11 22H2+, capable CPU, **VBS and HVCI on**, and the Windows
Security app version named on the page. The feature is **off by
default**; Microsoft maintains a known-incompatible driver blocklist
for it so enabling it does not BSOD machines with non-compatible
drivers. Compat for a user-mode image is the linker mark
`/CETCOMPAT`; Learn's `/CETCOMPAT` page describes marking only (x64,
VS2019+). Two consequences for a kernel driver: (a) an unmarked driver
is not HVCI-blocked — stack protection simply does not cover it or
excludes it via the incompatibility list; (b) claiming coverage
requires both the mark **and** code that never violates shadow-stack
invariants (no return-address rewriting, no cross-stack `RET`
trampolines, unwinding that stays within the compiler's model).
Rust has no `asm!`/`naked` in `kernel-wddm/src` at base (grep-clean),
which removes the commonest violation source, but that is a source
observation, not a marking.

## 2. What the Rust build produces today `[A]`

Link line (`kernel-wddm/build.rs:108-123`, passed as
`rustc-cdylib-link-arg`): `/NODEFAULTLIB /SUBSYSTEM:NATIVE /DRIVER
/ENTRY:DriverEntry /INTEGRITYCHECK /DYNAMICBASE /HIGHENTROPYVA
/NXCOMPAT /OPT:REF /OPT:ICF /MERGE:.edata=.rdata`, plus a version
resource when `rc.exe` is found (`build.rs:104-106`). Build flags
(`tools/build_sys.ps1:16`): `-C target-feature=-avx,-avx2,-fma` and
`/DEBUG:NONE`; release profile is `panic="abort"`, LTO, `codegen-units
= 1` (`kernel-wddm/Cargo.toml`). No `/GUARD:CF`, no `/guard:cf`
equivalent, no `/CETCOMPAT` anywhere in `build.rs`, `Cargo.toml`, or
`build_sys.ps1` (grep-clean at base).

| Requirement (§1) | Evidence at base `53cb4966` | State |
| --- | --- | --- |
| NX pool, non-exec | `POOL_FLAG_NON_PAGED=0x40` (`nt.rs:19`); every call site is `ExAllocatePool2(POOL_FLAG_NON_PAGED, …)` (`admin.rs:228`, `dxgk.rs:1692`, `firmware.rs:113`, `gsp_session.rs:276`, …); `POOL_FLAG_NON_PAGED_EXECUTE` and legacy `ExAllocatePool*` family absent (grep-clean); import is via `defs/ntoskrnl.def:4` | **Met at source**; gate does not prove it (§3) |
| NX mappings for BARs | Only `PAGE_READWRITE (0x04)` / `PAGE_NOCACHE (0x200)` defined (`nt.rs:21-22`); `MmMapIoSpaceEx(..., PAGE_READWRITE\|PAGE_NOCACHE)` at `pci.rs:43`, `PAGE_READWRITE` at `dxgk.rs:5359`, `hw_exec.rs:2521`; no `PAGE_EXECUTE*` constant exists in the crate | **Met at source** |
| No RWX section; section alignment `0x1000` | Nothing in source or `build.rs` sets section characteristics/alignment; outcome is whatever the Rust linker emits by default | **OPEN** — unbuilt here, and ungated (§3) |
| No self-modifying / dynamic code | Imported functions are exactly `kernel-wddm/defs/ntoskrnl.def` + `hal.def` (43 + 2 names); no `MmProtectMdlSystemAddress`, `ZwMapViewOfSection`, `ZwCreateSection`, `MmMapLockedPages*`, `ZwAllocateVirtualMemory` | **Met at source**; gate can prove the negative (§5 R3) |
| Contiguous DMA buffers NX | `MmAllocateContiguousNodeMemory` (`dma.rs:63`) with explicit non-executable `PAGE_READWRITE` (+ optional `PAGE_NOCACHE`/`PAGE_WRITECOMBINE`) and `MM_ANY_NODE_OK`; freed symmetrically with `MmFreeContiguousMemory`. Learn's *MmAllocateContiguousNodeMemory* page states `PAGE_READWRITE` allocates NX memory and that the old `MmAllocateContiguousMemorySpecifyCache*` family is always executable (C30030 bans it). Source pinned by PE-gate tests | **Resolved offline `[A]`/`[V]`** — docs + source pins; buffers are data-only by construction (zero-fill loops `dma.rs:69-82`); Driver Verifier/HLK/VM still needed (`[VM]`/`[H]`) |
| Signature + `FORCE_INTEGRITY` | `/INTEGRITYCHECK` (`build.rs:114`); gate requires the bit (`check_kernel_module.py:116`) | **Met at link level**; actual signing is an operational path (§1.3), never a build flag |
| DMA remapping opt-in | No `RemappingSupported` / `DmaRemappingCompatible` in `packaging/inf/` (grep-clean); no DMA-adapter import; physical addresses come from `MmGetPhysicalAddress` (`dma.rs:84`) and are programmed into GPU engines directly | **Not opted in** — matters only for externally exposed ports (§1.4) |
| CFG | Indirect-call surface is large (DDI/callback tables, e.g. `dxgk.rs:152-905`); no `/guard:cf`, no `/GUARD:CF`; `DLL_CHAR_GUARD_CF` constant exists (`_pe64_reader.py:22`) and is used nowhere | **Absent** |
| CET shadow-stack mark | No `/CETCOMPAT`; no inline asm in `kernel-wddm/src` | **Absent** (not an HVCI load blocker; §1.6) |

## 3. What the PE gate proves today — and the hole `[A]`

`tools/check_kernel_module.py:audit_pe_image` (lines 102–148) checks:
machine `0x8664`, `IMAGE_SUBSYSTEM_NATIVE`, non-zero entry RVA, the
four `DllCharacteristics` bits `DYNAMIC_BASE|HIGH_ENTROPY_VA|
NX_COMPAT|FORCE_INTEGRITY`, import **DLL names** against
`ALLOWED_KERNEL_DLLS` (lines 37–46: `ntoskrnl.exe`, `hal.dll`,
`dxgkrnl.sys`, `netio.sys`, `ksecdd.sys`, `wdmsec.sys`, `fltmgr.sys`,
`cng.sys`), plus disassembly audits (stack ≤1024 B, no
`__chkstk`, no AVX/x87/FP). `tools/_pe64_reader.py` already parses
per-section `name/virtual_size/virtual_address/raw_size/raw_offset/
characteristics` (`PeSection`, lines 25–32; filled at lines 90–98) and
per-DLL import **function names** (lines 100–130) — and
`audit_pe_image` reads neither. `DLL_CHAR_GUARD_CF` is defined
(`_pe64_reader.py:22`) and never asserted.

Consequence, stated as counterexamples the current gate accepts:
a synthetic image with `sections=[]` is the clean fixture itself
(`tests/kernel-module-gate/test_pe_gate_cases.py:44`), so an `.text`
section with `MEM_WRITE|MEM_EXECUTE` passes; an import of
`ntoskrnl.exe!MmProtectMdlSystemAddress` passes (DLL is allowed);
an image with `GUARD_CF` set or clear passes identically. The seven
existing cases (`test_pe_gate_cases.py:60-122`) cover subsystem,
`FORCE_INTEGRITY`, CRT-DLL import, stack size, SIMD/FP, `__chkstk` —
none covers sections, alignment, import functions, CFG, or CET.
So today the gate proves the *link-flag* half of HVCI and none of
the *section* half that Learn's page actually enumerates. R1–R3 in
§5 close exactly that hole with synthetic-image tests; no built
`.sys` is needed to write them.

## 4. Ranked findings

1. **PE gate is blind to RWX sections and section alignment** —
   the two section rules on Learn's HVCI page. Risk: a future
   linker/flag change produces an RWX `.text` or sub-page-aligned
   section that loads fine in a non-HVCI VM and is refused (or
   faults) only under memory integrity. Offline-provable (§5 R1/R2).
2. **Import check is DLL-granular, not function-granular** — the
   reader already extracts function names nobody checks. Risk: an
   HVCI-impacted legacy DDI (legacy pool, `MmProtectMdlSystemAddress`,
   section-mapping) enters via `.def` edit with the gate green.
   Offline-provable (§5 R3).
3. **No DMA-remapping opt-in and no DMA-adapter routing** — for an
   internal-slot GPU this is inert; for a Thunderbolt/M.2-exposed
   GPU under Kernel DMA Protection the device stays blocked until
   unlock. The `phys` hand-off in `dma.rs:84-95` also deserves an
   explicit decision: raw PA programming is the normal GPU model
   under an IOMMU domain the kernel set up for the device, which is
   precisely what the opt-in asserts. INF check is offline (§5 R5);
   the assertion itself must only be made once the routing question
   in §6 Q3 is answered.
4. **CFG absent** — mitigation expectation, not an HVCI load rule.
   Rust/lld-link support for `/GUARD:CF` + compiler instrumentation
   is **OPEN** (§6 Q1); do not add the linker flag alone and claim
   CFG — Learn is explicit both halves are required.
5. **CET shadow-stack mark absent** — not an HVCI load blocker
   (§1.6); becomes relevant only when kernel-mode hardware-enforced
   stack protection is targeted, and then needs the mark plus a
   no-violation audit, not the mark alone. LLD acceptance of
   `/CETCOMPAT` is **OPEN** (§6 Q2). Ranked last deliberately:
   adding it before Q2/Q4 are answered risks an unmarked-but-claimed
   or marked-but-violating driver.
6. **Signing path is operational, not technical debt** — `/INTEGRITYCHECK`
   is set; production load under Secure Boot + HVCI needs HDC/WHQL
   or custom-kernel-signer enrolment (§1.3). Test-signed loads are
   for disposable VMs only, consistent with `AGENTS.md` §2. Nothing
   to gate in PE-land beyond `FORCE_INTEGRITY`, already required.

## 5. Ranked offline-provable steps (PE-gate additions)

Each step is a synthetic-image test in
`tests/kernel-module-gate/test_pe_gate_cases.py` plus the minimal
`audit_pe_image` change; all run without a build or hardware.

- **R1 — Reject writable+executable sections.** In
  `audit_pe_image`, fail if any section has both
  `IMAGE_SCN_MEM_EXECUTE (0x20000000)` and `IMAGE_SCN_MEM_WRITE
  (0x80000000)`; also fail if an executable section lacks
  `MEM_READ` is *not* required — keep scope to the Learn rule.
  Tests: RWX `.text` rejected; RX `.text` + RW `.data` accepted;
  the existing `sections=[]` clean fixture still passes (or give it
  one RX section so the fixture stops modelling an empty image).
- **R2 — Section alignment multiple of `0x1000`.** Extend
  `_pe64_reader.parse_pe64` to expose optional-header
  `SectionAlignment`/`FileAlignment` (PE32+ offsets 32/36 — reader
  currently jumps from `image_base` at +24 to subsystem at +68,
  lines 85–88) and assert: `SectionAlignment ≥ 0x1000`, every
  section `virtual_address % SectionAlignment == 0`, every section
  `virtual_address % 0x1000 == 0`. **Repo policy (stricter than
  Learn's page-multiple statement):** `SectionAlignment` must also
  be a power of two; this is labelled as repo policy in code.
  Tests: misaligned section rejected; aligned accepted.
- **R3 — Import function deny-/allow-list.** Fail on any imported
  function in the HVCI-impacted legacy set that this driver has no
  business importing: `ExAllocatePool`, `ExAllocatePoolWithTag`,
  `ExAllocatePoolWithQuota*`, `ExInitializeNPagedLookasideList`,
  `ExInitializeLookasideListEx`, `MmMapIoSpace`,
  `MmAllocateContiguousMemory`, `MmAllocateContiguousMemorySpecifyCache`,
  `MmAllocateContiguousMemorySpecifyCacheNode`,
  `MmMapLockedPages`, `MmMapLockedPagesSpecifyCache`,
  `MmProtectMdlSystemAddress`, `ZwAllocateVirtualMemory`,
  `ZwCreateSection`, `ZwMapViewOfSection`, `NtCreateSection`,
  `NtMapViewOfSection` (names per §1.1; C30029 bans `MmMapIoSpace`).
  The legacy `MmAllocateContiguousMemory*` / SpecifyCache family is
  denied (always executable per Learn's NodeMemory page and C30030).
  `MmMapIoSpaceEx` and `MmAllocateContiguousNodeMemory` are the
  reviewed NX-correct exceptions (Learn C30029/C30030 prescribe them;
  call sites pin non-executable protections); the audit JSON reports
  every used exception under `reviewed_hvci_import_exceptions`. Test:
  `ntoskrnl.exe!MmProtectMdlSystemAddress` rejected even though the
  DLL is allowed.
- **R4 — Report (initially not require) `GUARD_CF` and load-config
  CFG/CET state.** Parsing the load-config directory is the
  prerequisite for any CFG/CET gate; until Q1/Q2 (§6) are answered,
  add the fields to the JSON report (`guard_cf` from the existing
  constant) with tests pinning current behaviour (absent ⇒ reported
  `false`, still passes). Flip to required only with the build-side
  change that earns it.
- **R5 — INF DMA-remapping check.** Extend the INF hygiene checks:
  warn/fail when neither per-device `RemappingSupported` nor legacy
  `DmaRemappingCompatible` is present, with the value-0 (explicit
  opt-out) case distinct from absent. Pairs with Q3; do not set
  `RemappingSupported=1` until Q3 is answered.
- **R6 — Source tripwire for executable allocations.** A grep-level
  test (same style as existing source audits) failing on
  `POOL_FLAG_NON_PAGED_EXECUTE`, `PAGE_EXECUTE`, `PAGE_EXECUTE_READ`,
  `PAGE_EXECUTE_READWRITE`, `PAGE_EXECUTE_WRITECOPY` anywhere under
  `kernel-wddm/src`, and on `ExAllocatePool` legacy spellings.
  Catches at source what R3 catches at import.

## 6. OPEN questions (do not guess; owner-verified later)

- **Q1 (CFG toolchain).** Does the pinned rustc + linker
  (`rustc-cdylib-link-arg` path in `build.rs:122`) accept
  `/GUARD:CF` and produce a load-config FID table, and what is the
  Rust-side equivalent of compiler `/guard:cf` instrumentation for
  the indirect calls dominating `dxgk.rs` callback tables? Needs a
  build experiment by the build owner; this task ran no builds.
- **Q2 (CET mark encoding).** `/CETCOMPAT` is an MSVC link option;
  whether lld-link (as driven here) accepts it, and where the mark
  lives in the PE (load-config `GuardFlags` vs extended
  characteristics), must be confirmed against a built image and the
  PE specification before R4 can gate on it. Not asserted here.
- **Q3 (DMA routing).** With raw `MmGetPhysicalAddress` PAs
  (`dma.rs:84`) and no DMA-adapter calls, does the kernel place this
  device in an IOMMU domain that makes `RemappingSupported=1`
  truthful, or is an adapter-based allocation required first?
  Answer determines R5's direction. Internal-slot GPUs make this
  non-urgent; externally exposed ports do not.
- **Q4 (shadow-stack invariants).** If CET marking is ever enabled:
  audit exception/unwind paths (`.pdata`/`UNWIND_INFO` from Rust),
  DPC/ISR trampolines, and any `setjmp`-like context switch for
  shadow-stack violations. No inline asm today (grep-clean) is
  necessary, not sufficient.
- **Q5 (default section layout).** What sections/alignment does the
  current Rust link actually emit? Unanswerable offline by task
  constraint (no builds); R1/R2 make the question self-checking the
  moment a built `.sys` exists.
- **Q6 (contiguous-memory NX) — RESOLVED offline `[A]`.** Learn's
  *MmAllocateContiguousNodeMemory function (wdm.h)* page states the
  older `MmAllocateContiguousMemory`, `MmAllocateContiguousMemory-
  SpecifyCache`, and `MmAllocateContiguousMemorySpecifyCacheNode`
  routines are always executable, while `MmAllocateContiguousNodeMemory`
  allocates NX memory when `Protect` is `PAGE_READWRITE` (optionally
  `| PAGE_NOCACHE` or `| PAGE_WRITECOMBINE`). Code Analysis C30030
  names `MmAllocateContiguousMemorySpecifyCache` banned with
  replacement `MmAllocateContiguousNodeMemory`. `dma.rs` now uses the
  NodeMemory allocator and frees with `MmFreeContiguousMemory` per
  its page; source pins cover defs/nt/dma. Runtime Driver Verifier /
  HLK / VM confirmation remains `[VM]`/`[H]` work.

## 7. Microsoft Learn references

Every URL below was fetched or returned by Learn search on
2026-12-14; canonical `en-us` forms are given.

- HVCI driver contract (NX opt-in, no RWX sections, `0x1000`
  alignment, impacted-DDI list):
  <https://learn.microsoft.com/en-us/windows-hardware/drivers/driversecurity/implement-hvci-compatible-code>
- VBS overview (VTL1 secure kernel; HVCI prerequisite context):
  <https://learn.microsoft.com/en-us/windows/security/hardware-security/virtualization-based-security>
- `POOL_FLAGS` (`POOL_FLAG_NON_PAGED=0x40` NX vs
  `POOL_FLAG_NON_PAGED_EXECUTE=0x80`):
  <https://learn.microsoft.com/en-us/windows-hardware/drivers/kernel/pool_flags>
- `ExAllocatePool2` (IRQL/`POOL_FLAG_NON_PAGED` at `DISPATCH_LEVEL`):
  <https://learn.microsoft.com/en-us/windows-hardware/drivers/ddi/wdm/nf-wdm-exallocatepool2>
- `MmAllocateContiguousNodeMemory` (NX via `PAGE_READWRITE`; old
  SpecifyCache family always executable; `MM_ANY_NODE_OK`; free with
  `MmFreeContiguousMemory`; Windows 8+, IRQL <= DISPATCH_LEVEL):
  <https://learn.microsoft.com/en-us/windows-hardware/drivers/ddi/wdm/nf-wdm-mmallocatecontiguousnodememory>
- `MmAllocateContiguousMemorySpecifyCache` (legacy, no Protect arg):
  <https://learn.microsoft.com/en-us/windows-hardware/drivers/ddi/wdm/nf-wdm-mmallocatecontiguousmemoryspecifycache>
- `MmAllocateContiguousMemorySpecifyCacheNode` (legacy, no Protect arg):
  <https://learn.microsoft.com/en-us/windows-hardware/drivers/ddi/wdm/nf-wdm-mmallocatecontiguousmemoryspecifycachenode>
- `MmFreeContiguousMemory` (releases NodeMemory/SpecifyCache family):
  <https://learn.microsoft.com/en-us/windows-hardware/drivers/ddi/wdm/nf-wdm-mmfreecontiguousmemory>
- Code Analysis C30030 (executable-memory warning; bans
  `MmAllocateContiguousMemorySpecifyCache`, prescribes
  `MmAllocateContiguousNodeMemory` with non-executable Protect):
  <https://learn.microsoft.com/en-us/windows-hardware/drivers/devtest/30030-parameter-indicates-executable-memory>
- Kernel DMA Protection (IOMMU blocking of externally exposed
  peripherals without remapping-compatible drivers):
  <https://learn.microsoft.com/en-us/windows/security/hardware-security/kernel-dma-protection-for-thunderbolt>
- DMA remapping opt-in (per-device `RemappingSupported` INF key,
  24H2+; legacy per-driver key):
  <https://learn.microsoft.com/en-us/windows-hardware/drivers/pci/enabling-dma-remapping-for-device-drivers>
- Test-signing (`HVCI` on ⇒ signed binary required; Secure Boot
  protects the BCD value):
  <https://learn.microsoft.com/en-us/windows-hardware/drivers/install/the-testsigning-boot-configuration-option>
- Custom kernel signers (HDC/WHCP standard path; cross-signed CAs
  untrusted by default from April 2026; App Control alternative):
  <https://learn.microsoft.com/en-us/windows/security/application-security/application-control/app-control-for-business/design/custom-kernel-signers>
- Secure Boot overview (firmware signature db; boot only trusted
  software):
  <https://learn.microsoft.com/en-us/windows-hardware/design/device-experiences/oem-secure-boot>
- Microsoft recommended driver block rules (vulnerable-driver
  blocklist; on by default since Win11 22H2; enforced under HVCI):
  <https://learn.microsoft.com/en-us/windows/security/application-security/application-control/app-control-for-business/design/microsoft-recommended-driver-block-rules>
- `/guard` CFG (compiler `/guard:cf` **and** linker `/GUARD:CF`
  both required; `Guard` characteristic + FID table verification):
  <https://learn.microsoft.com/en-us/cpp/build/reference/guard-enable-control-flow-guard?view=msvc-180>
- `/CETCOMPAT` (linker shadow-stack compat mark, x64):
  <https://learn.microsoft.com/en-us/cpp/build/reference/cetcompat?view=msvc-180>
- Kernel Mode Hardware-enforced Stack Protection (CET shadow
  stacks in kernel; VBS+HVCI prerequisites; off by default;
  incompatible-driver blocklist):
  <https://learn.microsoft.com/en-us/windows-server/security/kernel-mode-hardware-stack-protection>

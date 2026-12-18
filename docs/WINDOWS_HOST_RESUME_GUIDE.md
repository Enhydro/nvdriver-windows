# Windows Host Resume Guide (`nvdriver-windows` on a Windows PC) [A]

> Status: static resume guide only — `[A]` (analysis of repo files at base
> `53cb4966cf569c9173dca5abbd30985dfa64c406`, tree per handoff
> `44e00144388f4c98e3b57e12cbfdbf3e49671c46`). No cargo build, VM launch, or
> GPU touch was run to produce this guide. Anything not verifiable in this
> repo (or in the handoff folder named in §8) is marked **OPEN**.
> Read [AGENTS.md](../AGENTS.md) first — its clean-room, safety, and
> evidence-tag rules (§1–§3) apply unchanged on a Windows host.

Sources used: `AGENTS.md`, `CLAUDE.md`, `docs/INSTALL.md`,
`docs/WDK_COMPAT.md`, `docs/KERNEL_COMPAT.md`, `docs/GPU_BRINGUP_GUIDE.md`,
`docs/HOST_SAFETY_PREFLIGHT.md`, `docs/VM_RUN_PROTOCOL.md`,
`tools/validate_all.ps1`, `tools/build_sys.ps1`, `tools/package_driver.ps1`,
`kernel-wddm/build.rs`, `rust-toolchain.toml`, `tools/vfio/*`,
`tools/vmrun/*`, and `/mnt/nvme-intel-1tb/nvdriver-handoff/00_README_HANDOFF_ORCHESTRATOR_A.md`
(handoff README, 2026-12-14).

---

## 1. Two different "resume on Windows" modes — do not conflate them

| Mode | What the Windows PC is | Hardware/VM evidence possible | Repo support |
|---|---|---|---|
| **A. Build/review host only** | Windows PC runs git, rustup/cargo, PowerShell gates, docs, review. No passthrough GPU, no test VM on that PC. | Offline only: `[V]` gates (`cargo test`, PE hygiene). Tag any result `[V]`/`[A]` — never `[VM]`/`[H]`. | **Supported as-is.** `tools/validate_all.ps1` is a Windows PowerShell gate (`AGENTS.md:194`). Handoff README:16 says a Windows instance "can review/plan/verify host-independent things (git bundle, cargo tests on Windows, docs)". |
| **B. Hyper-V DDA lab host** | Windows Hyper-V host assigns a physical GPU to a Windows guest via Discrete Device Assignment (DDA), guest loads test-signed `nvdriver_wddm.sys`. | Would be `[VM]` for the guest — **only if actually run and recorded**. | **OPEN / unproven in this repo.** Hyper-V DDA is *named* as an alternative (`AGENTS.md:138,192`; `docs/GPU_BRINGUP_GUIDE.md:14,24-26`) but there is **no DDA script, device-path procedure, or recorded DDA run** in the repo. See §4.2. |

The current Linux-host setup (QEMU/KVM + `vfio-pci` + two Windows VMs) does
**not** move to a Windows PC: handoff README:15-16 lists the GPUs, VFIO
passthrough, both VM disks (`~/VMs/nvdriver-win`, `~/VMs/nvdriver-dbg`,
~93 GB), and QEMU/swtpm/KDNET as staying on the Linux host (T3 environment
`e31b91a4-c978-461f-9f3d-30026427ad9d`). Anything touching the RTX 3070 or
those VMs must still be done on the Linux host (handoff README:16). Mode B
on the new PC would be a *new* lab setup, not a transplant.

---

## 2. Prerequisites on the Windows PC

Verified against repo files at `53cb4966`. "Required for gate" means
`tools/validate_all.ps1` (steps in §3) invokes it or the kernel build needs
it; "documented-planned" means docs list it but the current gate does not
invoke it — read carefully, the two differ for `cargo-wdk`.

| Item | Required for current gate? | Evidence in repo | Notes / OPEN |
|---|---|---|---|
| Windows 10 22H2 or Windows 11 23H2/24H2+, x86_64 | Yes (host OS) | `docs/INSTALL.md:12`; targets in `docs/WDK_COMPAT.md:13-14`, `docs/KERNEL_COMPAT.md:5-6` | Primary target Windows 11 (WDDM 3.1/3.2). Exact build of the resume PC: **OPEN**. |
| `rustup` + Rust toolchain **1.100.1**, `x86_64-pc-windows-msvc`, components `rustfmt`, `clippy` | Yes | `rust-toolchain.toml` (channel `1.100.1`, profile `minimal`, components listed); `Cargo.toml`/`kernel-wddm/Cargo.toml` (`rust-version = "1.100"`, edition 2024); `docs/INSTALL.md:16` | With `rustup` installed, running cargo in the repo selects 1.100.1 from `rust-toolchain.toml`. `cargo fmt`/`cargo clippy` steps 1–3 of the gate need those components. |
| Python on PATH as **`python`** (not only `python3`) | Yes | `tools/validate_all.ps1:46,48` calls `python tools\check_kernel_module.py …` and `python tests\kernel-module-gate\test_pe_gate_cases.py` | The Linux debugger-VM gate script prepends Python 3.12 (`tools/vfio/gate-and-package.sh:31`, `C:\Users\Makin\AppData\Local\Programs\Python\Python312`), but that is a PATH fix for that VM, **not** a repo-wide version pin. Exact minimum Python version: **OPEN** (no `requirements*.txt`/`pyproject.toml` at repo root). |
| Windows SDK (Kits 10) | Yes | `kernel-wddm/build.rs` searches `C:\Program Files (x86)\Windows Kits\10\Lib\<ver>\km\x64\` and `…\bin\<ver>\x64\rc.exe`; `tools/package_driver.ps1:148-152` searches Kits `bin` recursively for `inf2cat.exe`/`signtool.exe` | Kits layout is assumed by the build script — install the SDK under the default Kits path or the fallbacks in §2.1 apply. |
| Windows Driver Kit (WDK), e.g. `10.0.26100` matching the SDK | Recommended; **not strictly required to link** (see fallback §2.1) | `docs/INSTALL.md:14`; `tools/package_driver.ps1` throws when x64 `inf2cat.exe` is missing for `nvdriver_wddm.cat`; `docs/GPU_BRINGUP_GUIDE.md:51-56` (WDK needed for `Inf2Cat.exe`, silent `wdksetup.exe` install) | Without WDK, `build.rs` generates `ntoskrnl.lib`/`hal.lib` itself (§2.1), but `package_driver.ps1` fails closed (throws) when x64 `inf2cat.exe` is missing to generate `nvdriver_wddm.cat`. Version must match the SDK: exact pairing for the new PC: **OPEN**. |
| Visual Studio 2022 Build Tools (MSVC linker/`lib.exe`) | Yes (linker path) | `docs/INSTALL.md:13` (Desktop development with C++ tools "required by the WDK"); `docs/KERNEL_COMPAT.md:10` (`lld-link` / MSVC `link.exe`); `kernel-wddm/build.rs:34-42` falls back to MSVC `lib.exe` | This does **not** introduce C/C++ driver code (forbidden by `AGENTS.md` §1.2) — only the MSVC linker/lib tools. Whether `lld-link` alone suffices without VS Build Tools on a fresh PC: **OPEN**. |
| LLVM (provides `llvm-dlltool`; `clang-cl` for UMD header work) | Yes on the SDK-only fallback path; documented as required by `windows-drivers-rs` `bindgen` | `docs/INSTALL.md:15`; `kernel-wddm/build.rs:23` tries `llvm-dlltool` first; `docs/KERNEL_COMPAT.md:28`; gate script PATH includes `C:\Program Files\LLVM\bin` (`tools/vfio/gate-and-package.sh:31`) | Exact LLVM version for the gate: **OPEN**. (`docs/UMD_D3D11_CONTRACT.md:157` records LLVM 23.1.7 `clang-cl` measurements for the UMD contract — that is a measurement record, not stated as a gate minimum.) |
| `cargo-wdk` (+ `windows-drivers-rs`) | **Documented-planned — NOT invoked by the current gate** | Listed in `docs/INSTALL.md:16,41`, `docs/WDK_COMPAT.md:22`, `CLAUDE.md:31-35` ("Planned WDK kernel-driver build … `cargo wdk build`") — but `tools/validate_all.ps1`/`tools/build_sys.ps1` contain no `cargo wdk` call (verified by grep over `tools/` + `kernel-wddm/` at base SHA), and no `wdk` dependency appears in the three `Cargo.toml` dependency lists checked | Install it only if a lane brief tells you to; the offline gate at `53cb4966` builds the `.sys` with plain `cargo build --release` (`tools/build_sys.ps1:23`). Whether future lanes switch the gate to `cargo-wdk`: **OPEN**. |
| Git + PowerShell (`powershell.exe`) | Yes | Gate invocation form in `AGENTS.md:194`; steps in `tools/validate_all.ps1` | `-ExecutionPolicy Bypass` in that command is per-invocation only; do not persist a weaker host policy to make scripts run (see §6). Host PowerShell version on the resume PC: **OPEN**. |
| WinDbg + KDNET | Only for Mode B guest debugging | `docs/GPU_BRINGUP_GUIDE.md:34-36`; `docs/VM_RUN_PROTOCOL.md:90-98` | Not needed for Mode A offline gates. |

### 2.1 How the kernel import libraries actually resolve on a fresh Windows PC

`kernel-wddm/build.rs` (read it before assuming "WDK install failed = broken"):

1. If env `WDK_KM_LIB_DIR` points at a dir containing `ntoskrnl.lib`, use it
   (`build.rs:6-11`); else pick the newest
   `C:\Program Files (x86)\Windows Kits\10\Lib\<ver>\km\x64\` containing
   `ntoskrnl.lib` (`:12-19`) — i.e. WDK installed.
2. Otherwise generate `ntoskrnl.lib`/`hal.lib` into `OUT_DIR` from
   `kernel-wddm/defs/*.def` with `llvm-dlltool`, falling back to MSVC
   `lib.exe`; if both fail the build panics with that message (`:22-49`).
   `docs/KERNEL_COMPAT.md:28` calls this the "current bootstrap host" path.
3. The version resource (`rc.exe` from Kits `bin`) is best-effort: if `rc.exe`
   is not found the `.res` is simply not linked (`build.rs:51-82`) — the
   build still completes, without the embedded `VS_VERSION_INFO`.

So on the Windows PC: **WDK present ⇒ linked against WDK libs; WDK absent
but LLVM (or MSVC `lib.exe`) present ⇒ generated import libs.** Both paths
are repo-supported; only the `.cat` step truly needs WDK `Inf2Cat.exe`.

---

## 3. Running the offline gate: `tools/validate_all.ps1`

From the repo root on the Windows PC (clean tree first — see §8 checklist):

```powershell
powershell -NoProfile -ExecutionPolicy Bypass -File tools\validate_all.ps1
```

This is the exact form mandated by `AGENTS.md:194`. The script
(`tools/validate_all.ps1`) runs seven steps and throws on the first
non-zero exit:

| Step | Command | Covers |
|---|---|---|
| 1/7 | `cargo fmt --all -- --check` | Workspace formatting |
| 2/7 | `cargo fmt --manifest-path kernel-wddm\Cargo.toml --all -- --check` | Kernel crate formatting |
| 3/7 | `cargo clippy --workspace --all-targets -- -D warnings` | Lint, workspace only |
| 4/7 | `cargo test --workspace` | Host unit/layout tests of `nv-win-abi` + `nv-win-core` |
| 5/7 | `python tools\check_inf_lint.py packaging\inf\nvdriver_wddm.inf` | Offline Windows INF lint (fail-closed, before `.sys` build) |
| 6/7 | `tools\build_sys.ps1` | Builds `nvdriver_wddm.sys` (below) |
| 7/7 | `python tools\check_kernel_module.py target\wddm\nvdriver_wddm.sys` + `python tests\kernel-module-gate\test_pe_gate_cases.py -v` | PE32+ hygiene gate + gate self-tests |

Facts to know before running it:

- The **workspace excludes `kernel-wddm`** (`Cargo.toml`: members are only
  `src/common/abi` + `src/nvidia`; `exclude = ["kernel-wddm", …]`). So
  steps 3–4 do **not** clippy/test the kernel crate on the host; it is
  compiled only in step 6. Do not report step 4 as kernel-crate test evidence.
- Step 6 (`tools/build_sys.ps1:16,23`) sets
  `RUSTFLAGS="-C target-feature=-avx,-avx2,-fma -C link-arg=/DEBUG:NONE"` and
  runs plain `cargo build --release` on `kernel-wddm/Cargo.toml`, then copies
  `kernel-wddm\target\release\nvdriver_wddm.dll` to
  `target\wddm\nvdriver_wddm.sys` and prints its SHA-256. `/DEBUG:NONE`
  means **no PDB** is produced by this gate — relevant to any future
  debugger-VM symbol plan (handoff README probe notes), not a defect.
  `NV_FULL_WDDM=1` in the environment switches to `--no-default-features`
  (drops the default `display-only` feature) at `build_sys.ps1:20-22`.
  The `[switch]$Release` parameter (`:2-4`) is accepted but the cargo
  invocation hardcodes `--release` — do not expect a debug variant from it.
- Expected outputs: `target\wddm\nvdriver_wddm.sys` (+ SHA-256 line),
  `=== ALL 7/7 VALIDATION GATES PASSED ===` on success.
- This gate is **offline and host-safe**: it installs/loads nothing and
  touches no GPU. That is precisely why it is the Mode-A evidence ceiling
  (`[V]`), and why `AGENTS.md:194,221` requires it to pass on a clean tree
  *before* any `.sys` is loaded anywhere.
- Heavy-command discipline on the Linux host (`flock ~/.cache/nvdriver-heavy.lock nice -n 10 …`,
  load1/load5 < 8 — handoff README:28) is Linux-only tooling. The Windows
  equivalent serialization rule for parallel lanes on the new PC is
  **OPEN** — agree it with Orchestrator A before running heavy gates in
  parallel; do not invent one silently.

### 3.1 Packaging (separate, optional, still host-safe)

```powershell
powershell -NoProfile -ExecutionPolicy Bypass -File tools\package_driver.ps1 -Sign
```

`tools/package_driver.ps1` stages `target\package\` (`nvdriver_wddm.sys` +
`.inf`, optional UMD/CPL), lints every staged INF copy with
`tools/check_inf_lint.py`, optionally runs `infverif /v` when
`infverif.exe` is on PATH (otherwise prints an explicit `[SKIPPED]`
line), requires x64 `Inf2Cat.exe` and runs it (throwing if missing), and with `-Sign` test-signs the staged `.sys` and generated `.cat` via `signtool`
using a cert in `Cert:\LocalMachine\My`. Its header states it **never
modifies host `bcdedit` and never installs/loads the driver on the host OS**. Prefer `-Sign` over
`tools/test_sign.ps1` for new packages: `docs/GPU_BRINGUP_GUIDE.md:57-64`
documents the `NTE_PERM` failure of the `CurrentUser` store that
`tools/test_sign.ps1` uses. Trusting the exported
`nvdriver_wddm_test.cer` (LocalMachine Root + TrustedPublisher) is a
**guest-VM** step (`GPU_BRINGUP_GUIDE.md:61-63`), never a daily-driver step.

---

## 4. VFIO-specific parts: what maps to a Windows host and what does not

### 4.1 Mapping table (Linux-host mechanism → Windows host)

| Current Linux-host piece | Evidence | On a Windows host |
|---|---|---|
| QEMU/KVM launch: `tools/vfio/run-vm.sh` (`-machine q35,accel=kvm`, OVMF pflash, `swtpm`, monitor socket, `VM_TIMEOUT` bound) and trace variant `run-vm-trace.sh` | `run-vm.sh:1-9,31-50` headers/args | **Does not map.** No QEMU/KVM on Windows in this repo; there is no `run-vm.ps1`. Mode B replaces this whole layer with Hyper-V (§4.2, **OPEN** procedure). |
| GPU bound to `vfio-pci` before launch; script "never rebinds or resets any device" | `run-vm.sh:6-8`; BDF `0000:08:00.0` in handoff README:39 | **Does not map.** `vfio-pci` binding is Linux sysfs/driver mechanics. The Windows analogue is DDA device assignment — mechanism not documented in-repo (**OPEN**). Never force a PCI reset either way (`AGENTS.md:186`). |
| VM disks `~/VMs/nvdriver-win` + `~/VMs/nvdriver-dbg` (qcow2, ~93 GB), baseline snapshots, `OVMF_VARS.fd`, tpm state | handoff README:16; `run-vm.sh` VM_DIR defaults | **Do not copy as the resume plan.** Handoff explicitly keeps them on the Linux host. Reusing/converting a qcow2 into a Hyper-V VHDX on the new PC: **OPEN** — needs a user decision; this guide does not authorize it. |
| Private UDP-socket debug link between target/debugger VMs (`192.168.77.1/.2`, socket netdev), KDNET port 50000 | `run-vm.sh:12-20`; `docs/VM_RUN_PROTOCOL.md` kd checklist | **Partially maps.** The *guest-side* KDNET setup (`bcdedit /dbgsettings net …`, `GPU_BRINGUP_GUIDE.md:28-36`) is host-agnostic Windows-guest config. The QEMU socket-netdev plumbing does not. With Hyper-V, KDNET networking between host debugger and guest must be re-established — procedure **OPEN**. |
| SSH access to guests: `ssh -F ~/VMs/ssh/config vm-target` (127.0.0.1:2223) / `vm-debugger` (:2222), key `~/VMs/ssh/id_ed25519` | handoff `vfio-vm-setup.md` (in handoff folder); `tools/vfio/*.sh` CFG lines | **Does not map as-is.** Ports/config-key paths are Linux-host local. A Hyper-V guest would need its own SSH/network reachability setup (**OPEN**). The private key deliberately did **not** travel in the handoff (§7). |
| Host-safety preflight: `tools/vfio/preflight_host_safety.sh` → `tools/host_safety_report.py` (`journalctl -b -1`, sysfs AER/link/IOMMU, `~/.nvdriver-hw-ok`, launch counter) | `docs/HOST_SAFETY_PREFLIGHT.md:10-49` | **Linux-only. No Windows equivalent in repo — OPEN.** Do not skip the *intent*: before any Mode-B launch, an equivalent read-only host check (previous-boot/abrupt-shutdown state, device/IOMMU-remapping state) must be designed and user-approved. Until then, Mode B has no repo-approved preflight. |
| VM polling/evidence: `tools/vmrun/wait_and_collect.py`, `collect_hang_evidence.py` (host `journalctl -k`, sysfs AER counters, `~/VMs/logs/…` defaults, `~/VMs/ssh/config`) | `tools/vmrun/wait_and_collect.py:10-12,88-91,147-149`; `collect_hang_evidence.py:26-27,636-646`; `docs/VM_RUN_PROTOCOL.md:73-88,137-141` | **Linux-host halves do not map** (journal/sysfs/vfio-reset polling). The guest-side klog analysis halves (`tools/analyze_vm_run.py`, `tools/klog_summary.py`, invoked in `VM_RUN_PROTOCOL.md:79-80`) are file-based Python and host-independent in principle — verify per-tool before use (**OPEN** per tool). |
| Gate/deploy drivers: `gate-and-package.sh` (tar-over-ssh source sync to `vm-debugger` at `C:\src\nvdriver-windows`, remote `validate_all.ps1` + `package_driver.ps1 -Sign`), `deploy-target.sh`, `deploy-inplace.sh` (ssh + tar pipe + guest driver swap) | `tools/vfio/gate-and-package.sh:1-13,31`; `deploy-target.sh:1-9`; `deploy-inplace.sh:1-8` | **Do not map.** They assume a Linux host with ssh/tar and the QEMU port forwards. On Windows, §3 (local gate) + manual package copy replaces them. Note `deploy-target.sh`'s built-in guest restart is a pre-existing VM-only behavior — `docs/VM_RUN_PROTOCOL.md:8-15` (manual-restart rule) is the stricter current protocol; follow the protocol doc, not the legacy script comment. |
| Linux oracle VM scripts: `build-linux-oracle.sh`, `run-linux-oracle.sh` | `tools/vfio/` listing | Linux-only by construction; irrelevant to a Windows resume except as reference material. |

### 4.2 Hyper-V DDA alternative (Mode B) — what the repo actually says

Repo-verified statements, and nothing more:

- DDA is an accepted *alternative* test harness alongside VFIO:
  "disposable VFIO QEMU/KVM **or Hyper-V DDA** Windows VMs"
  (`AGENTS.md:138`), "QEMU/KVM on Linux host **or Hyper-V DDA**"
  (`AGENTS.md:192`; `docs/GPU_BRINGUP_GUIDE.md:14,24`).
- Keep a virtual/synthetic display attached in the guest during early
  bring-up so it stays reachable if the miniport fails
  (`GPU_BRINGUP_GUIDE.md:26`).
- Hyper-V Gen-2 guests also default to Secure Boot on, which blocks
  `bcdedit` test-signing changes the same way OVMF `secboot` does
  (`GPU_BRINGUP_GUIDE.md:43-48`) — so the guest firmware Secure Boot
  dance applies on Hyper-V too.
- Guest-side steps (test-signing, KDNET `bcdedit`, cert trust, `pnputil
  /add-driver`, pre-flight PowerShell in `GPU_BRINGUP_GUIDE.md:70-78`)
  are Windows-guest operations and carry over unchanged.

**OPEN (no repo procedure exists):** DDA device eligibility and exact
assignment commands for the target GPU/PC; whether the resume PC's GPU
can be taken offline from the Hyper-V host without leaving the host
headless (a secondary/iGPU or retained virtual display plan is required
by the spirit of `GPU_BRINGUP_GUIDE.md:16`); WinDbg/KDNET topology
(host-attached vs debugger-guest); snapshot/rollback mechanics for the
Hyper-V guest; and any host-safety preflight equivalent (§4.1). Treat
Mode B as a fresh, separately approved lab bring-up that reuses the
guest-side runbook (`GPU_BRINGUP_GUIDE.md`, `VM_RUN_PROTOCOL.md` intent),
not as "the VFIO setup, ported". Fresh explicit user approval of the
exact text is required before any VM/GPU action (handoff README:28).

### 4.3 What stays Linux-only (summary)

QEMU/KVM + `vfio-pci` + swtpm/OVMF launch (`tools/vfio/run-vm*.sh`, `deploy-*.sh`,
`gate-and-package.sh`, `build-*.sh`, `collect-postsignin-evidence.sh`,
`preflight_host_safety.sh`), host-safety journal/sysfs checks
(`tools/host_safety_report.py`, `tools/vmrun/wait_and_collect.py`,
`tools/vmrun/collect_hang_evidence.py` host halves, `gate_escalation.py`
host-journal input), `tools/run_fuzz_suite.sh` and the other
`tools/vfio/*.sh` bash drivers, the `flock`/`nice` heavy-command guard,
the Linux T3 lane environment/worktrees (handoff README:16-18), and the
two guest VM disks. See §5 for the full script/agent inventory.

---

## 5. Agents and scripts that assume Linux

### 5.1 Scripts (verified by header/path inspection at base SHA)

| Script | Linux assumption |
|---|---|
| `tools/vfio/run-vm.sh`, `tools/vfio/run-vm-trace.sh` | bash; QEMU/KVM, `swtpm`, `/usr/share/edk2/x64/OVMF_CODE.4m.fd`, `~/VMs/<role>` dirs, monitor socket |
| `tools/vfio/preflight_host_safety.sh` | bash wrapper → `python3 tools/host_safety_report.py` (journalctl + sysfs) |
| `tools/vfio/gate-and-package.sh` | bash; `ssh -F ~/VMs/ssh/config`, tar-over-ssh sync, `~/VMs/logs/` |
| `tools/vfio/deploy-target.sh`, `tools/vfio/deploy-inplace.sh`, `tools/vfio/collect-postsignin-evidence.sh` | bash; `~/VMs/ssh/config`, ssh/tar pipes, `/tmp/…` output default (collect script) |
| `tools/vfio/build-linux-oracle.sh`, `tools/vfio/run-linux-oracle.sh`, `tools/vfio/build-umd-and-cpl.sh` | bash Linux-host drivers (the last syncs/builds via the Linux→`vm-debugger` ssh path) |
| `tools/run_fuzz_suite.sh` | bash; `timeout 600`, cargo invocations (logic is portable, the driver is not) |
| `tools/host_safety_report.py` | `journalctl -b -1` (`:296`), `/sys/bus/pci/devices/…` AER/IOMMU reads (`:141-177,340`), `$HOME` flag/counter files |
| `tools/vmrun/wait_and_collect.py` | host `journalctl -k` vfio-reset polls (`:88-91`), sysfs AER totals (`:147-149`), `/sys` default (`:314`) |
| `tools/vmrun/collect_hang_evidence.py` | host `journalctl -k -b` vfio/AER lines (`:460-469`), sysfs state (`:478-484`), defaults `~/VMs/ssh/config`, `~/VMs/logs/hang-…` (`:636-646`) |
| `tools/vmrun/gate_escalation.py` | consumes a host `journalctl -k` excerpt (`--host-journal`, `:877`; patterns `:130`) — needs a Linux-collected input file |

Host-independent in principle (run under `python` on Windows; verify each
tool before relying on it — **OPEN** per tool): the `tools/audit_*.py`
static auditors, `tools/check_kernel_module.py`, `tools/analyze_vm_run.py`,
`tools/klog_summary.py`. They take repo/file inputs rather than host
sysfs/journal state, but this guide verified only their invocation form,
not a Windows execution. `tools/audit_docs_index.py` (used for the index
check in §8) is stdlib-only Python per its header.

Windows-native scripts that *do* belong on the resume PC:
`tools/validate_all.ps1`, `tools/build_sys.ps1`, `tools/package_driver.ps1`,
`tools/test_sign.ps1` (guest/lab use, §3.1), `tools/build_umd.ps1`,
`tools/build_cpl.ps1`, `tools/replay_parity_suite.ps1` +
`tools/capture_stock_baseline.ps1` (inside-VM use), and the guest prep
pair `tools/vfio/guest-prep.ps1` / `tools/vfio/debugger-prep.ps1` (run
*inside* QEMU guests today; the guest-side content would carry to a
Hyper-V guest, the surrounding launch machinery would not).

### 5.2 Agents / orchestration

- All current lane threads live in the **Linux-host T3 environment**
  (`e31b91a4-…`, handoff README:16-18); thread ids, worktrees, and the
  `flock`-serialized heavy-command regime are bound to that host.
  A Windows-PC agent roster is a **new environment — OPEN**. Do not
  assume thread ids or worktree paths (`/home/pepe/.t3/worktrees/…`,
  `/home/pepe/Projects/…`) exist on the Windows PC; recreating them is
  an Orchestrator-A decision.
- `docs/ORCHESTRATION_PLAN.md` assigns the KMD/VFIO lead ownership of
  `vm-debugger`/`vm-target` operations (`:12`) and states the
  machine/VM safety rule in Linux-VFIO terms (`:32`, guest restarts
  "never fall back to a forced QEMU reset", `:414`). On a Windows host
  those duties need re-scoping (§4.2 OPENs), not silent reinterpretation.
- Standing-order/heavy-command infrastructure (`~/.cache/nvdriver-heavy.lock`,
  `NVDRIVER_OFFLINE_PARITY_RUNNER=1`, loadavg gates — handoff README:28)
  is Linux-only as written. Windows serialization equivalent: **OPEN** (§3).

---

## 6. Safety rules (unchanged on a Windows host)

From `AGENTS.md` §2 (lines 184-195), `docs/VM_RUN_PROTOCOL.md:8-18`, and
the handoff standing rules (README:28). These bind humans and agents alike:

1. **Agents never reboot/restart/shutdown/suspend any host, and never
   restart a guest VM.** Rebooting is always the user's decision;
   guest restart is a manual user step, after which agents only collect
   read-only (`VM_RUN_PROTOCOL.md:10-15,50-69`). No NMI/KD break-in, no
   QEMU `system_reset`/snapshot restore/PCI reset (handoff README:28).
2. **Never modify host Secure Boot, BitLocker, or `bcdedit`
   (`testsigning`, `debug`) on a bare-metal machine without explicit user
   confirmation for that specific change** (`AGENTS.md:185`).
   Test-signing and kernel debugging belong **inside disposable test VMs
   only** (`AGENTS.md:185,187`; `GPU_BRINGUP_GUIDE.md:17,27-36,42-50`;
   `docs/WDK_COMPAT.md:37`). In particular, on the Windows resume PC:
   do not enable test-signing on the host to "make the gate pass" — the
   §3 gate needs no test-signing at all.
3. **Never force a PCI bus reset** on a GPU bound to a stock/host driver
   (`AGENTS.md:186`); never silently rebind a GPU back to stock
   `nvlddmkm.sys` after an unclean crash without verifying hardware
   state (`AGENTS.md:140`).
4. **No signing bypasses.** Use Microsoft's documented test-signing mode
   inside a test VM (or properly signed builds); never bypass driver
   signing/HVCI via undocumented hacks (`AGENTS.md:187`).
5. **Before any GPU/`.sys`-loading action:** offline gate green on a clean
   tree, explicit timeout on every test command, treat timeout/TDR/
   bugcheck as a stop signal, capture WinDbg trace/minidump first
   (`AGENTS.md:192-194`; `VM_RUN_PROTOCOL.md:114-128`). Update
   `HANDOFF.md` **before** each hardware/VM run so SHAs are on disk
   before a possible BSOD (`AGENTS.md:195`) — in that run's own checkout;
   never by editing another checkout's `HANDOFF.md` casually (§7 patch note).
6. **Fresh explicit user approval of the exact text** is required before
   launching/modifying a VM, touching a GPU, deploying/installing a
   `.sys`, enabling the adapter, or changing `bcdedit`/Secure Boot
   (handoff README:28). Prior approvals do not carry across text changes.
7. **Clean-room:** never read/copy proprietary NVIDIA code, binaries,
   SDK headers, `~/nvdriver-ref/stock-windows`, `ghidra-*`, `vbios/`
   material, or decompiled output (`AGENTS.md:4,148`). This applies to
   what you copy to the Windows PC (§7) exactly as on Linux.
8. Git hygiene from the handoff standing rules (README:28): no `git stash`,
   gc, prune, `fsck --repair`, `reflog expire`, `worktree prune`; never
   delete under `.git`; never push without the PR/review gate
   (`AGENTS.md` §3). Worktrees outside `/tmp` (on Windows: outside any
   temp dir the OS may reap — use a durable repo-adjacent path; exact
   Windows path convention: **OPEN**, agree with Orchestrator A).

---

## 7. Copy checklist: what to bring to the Windows PC

Sizes below were observed on the Linux host at handoff time. "Copy" means
user-mediated file transfer; this doc does not authorize copying the
deliberately-excluded clean-room material anywhere.

### 7.1 Bring (in-repo, via git)

- [ ] This repo at main `53cb4966` — clone from
  `nvdriver-windows-active-branches.bundle` (handoff folder, 5.8 MB;
  gives main + all active lane branches, verified complete history per
  handoff README:10) or a normal clone once a remote exists. Verify:
  `git rev-parse HEAD` = `53cb4966cf569c9173dca5abbd30985dfa64c406`,
  tree `44e00144388f4c98e3b57e12cbfdbf3e49671c46` (handoff README:31,
  `branch-tips.txt`).
- [ ] Active lane branches listed in `branch-tips.txt` (KMD-2 `63b1b2b2…`,
  G5-3 `fde6f20e`/`099f5ae9`, GLM C4 `171062c8…`,
  `wt/kmd-enable-roadmap e9822d6b…`, E1/E3/E4/E5/E2 tips, dry-run
  `cba2b005…`) — take exact SHA+tree from `branch-tips.txt`, not from memory.
- [ ] `HANDOFF.md` state: the bundle/main tree carries the committed
  `HANDOFF.md`. **Warning:** the Linux *main checkout's* `HANDOFF.md` has
  4 uncommitted user run-#50 lines, preserved as
  `user-uncommitted-HANDOFF-lines.patch` in the handoff folder, which
  "must stay UNCOMMITTED in the main checkout" (handoff README:11).
  Decide with the user where those lines land on the Windows PC; do not
  commit them as part of resume setup without that decision.

### 7.2 Bring (handoff folder `/mnt/nvme-intel-1tb/nvdriver-handoff/`)

- [ ] `00_README_HANDOFF_ORCHESTRATOR_A.md` (this guide's source) and
  `project_orchestrator-twin-state.md` (116 KB state log), `MEMORY.md`,
  `feedback_*.md`, `project_*.md`, `vfio-vm-setup.md`, `reference-*.md`.
- [ ] `branch-tips.txt`, `nvdriver-windows-active-branches.bundle` (above).
- [ ] `source-main/` — `git archive main` working tree at `53cb4966`
  (15 MB; handy if git bundle handling hits the known missing-object
  issue below).
- [ ] `lane-worktree-sources/` (92 MB; six dirs: `roadmap-g5-7-gate6-packet`,
  `wt-e1-u64-binding-gener`, `wt-e3-reserve-sourcing`,
  `wt-e4-bind-vaspace-rout`, `wt-e5-composite2-advers`, `wt-kmd2-items2cd`)
  — current lane sources **including uncommitted work**, without
  `target/` or `.git` (handoff README:11). Re-attach to branches from
  the bundle; do not treat these as clean checkouts.
- [ ] `uncommitted-e1-u64-binding-gener.patch` (68 KB) and
  `uncommitted-e4-bind-vaspace-rout.patch` (36 KB) — uncommitted,
  **not gated** (handoff README:11,35). `uncommitted-e2-mutation-audit.patch`
  is **0 bytes** (observed) — E2's state is "mutation audit stopped
  under freeze (partial)" per README:35; there is nothing to apply.
- [ ] `user-uncommitted-HANDOFF-lines.patch` — see warning in §7.1.
- [ ] `ref-open-sources/` (531 MB: `open-gpu-kernel-modules`,
  `linux-nouveau`, `nvdriver`) — clean-room allowed references only
  (handoff README:12).
- [ ] `vm-support/` (8.5 MB: repo `tools/vfio` scripts copies, `ROLLBACK.txt`,
  ssh `config`/`known_hosts`/`id_ed25519.pub`, `logs/gate-*.log` history)
  — **reference only on Windows** (§4.1 scripts don't run there). Note:
  **no private key** in the handoff by design; the Linux host's
  `~/VMs/ssh/id_ed25519` stayed behind (README:13). Generate fresh keys
  for any new Windows-side access; do not go looking for that key.

### 7.3 Do NOT copy / cannot move

- [ ] **Deliberately excluded (clean-room/blobs):** `stock-windows/`,
  `ghidra-*`, `vbios/`, `firmware-linux/` (handoff README:12) — do not
  copy them to the Windows PC either. The repo itself contains zero
  proprietary binaries/firmware blobs (`AGENTS.md:14-15,148`).
- [ ] **VM disks:** `~/VMs/nvdriver-win` (35 GB observed) +
  `~/VMs/nvdriver-dbg` (54 GB observed) stay on the Linux host
  (handoff README:16). Copying ~93 GB to the Windows PC for hypothetical
  Hyper-V conversion is **OPEN** and needs an explicit user decision (§4.1).
- [ ] **T3 state DB:** `~/.t3/userdata/statev2.sqlite` was not copied
  (live sqlite, handoff README:16). Lane thread history must be
  re-established on the Windows PC by the orchestrators — **OPEN**.
- [ ] **Linux cargo config:** `~/.cargo/config.toml` on the Linux host
  points all builds at `/mnt/nvme-intel-1tb/t3-build/target`; its origin
  is unknown and the handoff says to ask the user if intentional
  (README:28). Do **not** recreate that Linux path on Windows; decide
  the Windows `CARGO_TARGET_DIR` policy deliberately (**OPEN**). The
  repo itself ships no `.cargo/config.toml` (verified at base SHA).
- [ ] Known repo defect to handle, not repair: a full `git bundle --all`
  failed on this repo due to missing/corrupt object
  `2b85d7c365e141d26d3fdeccdb1df7c626b9b18e` (old abandoned branch,
  probably `merge/h4-l1s2`). Rule: do **not** repair (no gc/`fsck
  --repair`); investigate/ask the user (handoff README:10,46).
  The active-branches bundle is verified complete and is the intended
  transfer vehicle.

Also bring (in-repo, travels with the clone — listed so they are not
forgotten as separate copies): `reports/` (wave reports incl.
`wave14/15/…`), `captures/golden/`, `abi/`, `analysis/`, `docs/`,
`packaging/inf/`, `tests/`, `tools/` with all `*_baseline.json` pins.

---

## 8. Day-one checklist on the Windows PC (Mode A first)

1. Clone/verify the repo per §7.1; confirm HEAD/tree. Record results in
   the Windows checkout's own `HANDOFF.md` workflow per Orchestrator A
   (do not edit the Linux main checkout's `HANDOFF.md` from Windows).
2. Install §2 prerequisites (rustup → toolchain auto-selects 1.100.1;
   Python as `python`; SDK + WDK 10.0.26100 pair; VS 2022 Build Tools;
   LLVM). Verify Kits paths exist where `build.rs` looks (§2.1).
3. Agree the Windows heavy-command serialization rule (**OPEN**, §3/§5.2)
   and `CARGO_TARGET_DIR` policy (**OPEN**, §7.3) with Orchestrator A.
4. Run `tools\validate_all.ps1` (§3) on the clean tree; save the full
   output + `.sys` SHA-256. Tag the result `[V]` only.
5. Optionally `tools\package_driver.ps1 -Sign` (§3.1) to prove the
   packaging path (Inf2Cat/signtool) end-to-end on this PC. Still `[V]`.
6. **Stop line for Mode A:** no test-signing on the host, no VM launch,
   no GPU touch, no driver install. Mode B (Hyper-V DDA) starts only
   after the §4.2 OPENs are resolved into a written, user-approved
   procedure with a host-safety preflight equivalent.
7. Docs index hygiene: this file is indexed from `AGENTS.md` (docs
   pointer map), which is one of the reference sources counted by
   `tools/audit_docs_index.py`; verify with
   `python tools\audit_docs_index.py --orphans` (expect no output /
   exit 0 as at base SHA, where the orphan list was empty).

## OPEN unknowns (consolidated)

1. Hyper-V DDA procedure on the resume PC: device eligibility, assignment
   commands, host-display retention, KDNET topology, snapshots/rollback (§4.2).
2. Windows equivalent of `host_safety_report.py` preflight (abrupt-boot,
   AER/link/IOMMU-remapping checks) and of the `flock`/`nice` heavy guard (§3, §4.1, §5.2).
3. Exact versions: LLVM minimum, Python minimum/`python` vs launcher,
   VS Build Tools edition sufficiency (`lld-link` alone?), host PowerShell (§2).
4. `cargo-wdk` adoption: documented-planned, not in the current gate (§2).
5. T3/agent migration: new environment, thread roster, worktree paths on
   Windows, state-DB history (§5.2, §7.3).
6. qcow2 guest reuse/conversion to Hyper-V, and fresh guest prep
   (autologon, SSH, static debug IPs) on a Hyper-V guest (§4.1).
7. `~/.cargo/config.toml` origin/intent on Linux; Windows target-dir policy (§7.3).
8. Missing git object `2b85d7c3…` root cause (`merge/h4-l1s2`?) — user decision, no repair (§7.3).
9. Fate of the 4 uncommitted `HANDOFF.md` lines (`user-uncommitted-HANDOFF-lines.patch`) on the Windows PC (§7.1).
10. Per-tool Windows verification for the `tools/audit_*.py` / klog-analysis
    Python tools before relying on them (§5.1).

# Installation & Build Guide (`nvdriver-windows` / `nvdriver_wddm.sys`)

> **Project Status: Early Architecture & Planning (Not Yet Installable)**
> `nvdriver-windows` is in Phase 1 foundation work. There is **no installable `.sys` driver release yet**. Do not uninstall your working stock NVIDIA Windows driver on a daily-driver PC.

This guide documents the planned developer prerequisites, build toolchain, test-VM installation workflow, and safe rollback to stock `nvlddmkm.sys`.

---

## 1. Planned Developer Prerequisites (Windows `x86_64`)

- **Windows 11 (23H2 / 24H2+)** or **Windows 10 (22H2)** (`x86_64`)
- **Visual Studio 2022 Build Tools** (Desktop development with C++ linker/SDK tools required by the WDK)
- **Windows Driver Kit (WDK)** matching your target Windows SDK (e.g., `10.0.26100`)
- **LLVM / Clang** (required by `bindgen` inside `windows-drivers-rs`)
- **Rust toolchain** (`rustup`, MSVC target `x86_64-pc-windows-msvc`) + **`cargo-wdk`** (planned; the current gate builds with plain `cargo build` via `tools/build_sys.ps1` — see [WINDOWS_HOST_RESUME_GUIDE.md](WINDOWS_HOST_RESUME_GUIDE.md) §2)

---

## 2. Offline Verification (Safe on Any Machine)

All host checks run completely offline without Administrator privileges or loading a kernel driver:

```sh
cargo fmt --all -- --check
cargo clippy --workspace --all-targets -- -D warnings
cargo test --workspace
```

The one-command gate runs the checks above plus the kernel-crate format check, INF lint, the `.sys` build (`tools/build_sys.ps1`), and the PE hygiene gate:

```powershell
powershell -NoProfile -ExecutionPolicy Bypass -File tools\validate_all.ps1
```

---

## 3. Planned Test-VM Driver Installation (Phase 2+)

Never install early-bring-up kernel drivers on a primary machine. Use a disposable VFIO Windows VM (see [GPU_BRINGUP_GUIDE.md](GPU_BRINGUP_GUIDE.md)):

1. Inside the disposable test VM, enable test-signing and kernel debugging:
   ```powershell
   bcdedit /set testsigning on
   bcdedit /debug on
   ```
2. Build the WDDM driver (`nvdriver_wddm.sys`) via `tools/build_sys.ps1` (plain `cargo build --release` on `kernel-wddm`; `cargo-wdk` is documented-planned and not invoked by the current gate), then stage and test-sign the package (`nvdriver_wddm.inf`, `nvdriver_wddm.cat`) via `tools/package_driver.ps1 -Sign` (see [WINDOWS_HOST_RESUME_GUIDE.md](WINDOWS_HOST_RESUME_GUIDE.md) §3.1).
3. Install the test certificate into the VM's Local Machine `Trusted Root Certification Authorities` and `Trusted Publishers` stores.
4. Install via `pnputil`:
   ```powershell
   pnputil /add-driver nvdriver_wddm.inf /install
   ```

---

## 4. Safe Rollback to Stock NVIDIA Driver

If testing in a VM or dedicated test machine, roll back to stock `nvlddmkm.sys` cleanly via:

```powershell
# List and remove the test driver package
pnputil /enum-drivers
pnputil /delete-driver oem<N>.inf /uninstall
```

Or boot into Windows Safe Mode (if a primary display adapter fails to initialize), open **Device Manager -> Display adapters**, uninstall `nvdriver-windows` (checking "Delete the driver software"), and reinstall the stock NVIDIA Windows driver.

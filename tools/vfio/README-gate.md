# gate-and-package.sh

Host-side runner for the debugger VM gate. Run it from anywhere: `tools/vfio/gate-and-package.sh`.

- Syncs `src/nvidia` and `kernel-wddm` to the `vm-debugger` VM over tar/ssh (`~/VMs/ssh/config`).
- Runs `tools\validate_all.ps1` remotely. Only on `GATE_EXIT=0` does it run `package_driver.ps1 -Sign` and print `PKG <name> <bytes> <sha256>` lines.
- Full output goes to `~/VMs/logs/gate-<HHMMSS>.log`; the script prints a summary from that log and exits non-zero if the gate failed.

Gotcha: tar keeps the host mtimes, so cargo may consider the sources unchanged and skip the rebuild. The remote script resets LastWriteTime to now for every synced file. If the summary shows the WARNING about `Compiling nvdriver-wddm` missing, nothing was rebuilt and the results are not valid.

#!/usr/bin/env bash
# Copies the freshly gated package from the debugger VM to the target VM, swaps the driver, restarts the target
# guest from inside, and waits for it to come back (VFIO test VMs only). Prints the installed .sys SHA-256.
# usage: deploy-target.sh <previous-run-label>   (old klog is kept as nvwin_klog.<label>.txt in the guest)
set -u
CFG="$HOME/VMs/ssh/config"
LABEL="${1:-prev}"
T="ssh -F $CFG vm-target"
ssh -F "$CFG" vm-debugger 'tar -cf - -C C:\src\nvdriver-windows\target package' | $T 'tar -xf - -C C:\pkgtest'
$T '(Get-FileHash C:\pkgtest\package\nvdriver_wddm.sys).Hash' | tail -1
$T "Move-Item C:\\Windows\\Temp\\nvwin_klog.txt C:\\Windows\\Temp\\nvwin_klog.$LABEL.txt -Force -ErrorAction SilentlyContinue; pnputil /delete-driver oem16.inf /uninstall 2>&1 | Out-Null"
sleep 3
$T 'pnputil /add-driver C:\pkgtest\package\nvdriver_wddm.inf /install 2>&1 | Select-String "Failed|installed" | Out-String' | tail -3
$T 'shutdown /r /t 0 /d p:4:1'
sleep 45
until ssh -F "$CFG" -o ConnectTimeout=8 vm-target "echo up" 2>/dev/null | grep -q up; do sleep 8; done
sleep 70
echo DEPLOYED

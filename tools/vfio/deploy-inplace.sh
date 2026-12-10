#!/usr/bin/env bash
# Like deploy-target.sh but reloads the driver in place (uninstall + install + restart-device) without rebooting the
# guest. Falls back to nothing: if the device does not come back OK, it prints FALLBACK_NEEDED and stops.
# usage: deploy-inplace.sh <previous-run-label>
set -u
CFG="$HOME/VMs/ssh/config"
LABEL="${1:-prev}"
T="ssh -F $CFG vm-target"
ssh -F "$CFG" vm-debugger 'tar -cf - -C C:\src\nvdriver-windows\target package' | $T 'tar -xf - -C C:\pkgtest'
$T '(Get-FileHash C:\pkgtest\package\nvdriver_wddm.sys).Hash' | tail -1
$T "Move-Item C:\\Windows\\Temp\\nvwin_klog.txt C:\\Windows\\Temp\\nvwin_klog.$LABEL.txt -Force -ErrorAction SilentlyContinue"
$T '$o=(pnputil /enum-drivers | Out-String) -split "`r?`n`r?`n" | Where-Object { $_ -match "nvdriver_wddm.inf" }; foreach($b in $o){ if($b -match "(oem\d+\.inf)"){ pnputil /delete-driver $Matches[1] /uninstall /force 2>&1 | Out-Null } }'
sleep 3
$T 'pnputil /add-driver C:\pkgtest\package\nvdriver_wddm.inf /install 2>&1 | Select-String "Failed|installed" | Out-String' | tail -3
for i in $(seq 1 20); do
  s=$($T '(Get-PnpDevice -Class Display | Where-Object { $_.FriendlyName -match "nvdriver-windows" } | Select-Object -First 1 -ExpandProperty Status)' 2>/dev/null | tr -d '\r\n ')
  [ "$s" = "OK" ] && { sleep 15; echo DEPLOYED; exit 0; }
  sleep 6
done
echo FALLBACK_NEEDED

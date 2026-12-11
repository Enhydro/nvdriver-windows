#!/usr/bin/env bash
# Read-only post-sign-in Explorer/DWM evidence collection for the current target VM.
# Does not restart, reset, modify PnP state, or write files inside the guest.
set -euo pipefail

CFG="${HOME}/VMs/ssh/config"
OUT="${1:-/tmp/nvdriver-0a179-postsignin}"
mkdir -p "$OUT"

echo "Collecting read-only target evidence into $OUT"
timeout 60s ssh -F "$CFG" -o ConnectTimeout=8 vm-target \
  '$ErrorActionPreference = "Continue"; 
   "=== COLLECTED_AT ==="; Get-Date -Format o; 
   "=== LAST_BOOT ==="; (Get-CimInstance Win32_OperatingSystem).LastBootUpTime; 
   "=== DISPLAY_PNP ==="; Get-PnpDevice -Class Display | Select-Object Status,Problem,FriendlyName,InstanceId | Format-List; 
   "=== DRIVER_SERVICE ==="; Get-Service -Name nvdriver_wddm | Select-Object Name,Status,StartType | Format-List; 
   "=== GUI_PROCESSES ==="; Get-Process explorer,dwm,winlogon,StartMenuExperienceHost -ErrorAction SilentlyContinue | Select-Object ProcessName,Id,Responding,CPU,Threads | Format-Table -AutoSize; 
   "=== GATE_FILES ==="; foreach($n in "nvwin_evo_gate.txt","nvwin_evo_kick_ok.txt"){ $p="C:\Windows\System32\drivers\$n"; if(Test-Path $p){ "$n="+(Get-Content -Raw $p).Trim() } else { "$n=ABSENT" } }; 
   "=== RECENT_EVENTS_30M ==="; $since=(Get-Date).AddMinutes(-30); foreach($spec in @(@{LogName="Application";Id=1002},@{LogName="System";Id=1001},@{LogName="System";Id=4101})){ Get-WinEvent -FilterHashtable @{LogName=$spec.LogName;Id=$spec.Id;StartTime=$since} -ErrorAction SilentlyContinue | Select-Object TimeCreated,Id,ProviderName,Message }; 
   "=== WER_LIVE_KERNEL_EVENTS ==="; Get-WinEvent -FilterHashtable @{LogName="Application";ProviderName="Windows Error Reporting";StartTime=$since} -ErrorAction SilentlyContinue | Where-Object { $_.Message -match "LiveKernelEvent|WATCHDOG" } | Select-Object TimeCreated,Id,Message | Format-List' \
  2>&1 | tee "$OUT/guest-report.txt"

if timeout 30s ssh -F "$CFG" -o ConnectTimeout=8 vm-target \
  'tar -cf - -C C:\Windows\Temp nvwin_klog.txt' 2>/dev/null | tar -xf - -C "$OUT"; then
  echo "KLOG_COPY=success"
else
  echo "KLOG_COPY=unavailable (the guest file may not exist or SSH/tar failed)" | tee -a "$OUT/guest-report.txt"
fi

echo "Evidence saved under $OUT"

#!/usr/bin/env bash
# gate-and-package.sh
#
# Host-side driver for the debugger VM validation gate:
#   1. Sync src/nvidia and kernel-wddm sources to the debugger VM (tar over ssh).
#   2. Run tools\validate_all.ps1 remotely; on GATE_EXIT=0 also run
#      tools\package_driver.ps1 -Sign (adds -IncludeUmd when target\umd\nvdriver_umd64.dll exists; NV_NO_UMD=1 disables) and list target\package with SHA-256.
#   3. Log everything to ~/VMs/logs/gate-<HHMMSS>.log and print a summary.
#
# Gotcha: tar preserves the host mtimes, which can be older than the last
# build, so cargo would think nothing changed. The remote script therefore
# touches LastWriteTime on every synced file. Watch for the
# "Compiling nvdriver-wddm" WARNING in the summary.
set -euo pipefail

REPO="$(cd "$(dirname "${BASH_SOURCE[0]}")/../.." && pwd)"
SSH_CONFIG="$HOME/VMs/ssh/config"
SSH_HOST="vm-debugger"
REMOTE_REPO='C:\src\nvdriver-windows'
LOG_DIR="$HOME/VMs/logs"
mkdir -p "$LOG_DIR"
LOG="$LOG_DIR/gate-$(date +%H%M%S).log"

ssh_debugger() {
    ssh -F "$SSH_CONFIG" "$SSH_HOST" "$@"
}

# Remote PowerShell script, fed over stdin (no quoting on the ssh command line).
PS_SCRIPT=$(cat <<'PS'
$ErrorActionPreference = 'Continue'
$env:Path = 'C:\Users\Makin\AppData\Local\Programs\Python\Python312;C:\Program Files\LLVM\bin;' + "$env:USERPROFILE\.cargo\bin;" + $env:Path
Set-Location C:\src\nvdriver-windows
if ('__NV_FULL_WDDM__' -eq '1') { $env:NV_FULL_WDDM = '1' }

# tar keeps the host mtimes; force "now" so cargo rebuilds the synced sources.
$now = Get-Date
foreach ($root in @('src\nvidia\src', 'kernel-wddm\src')) {
    Get-ChildItem -Path $root -Recurse -File | ForEach-Object { $_.LastWriteTime = $now }
}

powershell -NoProfile -ExecutionPolicy Bypass -File tools\validate_all.ps1
$gate = $LASTEXITCODE
Write-Output "GATE_EXIT=$gate"

$pkg = 0
if ($gate -eq 0) {
    # Stage the clean-room UMD INF entries (UserModeDriverName=nvdriver_umd64.dll) whenever a built UMD exists
    # (build-umd-and-cpl.sh --umd) via -IncludeUmd; without it the tracked INF registers no UMD and DWM falls
    # back to the Microsoft Basic Render Driver. Set NV_NO_UMD=1 to package without it.
    $pkgArgs = @('-Sign')
    if ('__NV_NO_UMD__' -ne '1' -and (Test-Path target\umd\nvdriver_umd64.dll)) {
        $pkgArgs = @('-IncludeUmd', '-Sign')
        Write-Output 'PACKAGE_UMD=1 (target\umd\nvdriver_umd64.dll present)'
    } else {
        Write-Output 'PACKAGE_UMD=0'
    }
    powershell -NoProfile -ExecutionPolicy Bypass -File tools\package_driver.ps1 @pkgArgs
    $pkg = $LASTEXITCODE
    Write-Output "PACKAGE_EXIT=$pkg"
    Get-ChildItem -Path target\package -File | ForEach-Object {
        $h = (Get-FileHash -Algorithm SHA256 -Path $_.FullName).Hash.ToLower()
        Write-Output ("PKG {0} {1} {2}" -f $_.Name, $_.Length, $h)
    }
}

if ($gate -ne 0) { exit $gate }
exit $pkg
PS
)
# Build-mode guard: an unset NV_FULL_WDDM silently builds the display-only KMDOD (builds #165-#167, HANDOFF 0a162).
# Say which one this is, and require an explicit value (1 = full WDDM, 0 = display-only KMDOD).
if [ -z "${NV_FULL_WDDM+x}" ]; then
    echo "ERROR: NV_FULL_WDDM is unset. Use NV_FULL_WDDM=1 for the full WDDM miniport or NV_FULL_WDDM=0 for the display-only KMDOD." >&2
    exit 2
fi
echo "BUILD MODE: $([ "$NV_FULL_WDDM" = 1 ] && echo 'FULL WDDM' || echo 'DISPLAY-ONLY KMDOD')"
PS_SCRIPT="${PS_SCRIPT//__NV_FULL_WDDM__/${NV_FULL_WDDM:-0}}"
PS_SCRIPT="${PS_SCRIPT//__NV_NO_UMD__/${NV_NO_UMD:-0}}"

run_all() {
    cd "$REPO"

    echo "== sync src/nvidia"
    tar -cf - -C src/nvidia src | ssh_debugger "tar -xf - -C C:\\src\\nvdriver-windows\\src\\nvidia" \
        || { echo "ERROR: sync src/nvidia failed"; return 1; }

    echo "== sync src/common (nv-win-abi)"
    tar -cf - -C src common | ssh_debugger "tar -xf - -C C:\\src\\nvdriver-windows\\src" \
        || { echo "ERROR: sync src/common failed"; return 1; }

    echo "== sync kernel-wddm"
    tar -cf - -C kernel-wddm src Cargo.toml | ssh_debugger "tar -xf - -C C:\\src\\nvdriver-windows\\kernel-wddm" \
        || { echo "ERROR: sync kernel-wddm failed"; return 1; }

    echo "== sync tools (build_sys, validate_all, package_driver, INF lint)"
    tar -cf - -C tools build_sys.ps1 validate_all.ps1 package_driver.ps1 \
        check_inf_lint.py inf_lint check_inf_hygiene.py stage_umd_inf.py _pe64_reader.py \
        | ssh_debugger "tar -xf - -C C:\\src\\nvdriver-windows\\tools" \
        || { echo "ERROR: sync tools failed"; return 1; }

    echo "== touch synced sources (tar keeps host mtimes; cargo must see them as changed)"
    printf '%s\n' 'Get-ChildItem -Recurse -File C:\src\nvdriver-windows\kernel-wddm\src,C:\src\nvdriver-windows\src | ForEach-Object { $_.LastWriteTime = Get-Date }' \
        | ssh_debugger 'powershell -NoProfile -Command -'

    echo "== remote gate + package"
    printf '%s\n' "$PS_SCRIPT" | ssh_debugger 'powershell -NoProfile -Command -'
}

set +e
run_all >"$LOG" 2>&1
RC=$?
set -e

echo "Log: $LOG"
echo "---- summary ----"
grep -E 'GATE_EXIT=|PACKAGE_EXIT=|PACKAGE_UMD=|^ERROR:' "$LOG" || true
grep -E 'test result:' "$LOG" || echo "(no 'test result:' lines)"
if grep -q 'Compiling nvdriver-wddm' "$LOG"; then
    echo "Compiling nvdriver-wddm: present"
else
    echo "WARNING: 'Compiling nvdriver-wddm' did NOT appear. Nothing was rebuilt; check the mtime fix and the sync."
fi
grep -E 'largest_stack' "$LOG" || echo "(no largest_stack line)"
grep -E '^PKG ' "$LOG" || echo "(no PKG lines)"

if [ "$RC" -ne 0 ]; then
    echo "FAILED: exit $RC (see $LOG)"
    exit "$RC"
fi

GATE=$(grep -E '^GATE_EXIT=' "$LOG" | tail -n1 | cut -d= -f2 | tr -d '\r ' || true)
if [ "${GATE:-}" != "0" ]; then
    echo "GATE FAILED: GATE_EXIT=${GATE:-missing} (see $LOG)"
    exit 1
fi
echo "GATE PASSED"

#!/usr/bin/env bash
# build-umd-and-cpl.sh
#
# Host-side sync & remote-build helper for the clean-room UMD and the
# Windows control panel, mirroring tools/vfio/gate-and-package.sh:
#   1. Sync ABI/CPL/UMD sources, the staged-package INF, and the
#      build/check tools to the debugger VM (tar over ssh).
#   2. Run the selected remote builds on vm-debugger only:
#      tools\build_umd.ps1 (+ check_umd_module.py gate),
#      tools\build_cpl.ps1, and/or
#      tools\package_driver.ps1 -IncludeUmd -Sign.
#   3. Log everything to ~/VMs/logs/umd-cpl-<HHMMSS>.log and print an
#      artifact SHA-256 summary.
#
# This helper only syncs and builds on vm-debugger. It never modifies
# the local host or any other VM, and it installs/loads no drivers.
#
# Gotcha (same as gate-and-package.sh): tar preserves host mtimes,
# which can be older than the last build, so cargo would think
# nothing changed. The remote script therefore touches LastWriteTime
# on every synced file.
set -euo pipefail

REPO="$(cd "$(dirname "${BASH_SOURCE[0]}")/../.." && pwd)"
SSH_CONFIG="$HOME/VMs/ssh/config"
SSH_HOST="vm-debugger"
REMOTE_REPO='C:\src\nvdriver-windows'
LOG_DIR="$HOME/VMs/logs"

usage() {
    cat <<'EOF'
Usage: build-umd-and-cpl.sh [--umd] [--warp-delegate] [--cpl] [--package-umd]

Sync sources to vm-debugger and run the selected remote build(s) there.

Flags:
  --umd            Build umd\nvdriver-umd via tools\build_umd.ps1 on
                   vm-debugger, then gate target\umd\nvdriver_umd64.dll
                   with tools\check_umd_module.py.
  --warp-delegate  With --umd: build nvdriver-umd with the
                   `warp-delegate` cargo feature instead of plain
                   build_umd.ps1 (still gated by check_umd_module.py).
  --cpl            Build apps/nvdriver-cpl via tools\build_cpl.ps1 on
                   vm-debugger.
  --package-umd    Run tools\package_driver.ps1 -IncludeUmd -Sign on
                   vm-debugger (adds -IncludeCpl when --cpl is set).
  --help           Print this usage and exit 0.

With no component flag (--umd/--cpl/--package-umd), usage is printed
to stderr and the exit code is 2. Builds run on vm-debugger only.
EOF
}

BUILD_UMD=0
WARP_DELEGATE=0
BUILD_CPL=0
PACKAGE_UMD=0
while [ "$#" -gt 0 ]; do
    case "$1" in
        --umd) BUILD_UMD=1 ;;
        --warp-delegate) WARP_DELEGATE=1 ;;
        --cpl) BUILD_CPL=1 ;;
        --package-umd) PACKAGE_UMD=1 ;;
        --help|-h) usage; exit 0 ;;
        *)
            echo "ERROR: unknown flag: $1" >&2
            usage >&2
            exit 2
            ;;
    esac
    shift
done

if [ "$BUILD_UMD" -eq 0 ] && [ "$BUILD_CPL" -eq 0 ] && [ "$PACKAGE_UMD" -eq 0 ]; then
    echo "ERROR: no component flag specified (--umd, --cpl, or --package-umd)" >&2
    usage >&2
    exit 2
fi
if [ "$WARP_DELEGATE" -eq 1 ] && [ "$BUILD_UMD" -eq 0 ]; then
    echo "ERROR: --warp-delegate requires --umd" >&2
    usage >&2
    exit 2
fi

mkdir -p "$LOG_DIR"
LOG="$LOG_DIR/umd-cpl-$(date +%H%M%S).log"

ssh_debugger() {
    ssh -F "$SSH_CONFIG" "$SSH_HOST" "$@"
}

# Remote PowerShell script, fed over stdin (no quoting on the ssh command line).
PS_SCRIPT=$(cat <<'PS'
$ErrorActionPreference = 'Continue'
$env:Path = 'C:\Users\Makin\AppData\Local\Programs\Python\Python312;C:\Program Files\LLVM\bin;' + "$env:USERPROFILE\.cargo\bin;" + $env:Path
Set-Location C:\src\nvdriver-windows

# tar keeps the host mtimes; force "now" so cargo rebuilds the synced sources.
$now = Get-Date
foreach ($root in @('src\common\abi', 'apps\nvdriver-cpl', 'umd\nvdriver-umd', 'packaging\inf', 'tools')) {
    if (Test-Path $root) {
        Get-ChildItem -Path $root -Recurse -File | ForEach-Object { $_.LastWriteTime = $now }
    }
}

$fail = 0

if ('__BUILD_UMD__' -eq '1') {
    if ('__WARP_DELEGATE__' -eq '1') {
        $env:CARGO_TARGET_DIR = 'C:\src\nvdriver-windows\target\umd'
        Push-Location umd\nvdriver-umd
        try {
            cargo fmt --check
            if ($LASTEXITCODE -ne 0) { $fail = $LASTEXITCODE }
            if ($fail -eq 0) {
                cargo clippy --target x86_64-pc-windows-msvc --features warp-delegate --all-targets -- -D warnings
                if ($LASTEXITCODE -ne 0) { $fail = $LASTEXITCODE }
            }
            if ($fail -eq 0) {
                cargo test --target x86_64-pc-windows-msvc --features warp-delegate
                if ($LASTEXITCODE -ne 0) { $fail = $LASTEXITCODE }
            }
            if ($fail -eq 0) {
                cargo build --target x86_64-pc-windows-msvc --release --features warp-delegate
                if ($LASTEXITCODE -ne 0) { $fail = $LASTEXITCODE }
            }
        } finally {
            Pop-Location
        }
        if ($fail -eq 0) {
            $builtWarpDll = 'target\umd\x86_64-pc-windows-msvc\release\nvdriver_umd64.dll'
            if (Test-Path $builtWarpDll) {
                Copy-Item -Force $builtWarpDll 'target\umd\nvdriver_umd64.dll'
            } else {
                Write-Output "UMD build did not produce $builtWarpDll"
                $fail = 1
            }
        }
    } else {
        powershell -NoProfile -ExecutionPolicy Bypass -File tools\build_umd.ps1
        if ($LASTEXITCODE -ne 0) { $fail = $LASTEXITCODE }
    }
    Write-Output "UMD_BUILD_EXIT=$fail"
    if ($fail -eq 0) {
        python tools\check_umd_module.py target\umd\nvdriver_umd64.dll
        if ($LASTEXITCODE -ne 0) { $fail = $LASTEXITCODE }
        Write-Output "UMD_CHECK_EXIT=$fail"
    }
}

if ($fail -eq 0 -and '__BUILD_CPL__' -eq '1') {
    powershell -NoProfile -ExecutionPolicy Bypass -File tools\build_cpl.ps1
    if ($LASTEXITCODE -ne 0) { $fail = $LASTEXITCODE }
    Write-Output "CPL_EXIT=$fail"
}

if ($fail -eq 0 -and '__PACKAGE_UMD__' -eq '1') {
    $pkgArgs = @('-IncludeUmd', '-Sign')
    if ('__INCLUDE_CPL__' -eq '1') { $pkgArgs += '-IncludeCpl' }
    powershell -NoProfile -ExecutionPolicy Bypass -File tools\package_driver.ps1 @pkgArgs
    if ($LASTEXITCODE -ne 0) { $fail = $LASTEXITCODE }
    Write-Output "PACKAGE_EXIT=$fail"
    if (Test-Path target\package) {
        Get-ChildItem -Path target\package -File | ForEach-Object {
            $h = (Get-FileHash -Algorithm SHA256 -Path $_.FullName).Hash.ToLower()
            Write-Output ("PKG {0} {1} {2}" -f $_.Name, $_.Length, $h)
        }
    }
}

exit $fail
PS
)
PS_SCRIPT="${PS_SCRIPT//__BUILD_UMD__/$BUILD_UMD}"
PS_SCRIPT="${PS_SCRIPT//__WARP_DELEGATE__/$WARP_DELEGATE}"
PS_SCRIPT="${PS_SCRIPT//__BUILD_CPL__/$BUILD_CPL}"
PS_SCRIPT="${PS_SCRIPT//__PACKAGE_UMD__/$PACKAGE_UMD}"
PS_SCRIPT="${PS_SCRIPT//__INCLUDE_CPL__/$BUILD_CPL}"

sync_tree() {
    # $1 = label, $2 = tar source dir (-C relative to repo), $3 = remote dir,
    # remaining args = paths inside the source dir, tar-only args after --.
    local label="$1" src_dir="$2" remote_dir="$3"
    shift 3
    echo "== sync $label"
    tar -cf - -C "$REPO/$src_dir" "$@" | ssh_debugger "tar -xf - -C $remote_dir" \
        || { echo "ERROR: sync $label failed"; return 1; }
}

run_all() {
    cd "$REPO"

    sync_tree "src/common/abi" "src/common" "C:\\src\\nvdriver-windows\\src\\common" abi
    sync_tree "apps/nvdriver-cpl" "apps" "C:\\src\\nvdriver-windows\\apps" nvdriver-cpl

    if [ "$BUILD_UMD" -eq 1 ] || [ "$WARP_DELEGATE" -eq 1 ] || [ "$PACKAGE_UMD" -eq 1 ] || [ -d "$REPO/umd/nvdriver-umd" ]; then
        if [ -d "$REPO/umd/nvdriver-umd" ]; then
            sync_tree "umd/nvdriver-umd" "umd" "C:\\src\\nvdriver-windows\\umd" nvdriver-umd
        else
            echo "== sync umd/nvdriver-umd skipped (directory not present)"
        fi
    fi

    sync_tree "packaging/inf/nvdriver_wddm.inf" "packaging/inf" "C:\\src\\nvdriver-windows\\packaging\\inf" nvdriver_wddm.inf
    sync_tree "tools" "tools" "C:\\src\\nvdriver-windows\\tools" \
        build_umd.ps1 build_cpl.ps1 check_umd_module.py stage_umd_inf.py \
        check_inf_hygiene.py _pe64_reader.py package_driver.ps1

    echo "== touch synced sources (tar keeps host mtimes; cargo must see them as changed)"
    printf '%s\n' 'foreach ($r in @("C:\src\nvdriver-windows\src\common\abi","C:\src\nvdriver-windows\apps\nvdriver-cpl","C:\src\nvdriver-windows\umd\nvdriver-umd","C:\src\nvdriver-windows\packaging\inf","C:\src\nvdriver-windows\tools")) { if (Test-Path $r) { Get-ChildItem -Path $r -Recurse -File | ForEach-Object { $_.LastWriteTime = Get-Date } } }' \
        | ssh_debugger 'powershell -NoProfile -Command -'

    echo "== remote UMD/CPL build + package"
    printf '%s\n' "$PS_SCRIPT" | ssh_debugger 'powershell -NoProfile -Command -'
}

set +e
run_all >"$LOG" 2>&1
RC=$?
set -e

echo "Log: $LOG"
echo "---- summary ----"
grep -E 'UMD_BUILD_EXIT=|UMD_CHECK_EXIT=|CPL_EXIT=|PACKAGE_EXIT=|^ERROR:' "$LOG" || true
grep -E 'test result:' "$LOG" || echo "(no 'test result:' lines)"
if grep -q 'Compiling nvdriver-umd' "$LOG"; then
    echo "Compiling nvdriver-umd: present"
elif [ "$BUILD_UMD" -eq 1 ]; then
    echo "WARNING: 'Compiling nvdriver-umd' did NOT appear. Nothing was rebuilt; check the mtime fix and the sync."
fi
grep -E '^PKG ' "$LOG" || echo "(no PKG lines)"

if [ "$RC" -ne 0 ]; then
    echo "FAILED: exit $RC (see $LOG)"
    exit "$RC"
fi
echo "BUILD PASSED"

#!/usr/bin/env bash
# Copies the freshly gated package from the debugger VM to the target VM, swaps the driver, restarts the target
# guest from inside, and waits for it to come back (VFIO test VMs only). Prints the installed .sys SHA-256.
# usage: deploy-target.sh <previous-run-label>   (old klog is kept as nvwin_klog.<label>.txt in the guest)
#
# Hardened (P4-25): every ssh/tar stage is checked explicitly and fails
# loudly with `DEPLOY_ERROR: <stage>: <reason>` + non-zero exit instead
# of silently continuing (e.g. missing C:\pkgtest on a restored guest,
# or an untrusted test certificate rejected by pnputil). No `set -e`:
# several legacy steps tolerate benign non-zero results, so failures
# are handled per-stage below. The guest restart at the end is the
# pre-existing, intended VM-only restart for this deploy path.
set -uo pipefail
CFG="$HOME/VMs/ssh/config"
LABEL="${1:-prev}"
T="ssh -F $CFG vm-target"

deploy_error() {
    echo "DEPLOY_ERROR: $1: $2" >&2
    exit 1
}

# Non-fatal: stages whose non-zero status is benign on a fresh/restored guest.
deploy_warn() {
    echo "DEPLOY_WARN: $1: $2" >&2
}

# Prepare the guest staging dir and drop any stale extracted package so
# builds never mix (a restored guest may not have C:\pkgtest at all).
$T 'New-Item -ItemType Directory -Force C:\pkgtest | Out-Null; if (Test-Path C:\pkgtest\package) { Remove-Item -Recurse -Force C:\pkgtest\package }' \
    || deploy_error "prepare-guest-dir" "could not create/clean C:\\pkgtest on vm-target (exit $?)"

ssh -F "$CFG" vm-debugger 'tar -cf - -C C:\src\nvdriver-windows\target package' | $T 'tar -xf - -C C:\pkgtest' \
    || deploy_error "extract-package" "tar-over-ssh pipeline failed (exit $?)"

guest_hash=$($T '(Get-FileHash C:\pkgtest\package\nvdriver_wddm.sys).Hash' 2>/dev/null | tail -1 | tr -d '\r\n ')
[ -n "$guest_hash" ] || deploy_error "hash-guest" "could not read guest nvdriver_wddm.sys hash after extraction"
debugger_hash=$(ssh -F "$CFG" vm-debugger '(Get-FileHash C:\src\nvdriver-windows\target\package\nvdriver_wddm.sys).Hash' 2>/dev/null | tail -1 | tr -d '\r\n ')
[ -n "$debugger_hash" ] || deploy_error "hash-debugger" "could not read debugger nvdriver_wddm.sys hash"
echo "SYS_SHA256 guest=$guest_hash debugger=$debugger_hash"
[ "$guest_hash" = "$debugger_hash" ] \
    || deploy_error "hash-mismatch" "guest=$guest_hash debugger=$debugger_hash"

$T "Move-Item C:\\Windows\\Temp\\nvwin_klog.txt C:\\Windows\\Temp\\nvwin_klog.$LABEL.txt -Force -ErrorAction SilentlyContinue; pnputil /delete-driver oem16.inf /uninstall 2>&1 | Out-Null" \
    || deploy_warn "rotate-klog-and-delete-old" "klog rotation / old-driver deletion reported non-zero (exit $?); benign on a fresh guest"
sleep 3

# Trust the package test certificate (exported by package_driver.ps1 -Sign
# as nvdriver_wddm_test.cer) before pnputil, or add-driver is rejected
# with 'not trusted by the trust provider'. Older packages without the
# .cer skip the import instead of failing.
cert_out=$($T 'if (Test-Path C:\pkgtest\package\nvdriver_wddm_test.cer) { Import-Certificate -FilePath C:\pkgtest\package\nvdriver_wddm_test.cer -CertStoreLocation Cert:\LocalMachine\Root | Out-Null; Import-Certificate -FilePath C:\pkgtest\package\nvdriver_wddm_test.cer -CertStoreLocation Cert:\LocalMachine\TrustedPublisher | Out-Null; "CERT_IMPORTED nvdriver_wddm_test.cer into LocalMachine\\Root and LocalMachine\\TrustedPublisher" } else { "CERT_ABSENT C:\\pkgtest\\package\\nvdriver_wddm_test.cer (skipping import; older package)" }' 2>&1) \
    || deploy_error "import-cert" "certificate import over ssh failed (exit $?)"
printf '%s\n' "$cert_out"

add_out=$($T '$o = pnputil /add-driver C:\pkgtest\package\nvdriver_wddm.inf /install 2>&1; $rc = $LASTEXITCODE; ($o | Select-String "Failed|installed" | Out-String).Trim(); Write-Output "PNPUTIL_EXIT=$rc"' 2>&1) \
    || deploy_error "pnputil-add-driver" "pnputil invocation over ssh failed (exit $?); output: $add_out"
printf '%s\n' "$add_out"
pnputil_exit=$(printf '%s\n' "$add_out" | grep -o 'PNPUTIL_EXIT=[0-9]*' | tail -1 | cut -d= -f2)
[ -n "$pnputil_exit" ] || deploy_error "pnputil-add-driver" "no PNPUTIL_EXIT marker in pnputil output: $add_out"
# 3010 = ERROR_SUCCESS_REBOOT_REQUIRED (driver installed, reboot pending) is success.
[ "$pnputil_exit" = "0" ] || [ "$pnputil_exit" = "3010" ] || deploy_error "pnputil-add-driver" "pnputil /add-driver exited $pnputil_exit: $add_out"

$T 'shutdown /r /t 0 /d p:4:1'
sleep 45
until ssh -F "$CFG" -o ConnectTimeout=8 vm-target "echo up" 2>/dev/null | grep -q up; do sleep 8; done
sleep 70
echo DEPLOYED

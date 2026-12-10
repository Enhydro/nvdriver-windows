# Builds `apps/nvdriver-cpl` as a Windows user-mode control panel executable (`nvdriver-cpl.exe`).
# Build-only and host-safe: it never installs or loads drivers, never modifies the
# registry/system state, and never touches Secure Boot or bcdedit.
param(
    [switch]$Release = $true
)

$ErrorActionPreference = "Stop"
$RepoRoot = Split-Path -Parent $PSScriptRoot
$CplDir = Join-Path $RepoRoot "apps\nvdriver-cpl"
$CplManifest = Join-Path $CplDir "Cargo.toml"
if (-not (Test-Path $CplManifest)) {
    throw "Control panel manifest not found at $CplManifest"
}
$OutDir = Join-Path $RepoRoot "target\cpl"
$OutExe = Join-Path $OutDir "release\nvdriver-cpl.exe"

New-Item -ItemType Directory -Force -Path $OutDir | Out-Null

# Isolate control-panel artifacts from the kernel-driver build output.
$env:CARGO_TARGET_DIR = $OutDir

Push-Location $CplDir
try {
    cargo fmt --manifest-path $CplManifest --check
    if ($LASTEXITCODE -ne 0) {
        throw "cargo fmt --check for nvdriver-cpl failed with exit code $LASTEXITCODE"
    }
    cargo clippy --manifest-path $CplManifest --all-targets -- -D warnings
    if ($LASTEXITCODE -ne 0) {
        throw "cargo clippy for nvdriver-cpl failed with exit code $LASTEXITCODE"
    }
    cargo test --manifest-path $CplManifest
    if ($LASTEXITCODE -ne 0) {
        throw "cargo test for nvdriver-cpl failed with exit code $LASTEXITCODE"
    }
    cargo build --manifest-path $CplManifest --release
    if ($LASTEXITCODE -ne 0) {
        throw "cargo build for nvdriver-cpl failed with exit code $LASTEXITCODE"
    }
} finally {
    Pop-Location
}

if (-not (Test-Path $OutExe)) {
    throw "Expected built control panel executable not found at $OutExe"
}

$Info = Get-Item $OutExe
$Hash = (Get-FileHash -Algorithm SHA256 $OutExe).Hash.ToLowerInvariant()
Write-Output "Built $OutExe ($($Info.Length) bytes, SHA-256: $Hash)"

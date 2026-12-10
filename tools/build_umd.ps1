# Builds `umd/nvdriver-umd` as a pure-Rust Windows user-mode D3D11 driver DLL (`nvdriver_umd64.dll`)
# targeting `x86_64-pc-windows-msvc`.
# Build-only and host-safe: it never installs or loads drivers, never modifies the
# registry/system state, and never changes boot configuration.
param(
    [switch]$Release = $true,
    [string]$TargetDir = "",
    [switch]$WarpDelegate
)

$ErrorActionPreference = "Stop"
$RepoRoot = Split-Path -Parent $PSScriptRoot
$UmdDir = Join-Path $RepoRoot "umd\nvdriver-umd"
$UmdManifest = Join-Path $UmdDir "Cargo.toml"
if (-not (Test-Path $UmdManifest)) {
    throw "UMD manifest not found at $UmdManifest (scaffold umd\nvdriver-umd first)"
}
if ([string]::IsNullOrWhiteSpace($TargetDir)) {
    $TargetDir = Join-Path $RepoRoot "target\umd"
}
$OutDir = $TargetDir
$ProfileDir = if ($Release) { "release" } else { "debug" }
$BuiltDll = Join-Path $OutDir "x86_64-pc-windows-msvc\$ProfileDir\nvdriver_umd64.dll"
$OutDll = Join-Path $OutDir "nvdriver_umd64.dll"

New-Item -ItemType Directory -Force -Path $OutDir | Out-Null

# Isolate UMD artifacts from the kernel-driver and control-panel build output.
$env:CARGO_TARGET_DIR = $OutDir

# Statically link the MSVC CRT so dwm.exe can load this DLL on clean Windows
# installs without a separately installed VC++ runtime (avoids STATUS_DLL_NOT_FOUND).
if ([string]::IsNullOrWhiteSpace($env:RUSTFLAGS) -or $env:RUSTFLAGS -notmatch [regex]::Escape("-C target-feature=+crt-static")) {
    if ([string]::IsNullOrWhiteSpace($env:RUSTFLAGS)) {
        $env:RUSTFLAGS = "-C target-feature=+crt-static"
    } else {
        $env:RUSTFLAGS = "$env:RUSTFLAGS -C target-feature=+crt-static"
    }
}

$FeatureArgs = @()
if ($WarpDelegate) { $FeatureArgs = @("--features", "warp-delegate") }

Push-Location $UmdDir
try {
    cargo fmt --manifest-path $UmdManifest --check
    if ($LASTEXITCODE -ne 0) {
        throw "cargo fmt --check for nvdriver-umd failed with exit code $LASTEXITCODE"
    }
    cargo clippy --manifest-path $UmdManifest --target x86_64-pc-windows-msvc @FeatureArgs --all-targets -- -D warnings
    if ($LASTEXITCODE -ne 0) {
        throw "cargo clippy for nvdriver-umd failed with exit code $LASTEXITCODE"
    }
    cargo test --manifest-path $UmdManifest --target x86_64-pc-windows-msvc @FeatureArgs
    if ($LASTEXITCODE -ne 0) {
        throw "cargo test for nvdriver-umd failed with exit code $LASTEXITCODE"
    }
    $BuildArgs = @("build", "--manifest-path", $UmdManifest, "--target", "x86_64-pc-windows-msvc")
    if ($Release) { $BuildArgs += "--release" }
    $BuildArgs += $FeatureArgs
    cargo @BuildArgs
    if ($LASTEXITCODE -ne 0) {
        throw "cargo build for nvdriver-umd failed with exit code $LASTEXITCODE"
    }
} finally {
    Pop-Location
}

if (-not (Test-Path $BuiltDll)) {
    throw "Expected built UMD DLL not found at $BuiltDll"
}

Copy-Item -Force $BuiltDll $OutDll
$Info = Get-Item $OutDll
$Hash = (Get-FileHash -Algorithm SHA256 $OutDll).Hash.ToLowerInvariant()
Write-Output "Built $OutDll ($($Info.Length) bytes, SHA-256: $Hash)"

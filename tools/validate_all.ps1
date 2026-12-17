# One-command offline validation gate for nvdriver-windows.
# Mirrors `nvdriver/tools/validate_all.sh`.
$ErrorActionPreference = "Stop"
$RepoRoot = Split-Path -Parent $PSScriptRoot

function Invoke-Step {
    param(
        [string]$Name,
        [scriptblock]$Action
    )
    Write-Output "=== [GATE] $Name ==="
    # PS 5.1 turns native-command stderr (e.g. cargo progress) into a terminating
    # NativeCommandError under "Stop". Scope "Continue" to the native call so the
    # explicit $LASTEXITCODE check below remains the single gate verdict.
    $prevEAP = $ErrorActionPreference
    $ErrorActionPreference = "Continue"
    try {
        & $Action
    } finally {
        $ErrorActionPreference = $prevEAP
    }
    if ($LASTEXITCODE -ne 0) {
        throw "Validation step '$Name' failed with exit code $LASTEXITCODE"
    }
}

Push-Location $RepoRoot
try {
    Invoke-Step "1/7 cargo fmt --check (workspace)" {
        cargo fmt --all -- --check
    }

    Invoke-Step "2/7 cargo fmt --check (kernel-wddm)" {
        cargo fmt --manifest-path (Join-Path $RepoRoot "kernel-wddm\Cargo.toml") --all -- --check
    }

    Invoke-Step "3/7 cargo clippy -D warnings (workspace)" {
        cargo clippy --workspace --all-targets -- -D warnings
    }

    Invoke-Step "4/7 cargo test (workspace: nv-win-abi + nv-win-core)" {
        cargo test --workspace
    }

    # Fail-closed offline INF lint: must pass before the .sys build.
    Invoke-Step "5/7 offline INF lint (packaging\inf\nvdriver_wddm.inf)" {
        python (Join-Path $RepoRoot "tools\check_inf_lint.py") (Join-Path $RepoRoot "packaging\inf\nvdriver_wddm.inf")
    }

    Invoke-Step "6/7 build pure-Rust WDDM .sys (kernel-wddm)" {
        powershell -NoProfile -ExecutionPolicy Bypass -File (Join-Path $RepoRoot "tools\build_sys.ps1")
    }

    Invoke-Step "7/7 PE32+ kernel hygiene gate + gate self-tests" {
        python (Join-Path $RepoRoot "tools\check_kernel_module.py") (Join-Path $RepoRoot "target\wddm\nvdriver_wddm.sys")
        if ($LASTEXITCODE -ne 0) { return }
        python (Join-Path $RepoRoot "tests\kernel-module-gate\test_pe_gate_cases.py") -v
    }

    Write-Output "=== ALL 7/7 VALIDATION GATES PASSED ==="
} finally {
    Pop-Location
}

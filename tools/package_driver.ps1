<#
.SYNOPSIS
    Stages a clean-room Windows driver package (nvdriver_wddm.sys + nvdriver_wddm.inf),
    generates nvdriver_wddm.cat with x64 WDK inf2cat.exe, and test-signs with
    signtool.exe when -Sign is set.

.DESCRIPTION
    NEVER modifies host bcdedit, NEVER installs or loads the driver onto the host OS.
    Intended for preparing a disposable test-signed VFIO VM package (Wave 15).
    Every staged INF copy (plain, -IncludeUmd, -StageHostUmdData) is
    checked fail-closed with tools\check_inf_lint.py. When infverif.exe
    is on PATH, the final staged INF is also checked with `infverif /v`;
    otherwise that optional step prints an explicit [SKIPPED] line.
#>
[CmdletBinding()]
param(
    [string]$OutDir = "",
    [switch]$Sign,
    [switch]$StageHostUmdData,
    [switch]$IncludeCpl,
    [switch]$IncludeUmd,
    [string]$CertSubject = "CN=nvdriver-windows Test Signing"
)

$ErrorActionPreference = "Stop"
if ($env:NV_FULL_WDDM -ne "1") {
    throw "NV_FULL_WDDM=1 is required (full WDDM build); refusing unset, empty, or non-1 values."
}
$RepoRoot = Split-Path -Parent $PSScriptRoot
if ([string]::IsNullOrWhiteSpace($OutDir)) {
    $OutDir = Join-Path $RepoRoot "target\package"
}

if ($IncludeUmd -and $StageHostUmdData) {
    throw "-IncludeUmd and -StageHostUmdData are mutually exclusive: stage either the clean-room UMD or host UMD data, not both."
}

function Invoke-StagedInfLint {
    param(
        [string]$InfFile,
        [string]$Label
    )
    if (-not (Test-Path $InfFile)) {
        throw "Missing staged INF for lint ($Label): $InfFile"
    }
    python (Join-Path $PSScriptRoot "check_inf_lint.py") $InfFile
    if ($LASTEXITCODE -ne 0) {
        throw "INF lint failed on $Label staged INF $InfFile ($LASTEXITCODE)"
    }
    Write-Output "[PASS] INF lint ($Label): $InfFile"
}

function Invoke-OptionalInfVerif {
    param([string]$InfFile)
    $InfVerif = Get-Command "infverif.exe" -ErrorAction SilentlyContinue |
        Select-Object -First 1
    if (-not $InfVerif) {
        Write-Output "[SKIPPED] infverif /v on $InfFile (infverif.exe not found on PATH)"
        return
    }
    Write-Host "Running infverif /v on $InfFile ($($InfVerif.Source))"
    & $InfVerif.Source /v $InfFile
    if ($LASTEXITCODE -ne 0) {
        throw "infverif /v failed on $InfFile ($LASTEXITCODE)"
    }
    Write-Output "[PASS] infverif /v on $InfFile"
}

$SysPath = Join-Path $RepoRoot "target\wddm\nvdriver_wddm.sys"
$InfPath = Join-Path $RepoRoot "packaging\inf\nvdriver_wddm.inf"
$StagedInf = Join-Path $OutDir "nvdriver_wddm.inf"

if (-not (Test-Path $SysPath)) {
    throw "Missing $SysPath. Run tools\validate_all.ps1 first."
}
if (-not (Test-Path $InfPath)) {
    throw "Missing $InfPath."
}

New-Item -ItemType Directory -Force -Path $OutDir | Out-Null
Copy-Item -Force $SysPath (Join-Path $OutDir "nvdriver_wddm.sys")
Copy-Item -Force $InfPath $StagedInf
Invoke-StagedInfLint $StagedInf "staged-copy"

if ($IncludeCpl) {
    $CplPath = Join-Path $RepoRoot "target\cpl\release\nvdriver-cpl.exe"
    if (-not (Test-Path $CplPath)) {
        throw "Missing $CplPath. Run tools\build_cpl.ps1 first."
    }
    Copy-Item -Force $CplPath (Join-Path $OutDir "nvdriver-cpl.exe")
    $CplHash = (Get-FileHash (Join-Path $OutDir "nvdriver-cpl.exe") -Algorithm SHA256).Hash.ToLowerInvariant()
    Write-Host "Staged control panel in $OutDir (SHA-256: $CplHash)"
}

if ($IncludeUmd) {
    $UmdPath = Join-Path $RepoRoot "target\umd\nvdriver_umd64.dll"
    if (-not (Test-Path $UmdPath)) {
        throw "Missing $UmdPath. Run tools\build_umd.ps1 first."
    }
    python (Join-Path $PSScriptRoot "check_umd_module.py") $UmdPath
    if ($LASTEXITCODE -ne 0) { throw "UMD hygiene gate failed for $UmdPath ($LASTEXITCODE)" }
    Copy-Item -Force $UmdPath (Join-Path $OutDir "nvdriver_umd64.dll")
    $UmdHash = (Get-FileHash (Join-Path $OutDir "nvdriver_umd64.dll") -Algorithm SHA256).Hash.ToLowerInvariant()
    Write-Host "Staged UMD DLL in $OutDir (SHA-256: $UmdHash)"
    python (Join-Path $PSScriptRoot "stage_umd_inf.py") $StagedInf --umd-name nvdriver_umd64.dll
    if ($LASTEXITCODE -ne 0) { throw "stage_umd_inf.py failed on the staged INF ($LASTEXITCODE)" }
    Invoke-StagedInfLint $StagedInf "staged-umd"
}

if ($StageHostUmdData) {
    $hostCubins = Get-ChildItem "C:\Windows\System32\DriverStore\FileRepository\nv_dispi.inf_*\nvcubins.bin" -ErrorAction SilentlyContinue |
        Select-Object -First 1 -ExpandProperty FullName
    if ($hostCubins) {
        $hostUmdDir = Split-Path -Parent $hostCubins
        Copy-Item -Force $hostCubins (Join-Path $OutDir "nvcubins.bin")
        $txt = Get-Content $StagedInf -Raw
        $txt = $txt -replace "nvdriver_wddm\.sys = 1", "nvdriver_wddm.sys = 1`r`nnvcubins.bin = 1"
        $txt = $txt -replace "(?m)^nvdriver_wddm\.sys\r?$", "nvdriver_wddm.sys`r`nnvcubins.bin"
        $nvldumdx = Join-Path $hostUmdDir "nvldumdx.dll"
        $nvd3d12scx = Join-Path $hostUmdDir "nvd3d12scx.dll"
        $nvoglv64 = Join-Path $hostUmdDir "nvoglv64.dll"
        if (Test-Path $nvldumdx) {
            $txt = $txt -replace '"nvwgf2umx\.dll","nvwgf2umx\.dll","nvwgf2umx\.dll","nvwgf2umx\.dll"', "`"$nvldumdx`",`"$nvldumdx`",`"$nvldumdx`",`"$nvldumdx`""
            $txt = $txt -replace '"nvwgf2umx","nvwgf2umx","nvwgf2umx","nvwgf2umx"', "`"$nvldumdx`",`"$nvldumdx`",`"$nvldumdx`",`"$nvldumdx`""
            if ($txt -notlike "*nvldumdx*") {
                Write-Warning "Staged INF carries no stock UMD registration to rewrite (tracked template is no-UMD since the F1 safe subset); host UMD paths were NOT registered. Use -IncludeUmd for the clean-room UMD."
            }
        }
        if (Test-Path $nvoglv64) {
            $txt = $txt -replace '"nvoglv64\.dll"', "`"$nvoglv64`""
        }
        if (Test-Path $nvd3d12scx) {
            $txt = $txt -replace '(HKR,, OpenGLVersion,.*)', "`$1`r`nHKR,, UserModeDriverCompiler,            0x00000000, `"$nvd3d12scx`""
        }
        [System.IO.File]::WriteAllText($StagedInf, $txt)
        Invoke-StagedInfLint $StagedInf "staged-host-umd"
        Write-Host "Staged host UMD companion data & DriverStore loader paths from $hostUmdDir (gitignored target/package only)"
    }
} else {
    $stale = Join-Path $OutDir "nvcubins.bin"
    if (Test-Path $stale) { Remove-Item -Force $stale }
}

Write-Host "Staged clean-room package in $OutDir"
Get-FileHash (Join-Path $OutDir "nvdriver_wddm.sys") -Algorithm SHA256 | Format-List

# Optional Windows-side INF validation on the exact final staged copy.
# Skipped explicitly when infverif.exe is not on PATH (never silent).
Invoke-OptionalInfVerif $StagedInf

$Inf2Cat = Get-ChildItem "C:\Program Files (x86)\Windows Kits\10\bin" -Recurse -Filter "inf2cat.exe" -ErrorAction SilentlyContinue |
    Where-Object { $_.FullName -match "x64" } |
    Select-Object -First 1 -ExpandProperty FullName
$SignTool = Get-ChildItem "C:\Program Files (x86)\Windows Kits\10\bin" -Recurse -Filter "signtool.exe" -ErrorAction SilentlyContinue |
    Where-Object { $_.FullName -match "x64" } |
    Select-Object -First 1 -ExpandProperty FullName

if (-not $Inf2Cat) {
    throw "x64 WDK inf2cat.exe not found under Windows Kits."
}
Write-Host "Running inf2cat: $Inf2Cat"
& $Inf2Cat /driver:$OutDir /os:10_VB_X64 /verbose
if ($LASTEXITCODE -ne 0) { throw "inf2cat failed ($LASTEXITCODE)" }

if ($Sign) {
    $CatPath = Join-Path $OutDir "nvdriver_wddm.cat"
    if (-not (Test-Path $CatPath)) {
        throw "Missing $CatPath. inf2cat did not produce the catalog required by -Sign."
    }
    if (-not $SignTool) {
        throw "signtool.exe not found under Windows Kits."
    }
    $StorePath = "Cert:\LocalMachine\My"
    $SignStoreArg = "/sm"
    $Cert = Get-ChildItem $StorePath -ErrorAction SilentlyContinue | Where-Object { $_.Subject -eq $CertSubject } | Select-Object -First 1
    if (-not $Cert) {
        Write-Host "Creating self-signed test certificate ($CertSubject) in $StorePath"
        $Cert = New-SelfSignedCertificate -Type CodeSigningCert -Subject $CertSubject -CertStoreLocation $StorePath -KeyExportPolicy Exportable
    }
    $CerPath = Join-Path $OutDir "nvdriver_wddm_test.cer"
    Export-Certificate -Cert $Cert -FilePath $CerPath -Force | Out-Null
    $Targets = @((Join-Path $OutDir "nvdriver_wddm.sys"), $CatPath)
    if ($IncludeCpl) { $Targets += (Join-Path $OutDir "nvdriver-cpl.exe") }
    if ($IncludeUmd) { $Targets += (Join-Path $OutDir "nvdriver_umd64.dll") }
    foreach ($t in $Targets) {
        Write-Host "Test-signing $t"
        & $SignTool sign /v /fd SHA256 $SignStoreArg /s My /sha1 $Cert.Thumbprint $t
        if ($LASTEXITCODE -ne 0) { throw "signtool failed on $t ($LASTEXITCODE)" }
    }
}

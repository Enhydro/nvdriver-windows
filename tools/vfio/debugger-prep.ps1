<#
.SYNOPSIS
    One-time preparation of the DEBUGGER VM (run inside it, elevated PowerShell).
    It hosts WinDbg and receives KDNET from the target VM over the private debug link.
#>
param([int]$Port = 50000)
$ErrorActionPreference = 'Stop'
if (-not ([Security.Principal.WindowsPrincipal][Security.Principal.WindowsIdentity]::GetCurrent()).IsInRole('Administrators')) { throw 'Run elevated.' }
$nic = Get-NetAdapter | Where-Object { $_.MacAddress -eq '52-54-00-77-00-01' }
if (-not $nic) { throw 'Debug NIC not found: launch with ROLE=debugger tools/vfio/run-vm.sh.' }
New-NetIPAddress -InterfaceIndex $nic.ifIndex -IPAddress 192.168.77.1 -PrefixLength 24 -ErrorAction SilentlyContinue | Out-Null
# KDNET is UDP; allow it on the private link only.
Set-NetConnectionProfile -InterfaceIndex $nic.ifIndex -NetworkCategory Private -ErrorAction SilentlyContinue
New-NetFirewallRule -DisplayName 'KDNET (nvdriver debug link)' -Direction Inbound -Protocol UDP -LocalPort $Port -InterfaceAlias $nic.Name -Action Allow -ErrorAction SilentlyContinue | Out-Null
winget install --id Microsoft.WinDbg --source winget --accept-package-agreements --accept-source-agreements
Write-Host "Attach with: windbg -k net:port=$Port,key=<key printed by guest-prep.ps1 on the target>"
Write-Host 'Record the key and SHAs in HANDOFF.md before any driver load.'

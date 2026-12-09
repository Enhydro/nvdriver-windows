<#
.SYNOPSIS
    One-time preparation of the DISPOSABLE test VM (run inside the guest, elevated PowerShell).
    Never run this on a bare-metal / daily-driver Windows install (AGENTS.md section 2).
.DESCRIPTION
    - test-signing on (documented Microsoft test mode; guest Secure Boot is already off in this VM)
    - kernel debugging over KDNET (UDP) toward the host-side debugger
    - complete/kernel memory dump on bugcheck, no auto-reboot loop hiding the stop code
#>
param(
    [string]$HostIp = '192.168.77.1',   # debugger VM on the private debug link
    [int]$Port = 50000
)
$ErrorActionPreference = 'Stop'
if (-not ([Security.Principal.WindowsPrincipal][Security.Principal.WindowsIdentity]::GetCurrent()).IsInRole('Administrators')) { throw 'Run elevated.' }
if ((Get-CimInstance Win32_ComputerSystem).Model -notmatch 'Standard PC|QEMU|Virtual') { throw 'Refusing: this does not look like the test VM.' }

# Static IP on the private debug NIC (MAC 52:54:00:77:00:02, see run-vm.sh).
$nic = Get-NetAdapter | Where-Object { $_.MacAddress -eq '52-54-00-77-00-02' }
if (-not $nic) { throw 'Debug NIC not found: launch the target VM with the current run-vm.sh.' }
New-NetIPAddress -InterfaceIndex $nic.ifIndex -IPAddress 192.168.77.2 -PrefixLength 24 -ErrorAction SilentlyContinue | Out-Null
Set-NetConnectionProfile -InterfaceIndex $nic.ifIndex -NetworkCategory Private -ErrorAction SilentlyContinue
bcdedit /set testsigning on | Out-Host
bcdedit /debug on | Out-Host
bcdedit /dbgsettings net hostip:$HostIp port:$Port | Out-Host   # prints the generated key; record it in HANDOFF.md
# Kernel memory dump to %SystemRoot%\MEMORY.DMP, keep the blue screen visible.
reg add 'HKLM\SYSTEM\CurrentControlSet\Control\CrashControl' /v CrashDumpEnabled /t REG_DWORD /d 2 /f | Out-Host
reg add 'HKLM\SYSTEM\CurrentControlSet\Control\CrashControl' /v AutoReboot /t REG_DWORD /d 0 /f | Out-Host
reg add 'HKLM\SYSTEM\CurrentControlSet\Control\CrashControl' /v Overwrite /t REG_DWORD /d 1 /f | Out-Host
Write-Host 'Done. Reboot the guest (it is a disposable VM) for testsigning/debug to take effect.'

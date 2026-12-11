#!/usr/bin/env bash
# Disposable Windows 11 test VM for nvdriver-windows (QEMU/KVM + OVMF + swtpm).
#   run-vm.sh install <iso>   boot installer, virtual display only (no GPU passthrough)
#   run-vm.sh run             boot installed guest, virtual display only
#   run-vm.sh gpu <pci-addr>  boot guest with a vfio-pci GPU passed through (+ virtual display kept)
# The GPU must already be bound to vfio-pci (see tools/vfio/README.md); this script never rebinds
# or resets any device. Every run is bounded by VM_TIMEOUT (default 4h) per AGENTS.md section 2.
#
# Two roles share a private debug link (UDP sockets on localhost, order-independent):
#   ROLE=target   (default) VM_DIR=~/VMs/nvdriver-win   debug NIC 192.168.77.2  -> runs nvdriver_wddm.sys
#   ROLE=debugger           VM_DIR=~/VMs/nvdriver-dbg   debug NIC 192.168.77.1  -> runs WinDbg (KDNET host)
# Set the static IPs inside each guest (tools/vfio/guest-prep.ps1 / debugger-prep.ps1).
set -euo pipefail
ROLE="${ROLE:-target}"
case "$ROLE" in
  target)   VM_DIR="${VM_DIR:-$HOME/VMs/nvdriver-win}"; SMP="${SMP:-8}"; MEM="${MEM:-8G}"
            DBG_MAC=52:54:00:77:00:02; DBG_NET="udp=127.0.0.1:5557,localaddr=127.0.0.1:5556"; SSH_PORT=2223 ;;
  debugger) VM_DIR="${VM_DIR:-$HOME/VMs/nvdriver-dbg}"; SMP="${SMP:-4}"; MEM="${MEM:-8G}"
            DBG_MAC=52:54:00:77:00:01; DBG_NET="udp=127.0.0.1:5556,localaddr=127.0.0.1:5557"; SSH_PORT=2222 ;;
  *) echo "ROLE must be target|debugger" >&2; exit 2 ;;
esac
# The target VM has no internet by default (NET_RESTRICT=1 -> user-net `restrict=on`; host->guest SSH forward still works),
# so Windows Update can never download or install anything there. Set NET_RESTRICT=0 to give it internet.
NET_RESTRICT="${NET_RESTRICT:-$([ "$ROLE" = target ] && echo 1 || echo 0)}"
NET_RESTRICT_OPT=""
[ "$NET_RESTRICT" = 1 ] && NET_RESTRICT_OPT=",restrict=on"
OVMF_CODE=/usr/share/edk2/x64/OVMF_CODE.4m.fd
mode="${1:?mode: install|run|gpu}"; shift || true

rm -f "$VM_DIR/monitor.sock" "$VM_DIR/tpm/sock"
swtpm socket --tpmstate dir="$VM_DIR/tpm" --ctrl type=unixio,path="$VM_DIR/tpm/sock" \
  --tpm2 --daemon --pid file="$VM_DIR/tpm/pid"
trap 'kill "$(cat "$VM_DIR/tpm/pid" 2>/dev/null)" 2>/dev/null || true' EXIT

args=(
  -machine q35,accel=kvm -cpu host,hv_relaxed,hv_spinlocks=0x1fff,hv_vapic,hv_time,kvm=off,hv_vendor_id=nvdrvtest
  -smp "$SMP" -m "$MEM" -rtc base=localtime
  -drive if=pflash,format=raw,readonly=on,file="$OVMF_CODE"
  -drive if=pflash,format=raw,file="$VM_DIR/OVMF_VARS.fd"
  -chardev socket,id=chrtpm,path="$VM_DIR/tpm/sock" -tpmdev emulator,id=tpm0,chardev=chrtpm
  -device tpm-tis,tpmdev=tpm0
  # Inbox-driver devices only (no virtio-win needed): NVMe disk, e1000e NIC.
  -drive if=none,id=disk0,file="$VM_DIR/disk.qcow2",format=qcow2,discard=unmap
  -device nvme,drive=disk0,serial=nvdrvdisk0,bootindex=1
  # SSH (OpenSSH server in the guest) reachable from this host only, for agent/automation access.
  -netdev user,id=net0,hostfwd=tcp:127.0.0.1:$SSH_PORT-:22$NET_RESTRICT_OPT -device e1000e,netdev=net0
  -netdev socket,id=dbg0,$DBG_NET -device e1000e,netdev=dbg0,mac=$DBG_MAC
  -device qemu-xhci -device usb-tablet -device usb-kbd
  -display gtk,clipboard=on -vga std
  -monitor unix:$VM_DIR/monitor.sock,server,nowait   # echo system_powerdown | socat - UNIX-CONNECT:...
  # Host<->guest clipboard: needs the SPICE agent + vioserial driver from virtio-win in the guest.
  -chardev qemu-vdagent,id=vdagent,name=vdagent,clipboard=on,mouse=off
  -device virtio-serial-pci -device virtserialport,chardev=vdagent,name=com.redhat.spice.0
)
VIRTIO_ISO="${VIRTIO_ISO:-$VM_DIR/virtio/virtio-win.iso}"
[[ -f "$VIRTIO_ISO" ]] && args+=(-drive if=none,id=cd1,file="$VIRTIO_ISO",media=cdrom,readonly=on -device ide-cd,drive=cd1,bus=ide.1)
case "$mode" in
  install) iso="${1:?iso path}"
    args+=(-drive if=none,id=cd0,file="$iso",media=cdrom,readonly=on -device ide-cd,drive=cd0,bus=ide.0,bootindex=0) ;;
  run) ;;
  gpu) addr="${1:?PCI address, e.g. 0000:08:00.0}"
    bound() { [[ "$(basename "$(readlink "/sys/bus/pci/devices/$1/driver" 2>/dev/null)")" == vfio-pci ]]; }
    bound "$addr" || { echo "refusing: $addr is not bound to vfio-pci" >&2; exit 1; }
    # VFIO pins all guest RAM; the default 8 MiB hard limit is far too small. Raise it for THIS
    # process only (polkit prompt), never system-wide.
    if [[ "$(ulimit -l)" != unlimited ]]; then
      pkexec prlimit --pid $$ --memlock=unlimited:unlimited || { echo "cannot raise memlock" >&2; exit 1; }
    fi
    # PCIe topology: GPU on a root port, video function 0 (multifunction) + audio function 1 if present.
    args+=(-device pcie-root-port,id=rp_gpu,chassis=9,slot=9
           -device vfio-pci,host="${addr#0000:}",bus=rp_gpu,addr=0x0.0x0,multifunction=on)
    audio="${addr%.*}.1"
    if [[ -e "/sys/bus/pci/devices/$audio" ]]; then
      bound "$audio" || { echo "refusing: audio function $audio is not bound to vfio-pci" >&2; exit 1; }
      args+=(-device vfio-pci,host="${audio#0000:}",bus=rp_gpu,addr=0x0.0x1)
    fi ;;
  *) echo "unknown mode" >&2; exit 2 ;;
esac
timeout "${VM_TIMEOUT:-4h}" qemu-system-x86_64 "${args[@]}"

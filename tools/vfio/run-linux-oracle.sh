#!/usr/bin/env bash
# Boots the host kernel + build-linux-oracle.sh initramfs (stock nouveau/GSP-RM) in a disposable QEMU guest with the
# GPU passed through via vfio-pci (x-no-mmap) and logs every BAR write: the Linux oracle trace for Ampere GSP boot.
# The GPU must already be bound to vfio-pci; this script never rebinds or resets anything. Stop the Windows target VM first.
set -euo pipefail
addr="${1:?PCI address, e.g. 0000:08:00.0}"; D="${D:-$HOME/VMs/linux-oracle}"
[[ "$(basename "$(readlink "/sys/bus/pci/devices/$addr/driver" 2>/dev/null)")" == vfio-pci ]] || { echo "refusing: not on vfio-pci" >&2; exit 1; }
if [[ "$(ulimit -l)" != unlimited ]]; then pkexec prlimit --pid $$ --memlock=unlimited:unlimited || exit 1; fi
args=(-machine q35,accel=kvm -cpu host -smp 4 -m 4G -nographic
  -kernel "/usr/lib/modules/$(uname -r)/vmlinuz" -initrd "$D/initrd.zst"
  -append "console=ttyS0 panic=-1 nouveau.debug=info"
  -serial "file:$D/serial.log" -monitor "unix:$D/monitor.sock,server,nowait"
  -device pcie-root-port,id=rp_gpu,chassis=9,slot=9
  -device vfio-pci,host="${addr#0000:}",bus=rp_gpu,addr=0x0.0x0,multifunction=on,x-no-mmap=on)
audio="${addr%.*}.1"
[[ -e "/sys/bus/pci/devices/$audio" ]] && args+=(-device vfio-pci,host="${audio#0000:}",bus=rp_gpu,addr=0x0.0x1)
args+=(-trace "vfio_region_write" -D "$D/vfio-trace-linux.log")
rm -f "$D/serial.log" "$D/monitor.sock" "$D/vfio-trace-linux.log"
timeout "${VM_TIMEOUT:-420}" qemu-system-x86_64 "${args[@]}"

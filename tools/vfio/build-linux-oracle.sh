#!/usr/bin/env bash
# Builds a tiny initramfs that boots the HOST kernel's stock nouveau (GSP-RM, linux-firmware 570.x) so a VFIO
# Linux guest can serve as a register-trace ORACLE for the Ampere GSP boot (REA step 4). Output: ~/VMs/linux-oracle/.
# Nothing proprietary enters the repo: firmware is copied from the host's /lib/firmware into the generated initramfs only.
set -euo pipefail
OUT="${OUT:-$HOME/VMs/linux-oracle}"; KVER="$(uname -r)"; W="$(mktemp -d "$OUT/root.XXXX")"
mkdir -p "$W"/{bin,lib,lib64,usr/lib,proc,sys,dev,tmp,lib/modules,lib/firmware}
bins=(bash insmod mount dmesg sleep cat ls sync mkdir)
for b in "${bins[@]}"; do p="$(command -v $b)"; cp -L "$p" "$W/bin/$b"
  ldd "$p" | grep -o '/[^ ]*' | while read -r l; do mkdir -p "$W$(dirname "$l")"; cp -Ln "$l" "$W$l"; done; done
ld="$(readlink -f /lib64/ld-linux-x86-64.so.2)"; mkdir -p "$W/lib64"; cp -Ln "$ld" "$W/lib64/ld-linux-x86-64.so.2"
# modules in dependency order, decompressed
: > "$W/modorder"
modprobe --show-depends nouveau | awk '{print $2}' | while read -r m; do
  n="$(basename "${m%.zst}")"; zstd -dqf "$m" -o "$W/lib/modules/$n"; echo "$n" >> "$W/modorder"; done
# firmware (decompressed; chipset 0x174 uses the ga102 GSP set)
for d in nvidia/ga102 nvidia/ga104; do [[ -d /lib/firmware/$d ]] || continue
  find -L "/lib/firmware/$d" -type f | while read -r f; do rel="${f#/lib/firmware/}"; mkdir -p "$W/lib/firmware/$(dirname "$rel")"
    case "$f" in *.zst) zstd -dqf "$f" -o "$W/lib/firmware/${rel%.zst}" ;; *) cp -L "$f" "$W/lib/firmware/$rel" ;; esac; done; done
cat > "$W/init" <<'INIT'
#!/bin/bash
export PATH=/bin
mount -t proc proc /proc; mount -t sysfs sys /sys; mount -t devtmpfs dev /dev
echo "== oracle init: kernel $(cat /proc/version)"
while read -r m; do echo "insmod $m"; insmod /lib/modules/$m || echo "insmod $m FAILED"; done < /modorder
sleep 20
dmesg
echo "== oracle done"
sync
sleep 100000
INIT
chmod +x "$W/init"
( cd "$W" && find . | cpio -o -H newc --quiet | zstd -q -3 -f -o "$OUT/initrd.zst" )
rm -rf "$W"; ls -la "$OUT/initrd.zst"

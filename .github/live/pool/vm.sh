#!/usr/bin/env bash
# Spike for the virtual machine runner (ADR 58): what a cloud image does with
# a seed volume, raw tar disks and a virtio port for the task's output.
# test: none
. "$(dirname "$0")/../_lib/common.sh"

sudo apt-get update -q
sudo apt-get install -qy --no-install-recommends qemu-system-x86 mtools dosfstools
echo 'KERNEL=="kvm", GROUP="kvm", MODE="0666"' | sudo tee /etc/udev/rules.d/99-kvm.rules
sudo udevadm control --reload-rules
sudo udevadm trigger --name-match=kvm
ls -l /dev/kvm
qemu-system-x86_64 --version

cd "$LIVE_DIR"
alpine=nocloud_alpine-3.23.4-x86_64-bios-cloudinit-r0.qcow2
from=https://dl-cdn.alpinelinux.org/alpine/v3.23/releases/cloud
curl -fsSLO "$from/$alpine"
echo "$(curl -fsSL "$from/$alpine.sha512" | cut -d' ' -f1)  $alpine" | sha512sum -c
debian=debian-13-genericcloud-amd64.qcow2
curl -fsSLO "https://cloud.debian.org/images/cloud/trixie/latest/$debian"
sha256sum ./*.qcow2
time sha256sum "$alpine" > /dev/null

cat > user-data <<'GUEST'
#!/bin/sh
modprobe -a virtio_console vfat ext4 2>/dev/null
for at in /sys/class/virtio-ports/*; do
  [ "$(cat "$at/name")" = paapeos ] && port=/dev/${at##*/}
done
exec > "$port" 2>&1 < /dev/null
disk() {
  for at in /sys/block/vd*; do
    [ "$(cat "$at/serial")" = "$1" ] && echo "/dev/${at##*/}"
  done
}
mkdir -p /run/paapeos /work
mount -t vfat -o ro "$(disk seed)" /run/paapeos
mkfs.ext4 -q -F "$(disk work)" && mount "$(disk work)" /work && rmdir /work/lost+found
tar -xf "$(disk in)" -C /work
(cd /work && . /run/paapeos/task.sh)
code=$?
cd /
out=$(disk out)
if (printf '%512s' ''; tar -cf - -C /work .) > "$out"; then kept=kept; else kept=lost; fi
printf 'paapeos %s %s\n' "$code" "$kept" > "$out"
sync
poweroff -f
GUEST
cat > task.sh <<'TASK'
export WHAT='a b'
exec 'sh' '-c' 'cat input; echo "$WHAT"; echo to stderr >&2; id; uname -a; df -h /work; free -m; nproc; head -c 3000000 /dev/zero | tr "\0" x | wc -c; mkdir -p out; echo result > out/file; ls -la; ip route; cat /proc/uptime; yes | head -n 200000 | md5sum; exit 3'
TASK
printf 'instance-id: 1-1-1\n' > meta-data

try() { # <image> <accel> <args...>
  local image=$1 accel=$2 started=$SECONDS
  shift 2
  rm -rf in out.img work.img seed.img && mkdir in && echo "the input" > in/input
  tar -cf in.tar -C in .
  truncate -s 1G out.img && truncate -s 1G work.img
  truncate -s 1M seed.img && mkfs.vfat -n CIDATA seed.img > /dev/null
  mcopy -i seed.img user-data meta-data task.sh ::
  timeout 600 qemu-system-x86_64 -nodefaults -no-user-config -no-reboot -display none -machine q35 \
    -accel "$accel" -smp 2 -m 512 -serial "file:$image-$accel.console" \
    -device virtio-serial-pci -chardev stdio,id=task,signal=off -device virtserialport,chardev=task,name=paapeos \
    -drive "file=$image,format=qcow2,if=none,id=root,snapshot=on" -device virtio-blk-pci,drive=root,bootindex=0 \
    -drive "file=seed.img,format=raw,if=none,id=seed,readonly=on" -device virtio-blk-pci,drive=seed,serial=seed \
    -drive "file=in.tar,format=raw,if=none,id=in,readonly=on" -device virtio-blk-pci,drive=in,serial=in \
    -drive "file=work.img,format=raw,if=none,id=work" -device virtio-blk-pci,drive=work,serial=work \
    -drive "file=out.img,format=raw,if=none,id=out" -device virtio-blk-pci,drive=out,serial=out \
    "$@" < /dev/null > said 2> complained && echo "ended well" || echo "ended with $?"
  echo "== $image $accel: $((SECONDS - started)) s"
  cat -A said | cut -c1-200
  echo "-- stderr"; cat complained
  echo "-- status"; head -c 512 out.img | head -n1
  tail -c +513 out.img | tar -tvf - || true
  du -h out.img work.img
  tail -n 15 "$image-$accel.console" | cut -c1-200
}
try "$alpine" kvm -cpu host -nic none
try "$alpine" kvm -cpu host -nic user,model=virtio-net-pci
try "$debian" kvm -cpu host -nic user,model=virtio-net-pci
try "$debian" kvm -cpu host -nic none
try "$alpine" tcg -cpu max -nic none
mkdir -p "$GITHUB_WORKSPACE/live-artifacts"
cp ./*.console "$GITHUB_WORKSPACE/live-artifacts/"

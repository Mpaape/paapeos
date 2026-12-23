#!/usr/bin/env bash
# A task in a virtual machine (ADR 58): QEMU, and a cloud image pinned by its
# digest for the test to send to the server.
# test: paaped pool_vm vm
. "$(dirname "$0")/../_lib/common.sh"
# vm-arm.sh runs this one on another architecture, for the same test.
LIVE_PRODUCT=vm

case "$(uname -m)" in
  x86_64)
    packages=(qemu-system-x86)
    image=nocloud_alpine-3.23.4-x86_64-bios-cloudinit-r0.qcow2
    sha256=39fc293200534b03cf805620a099f2f68265220215434fde687536f67a955bc3
    ;;
  aarch64)
    packages=(qemu-system-arm qemu-efi-aarch64)
    image=nocloud_alpine-3.23.4-aarch64-uefi-cloudinit-r0.qcow2
    sha256=eeda75c83fcade4c9f0c461c923b965df0fb1b294e5c66d4ef09ed0dc2ad360c
    ;;
  *) live_die "no image for $(uname -m)" ;;
esac
sudo apt-get update -q
sudo apt-get install -qy --no-install-recommends "${packages[@]}"

# The runner's user may use the hardware's support, where there is any.
if [ -e /dev/kvm ]; then
  echo 'KERNEL=="kvm", GROUP="kvm", MODE="0666"' | sudo tee /etc/udev/rules.d/99-kvm.rules
  sudo udevadm control --reload-rules
  sudo udevadm trigger --name-match=kvm
fi

curl -fsSL --retry 3 -o "$LIVE_DIR/image.qcow2" \
  "https://dl-cdn.alpinelinux.org/alpine/v3.23/releases/cloud/$image"
echo "$sha256  $LIVE_DIR/image.qcow2" | sha256sum -c
live_export IMAGE "$LIVE_DIR/image.qcow2"
live_export DIGEST "sha256:$sha256"

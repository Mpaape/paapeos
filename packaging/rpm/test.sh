#!/bin/bash
# usage: test.sh RPMS ARCH
# Installs the packages on each system they are for, in a container. ARCH is
# x86_64 or aarch64.
set -euo pipefail
rpms=$(realpath "$1")
here=$(realpath "$(dirname "$0")")
for image in fedora:41 rockylinux:9; do
  docker run --rm -v "$rpms:/rpms:ro" -v "$here/check-install.sh:/check-install.sh:ro" \
    "$image" sh /check-install.sh "$2"
done

#!/bin/bash
# usage: test.sh DEBS ARCH
# Installs the packages on each system they are for, in a container.
set -euo pipefail
debs=$(realpath "$1")
here=$(realpath "$(dirname "$0")")
for image in debian:12 debian:13 ubuntu:24.04; do
  docker run --rm -v "$debs:/debs:ro" -v "$here/check-install.sh:/check-install.sh:ro" \
    "$image" sh /check-install.sh "$2"
done

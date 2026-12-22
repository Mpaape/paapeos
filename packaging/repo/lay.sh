#!/bin/bash
# The repositories as they are served: the metadata of build.sh unpacked into
# SITE, and each package it names copied from PACKAGES to where it says.
#
# usage: lay.sh ARCHIVE PACKAGES SITE
set -euo pipefail
[ $# = 3 ] || { sed -n '5s/^# \{0,1\}//p' "$0" >&2; exit 2; }
packages=$2 site=$3
mkdir -p "$site"
tar -xzf "$1" -C "$site"

# place DIRECTORY NAME...: a package the indexes name, and at least one.
place() {
  local dir=$1 name from
  shift
  [ $# -gt 0 ] || { echo "the indexes of $dir name no package" >&2; exit 1; }
  mkdir -p "$dir"
  for name; do
    from=$packages/$name
    # GitHub writes the '~' of a pre-release as '.' in the name of an asset.
    [ -f "$from" ] || from=$packages/${name//\~/.}
    cp "$from" "$dir/$name"
  done
}

names=$(sed -n 's#^Filename: pool/##p' "$site"/apt/dists/stable/main/binary-*/Packages)
# Package names have no spaces.
# shellcheck disable=SC2086
place "$site/apt/pool" $names
for arch in x86_64 aarch64; do
  names=$(gzip -dc "$site/dnf/$arch"/repodata/*primary.xml.gz |
    sed -n 's/.*<location href="\([^"]*\)".*/\1/p')
  # shellcheck disable=SC2086
  place "$site/dnf/$arch" $names
done

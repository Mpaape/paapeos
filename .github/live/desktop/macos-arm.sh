#!/usr/bin/env bash
# The desktop client on a Mac with Apple silicon: first the program the last
# release published, then the walk of _smoke.sh with one built here.
# runs-on: macos-15
# test: none
. "$(dirname "$0")/../_lib/common.sh"
. "$(dirname "$0")/_smoke.sh"
. "$(dirname "$0")/_macos.sh"

[ "$(uname -m)" = arm64 ] || live_die "this runner is not Apple silicon"

# The version the example of Compose names is the last full release: the job
# has no token to ask which one that is.
version=$(sed -n 's/^ *image: *[^:]*:\([0-9.]*\) *$/\1/p' deploy/compose/compose.yaml)
[ -n "$version" ] || live_die "deploy/compose/compose.yaml names no version"
name=paapeos-desktop-$version-aarch64-apple-darwin
release=https://github.com/${GITHUB_REPOSITORY:-Mpaape/paapeos}/releases/download/v$version

echo "== the published program, $version"
(
  mkdir -p "$LIVE_DIR/published"
  cd "$LIVE_DIR/published"
  for file in "$name.tar.gz" SHA256SUMS; do
    curl --fail --silent --show-error --location --retry 3 -o "$file" "$release/$file"
  done
  grep -E "  $name\.tar\.gz$" SHA256SUMS | shasum -a 256 -c -
  tar -xzf "$name.tar.gz"
  file "$name/paapeos-desktop"
  "./$name/paapeos-desktop" --version
)

echo "== the program of this commit"
smoke

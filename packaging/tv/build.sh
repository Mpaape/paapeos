#!/usr/bin/env bash
# Builds the television's module and writes the module file of a release,
#   paapeos-tv-module-VERSION.zip
# which `paapeos tv pack` and `pack-android` make packages from. Needs rustup
# and Clang; wasm-bindgen is installed when it is not the version of
# Cargo.lock. The same tree gives the same bytes: no path of the computer that
# builds it stays in the module.
#
# usage: build.sh VERSION OUT
set -euo pipefail
[ $# = 2 ] || { sed -n '9s/^# //p' "$0" >&2; exit 2; }
version=$1
mkdir -p "$2"
out=$(realpath "$2")
cd "$(dirname "$0")/../.."
work=$(mktemp -d)
trap 'rm -rf "$work"' EXIT

rustup target add wasm32-unknown-unknown
target=${CARGO_TARGET_DIR:-target}
# Joined by cargo to what .cargo/config.toml says of this target.
remap="target.wasm32-unknown-unknown.rustflags=[\"--remap-path-prefix=$PWD=/paapeos\", \"--remap-path-prefix=${CARGO_HOME:-$HOME/.cargo}=/cargo\", \"--remap-path-prefix=$(rustc --print sysroot)=/rust\"]"
cargo build -p paapeos-tv -p paapeos-tv-tls --target wasm32-unknown-unknown --profile tv --locked \
  --config "$remap"

# The tool must be the version of the library in Cargo.lock.
bindgen=$(sed -n '/^name = "wasm-bindgen"$/{n;s/^version = "\(.*\)"/\1/p;}' Cargo.lock)
if ! { command -v wasm-bindgen > /dev/null && wasm-bindgen --version | grep -q " $bindgen\$"; }; then
  cargo install wasm-bindgen-cli --version "$bindgen" --locked --force
fi
for module in paapeos_tv paapeos_tv_tls; do
  wasm-bindgen --target no-modules --no-typescript --out-dir "$work/built" \
    "$target/wasm32-unknown-unknown/tv/$module.wasm"
done

cargo run --locked -q -p paapeos-release --bin paapeos-tv-module -- \
  --built "$work/built" --out "$out/paapeos-tv-module-$version.zip"

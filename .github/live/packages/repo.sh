#!/usr/bin/env bash
# The APT and DNF repositories of packaging/repo, made of packages of this
# commit with a throwaway key, installed from on each system the packages are
# for, and refused once changed.
# test: none
. "$(dirname "$0")/../_lib/common.sh"

sudo apt-get update -qq
sudo apt-get install -y -qq apt-utils createrepo-c gnupg musl-tools rpm > /dev/null
target=x86_64-unknown-linux-musl
rustup target add "$target"
# Static, as released, so that they run on every system; small, not optimised.
CARGO_PROFILE_DEV_DEBUG=0 CARGO_PROFILE_DEV_STRIP=true \
  cargo build --locked --target "$target" -p paaped -p paapeos-cli -p paapeos-agent
bin=${CARGO_TARGET_DIR:-target}/$target/debug
version=$(sed -n 's/^version *= *"\(.*\)"/\1/p' Cargo.toml | head -n1)
# The same programs labelled arm64 too: enough for that architecture's
# indexes, which nothing here installs from.
for arch in amd64 arm64; do
  packaging/debian/build.sh "$version" "$arch" "$bin" "$bin" "$LIVE_DIR/packages"
  packaging/rpm/build.sh "$version" "$arch" "$bin" "$bin" "$LIVE_DIR/packages"
done
packaging/repo/test.sh "$LIVE_DIR/packages"

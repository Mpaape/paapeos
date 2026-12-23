#!/usr/bin/env bash
# The signed iPhone profile, as macOS reads it: the same libraries an iPhone
# has, though not its Settings.
# runs-on: macos-15-intel
# test: none
. "$(dirname "$0")/../_lib/common.sh"
. "$(dirname "$0")/_profile.sh"

# `security cms -D` checks the signature over the content; -h 1 says how each
# signer stands. Trusting the root would open a dialog, so it is not trusted.
verify() {
  security cms -D -i "$1" -o inside
  cmp inside "$2"
  plutil -lint inside
  security cms -D -h 1 -n -i "$1" | tee signers
  grep -q "signer0.id" signers || live_die "macOS sees no signer"
  # One byte of the content changed: it no longer stands.
  LC_ALL=C sed 's/com.apple.security.root/com.apple.security.boot/' "$1" > changed
  security cms -D -h 1 -n -i changed | tee changed-signers || true
  if cmp -s signers changed-signers; then live_die "a changed profile reads the same"; fi
}

profile_each verify

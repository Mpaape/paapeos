#!/usr/bin/env bash
# The tests of every crate but the server's, on Linux (see linux.sh).
# live: rust=yes cache=unit-check-parts minutes=30 proof=script when=asked
set -euo pipefail
cargo test --workspace --exclude paaped --all-targets --locked

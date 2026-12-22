#!/usr/bin/env bash
# The workspace compiled and linted on Linux, for code another system cannot
# compile. The checks of a pull request do the same: this is for before one.
# live: rust=yes cache=lint-check-parts minutes=30 proof=script when=asked
set -euo pipefail
cargo clippy --workspace --all-targets --locked -- -D warnings

#!/usr/bin/env bash
# The workspace compiled and linted on Linux, before a pull request, for code
# another system cannot compile. It reads the cache of ci's own lint job.
# test: none
# cache: lint-check-parts
set -euo pipefail
cargo clippy --workspace --all-targets --locked -- -D warnings

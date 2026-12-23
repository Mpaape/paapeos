#!/usr/bin/env bash
# The desktop client on macOS, on Intel. The steps are in _smoke.sh, what
# they ask of macOS in _macos.sh.
# runs-on: macos-15-intel
# test: none
. "$(dirname "$0")/../_lib/common.sh"
. "$(dirname "$0")/_smoke.sh"
. "$(dirname "$0")/_macos.sh"

smoke

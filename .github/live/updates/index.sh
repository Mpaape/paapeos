#!/usr/bin/env bash
# The project's own index, as its newest release publishes it: there is
# nothing to start.
. "$(dirname "$0")/../_lib/common.sh"

live_export URL https://github.com/Mpaape/paapeos/releases/latest/download/index.json

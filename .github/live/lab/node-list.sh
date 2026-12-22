#!/usr/bin/env bash
# A node_exporter that reads this machine, and two ports nothing listens on.
. "$(dirname "$0")/../_lib/common.sh"

url=http://127.0.0.1:19100
docker run -d --name node-exporter --network host --pid host -v /:/host:ro,rslave \
  "$(live_image prom/node-exporter v1.13.1@sha256:7296504d4ada44b7d7ab4431e27e9f9900d8488f8d55842f4b12ae2704e16dfe)" \
  --path.rootfs=/host --web.listen-address=127.0.0.1:19100
live_wait "$url/metrics"

mkdir -p live-artifacts
curl --fail --silent --show-error "$url/metrics" > live-artifacts/metrics.txt

live_export URL "$url"
live_export SILENT 127.0.0.1:19101
live_export CLOSED 127.0.0.1:19102
# What the machine says of itself, to compare with.
live_export MEMORY_BYTES "$(awk '/^MemTotal:/ { printf "%.0f", $2 * 1024 }' /proc/meminfo)"
live_export ROOT_BYTES "$(df --block-size=1 --output=size / | tail -n1 | tr -d ' ')"

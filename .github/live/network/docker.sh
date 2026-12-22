#!/usr/bin/env bash
# A Docker Engine of its own, inside a container of the runner's, with two
# containers: a healthy one and one that failed.
. "$(dirname "$0")/../_lib/common.sh"

url=http://127.0.0.1:12375

# Plain HTTP, on this machine only: an empty certificate directory asks for it.
docker run -d --name engine --hostname engine --privileged \
  -e DOCKER_TLS_CERTDIR= -p 127.0.0.1:12375:2375 \
  "$(live_image docker 29.10.2-dind@sha256:2e5afaf0dca61bfd7da2939d4d446772b9fdcd2f9da0d18a4613d4a454dfb30c dind)"
live_wait "$url/_ping"

inside() { docker exec engine docker "$@"; }
busybox=busybox:1.37@sha256:5b0da975d434fb4475a57a353c505122dffbe8b066b7414a3a4391e20bc41028
inside run -d --name web --health-cmd true --health-interval 1s "$busybox" \
  sh -c 'echo "listening"; echo "a warning" >&2; exec sleep 3600'
inside run -d --name shop-db-1 \
  --label com.docker.compose.project=shop --label com.docker.compose.service=db "$busybox" \
  sh -c 'echo "opening the data"; echo "the data is damaged" >&2; exit 3'

state() { [ "$(inside inspect -f "$2" "$1")" = "$3" ]; }
live_until 60 "the healthy container" state web '{{.State.Health.Status}}' healthy
live_until 60 "the failed container" state shop-db-1 '{{.State.Status}}' exited

# What the engine really says, to renew the fixtures from.
mkdir -p live-artifacts
curl --fail --silent --show-error "$url/containers/json?all=1" | jq . > live-artifacts/containers.json
curl --fail --silent --show-error "$url/containers/shop-db-1/json" | jq . > live-artifacts/failed.json
now=$(date +%s)
curl --fail --silent --show-error "$url/events?since=$((now - 600))&until=$now" > live-artifacts/events.jsonl

live_export URL "$url"

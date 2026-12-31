# What the scripts of this directory put in a repository: sourced by them,
# after _lib/common.sh.
# shellcheck shell=bash

# things_builder: what builds an image of two platforms and sends it to a
# registry of this machine.
things_builder() {
  docker buildx create --name live --driver docker-container --driver-opt network=host \
    --driver-opt "image=$(live_image moby/buildkit v0.35.2@sha256:806a47f64ca083ba5729962932a9a5221cce2caf09948e20e671161835091f0c buildx-stable-1)" --use
}

# things_image <reference> <text>: an image of two platforms, with a layer
# that every image of these scripts has, and one of its own.
things_image() {
  local at="$LIVE_DIR/image"
  mkdir -p "$at"
  head -c 300000 /dev/zero | tr '\0' 'x' > "$at/shared"
  echo "$2" > "$at/own"
  printf 'FROM scratch\nCOPY shared /shared\nCOPY own /own\n' > "$at/Dockerfile"
  SOURCE_DATE_EPOCH=0 docker buildx build --quiet --platform linux/amd64,linux/arm64 --provenance=false \
    --output "type=image,name=$1,push=true,rewrite-timestamp=true" "$at"
}

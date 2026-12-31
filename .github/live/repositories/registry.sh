#!/usr/bin/env bash
# A registry of the OCI distribution API with more repositories than one page
# of its list, one of them with two versions of an image of two platforms.
. "$(dirname "$0")/../_lib/common.sh"
. "$(dirname "$0")/_things.sh"

registry=127.0.0.1:15000
docker run -d --name registry -p "$registry:5000" \
  "$(live_image registry 3.1.1@sha256:325b4b29b041e82803abeb703e201655e4e23ab83264ec1a7c9ddb0a5b14a6e0)"
live_wait "http://$registry/v2/"

things_builder
things_image "$registry/lab/site:1.0.0" "first"
things_image "$registry/lab/site:1.1.0" "second"
# The same content under other names: what takes room is there once.
for n in $(seq -w 1 24); do
  docker buildx imagetools create --tag "$registry/many/copy-$n:1" "$registry/lab/site:1.0.0"
done

mkdir -p live-artifacts
curl -fsS "http://$registry/v2/_catalog?n=20" > live-artifacts/catalog.json
curl -fsS "http://$registry/v2/lab/site/tags/list" > live-artifacts/tags.json
curl -fsS -H 'Accept: application/vnd.oci.image.index.v1+json' \
  "http://$registry/v2/lab/site/manifests/1.0.0" > live-artifacts/index.json

live_export URL "http://$registry"

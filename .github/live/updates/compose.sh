#!/usr/bin/env bash
# test: paapeos-providers live_compose compose
# A Docker Engine of its own, inside a container of the runner's, with a
# registry that holds three versions of an image (one of them broken) and a
# Compose project of two files brought up by the runner's own command.
. "$(dirname "$0")/../_lib/common.sh"

url=http://127.0.0.1:12375

docker run -d --name engine --hostname engine --privileged \
  -e DOCKER_TLS_CERTDIR= -p 127.0.0.1:12375:2375 \
  "$(live_image docker 29.10.2-dind@sha256:2e5afaf0dca61bfd7da2939d4d446772b9fdcd2f9da0d18a4613d4a454dfb30c dind)"
live_wait "$url/_ping"

engine() { docker --host tcp://127.0.0.1:12375 "$@"; }
engine version
docker compose version

engine run -d --name registry -p 5000:5000 "$(live_image registry 3.1.1@sha256:325b4b29b041e82803abeb703e201655e4e23ab83264ec1a7c9ddb0a5b14a6e0)"
live_until 60 "the registry" docker exec engine wget -q -O- http://127.0.0.1:5000/v2/

busybox=busybox:1.37@sha256:5b0da975d434fb4475a57a353c505122dffbe8b066b7414a3a4391e20bc41028
engine pull --quiet "$busybox"
site=127.0.0.1:5000/lab/site
publish() { # <version> <command>
  engine container create --name "make-$1" "$busybox" sh -c "$2" > /dev/null
  engine commit --change "LABEL version=$1" "make-$1" "$site:$1" > /dev/null
  engine rm "make-$1" > /dev/null
  engine push --quiet "$site:$1"
  # Gone from the engine, so that an update has to download it.
  digest=$(engine image inspect -f '{{index .RepoDigests 0}}' "$site:$1")
  engine image rm "$site:$1" > /dev/null
  digest=${digest#*@}
}
publish 1.0.0 'echo "version 1.0.0"; exec sleep 100000'
live_export OLD_DIGEST "$digest"
publish 1.0.1 'echo "version 1.0.1"; exec sleep 100000'
live_export NEW_DIGEST "$digest"
publish 1.0.2 'echo "the data is of another version" >&2; exit 1'
live_export BROKEN_DIGEST "$digest"

project="$LIVE_DIR/shop"
mkdir -p "$project"
cat > "$project/compose.yaml" <<YAML
# The shop, as a person wrote it.
services:
  web:
    image: $site:1.0.0   # the version that runs
    restart: unless-stopped
    env_file: web.env
    environment:
      GREETING: "\${GREETING}"
    healthcheck:
      test: ["CMD", "true"]
      interval: 1s
    depends_on: [cache]
  cache:
    image: $busybox
    command: ["sleep", "100000"]
    volumes: ["data:/data"]
  once:
    image: \${ONCE_IMAGE:-busybox:1.37}
    command: ["true"]
  tools:
    image: $busybox
    profiles: [tools]
volumes:
  data:
YAML
cat > "$project/more.yaml" <<YAML
services:
  web:
    labels:
      note: "from the second file"
YAML
echo 'GREETING=hello' > "$project/.env"
echo 'COLOUR=blue' > "$project/web.env"
engine compose --project-name shop --file "$project/compose.yaml" --file "$project/more.yaml" up --detach --quiet-pull

state() { [ "$(engine inspect -f "$2" "$1")" = "$3" ]; }
live_until 60 "the web service" state shop-web-1 '{{.State.Health.Status}}' healthy
live_until 60 "the job" state shop-once-1 '{{.State.Status}}' exited

# What the engine really says, to renew the fixtures from.
mkdir -p live-artifacts
curl --fail --silent --show-error "$url/containers/shop-web-1/json" | jq . > live-artifacts/web.json

live_export URL "$url"
live_export IMAGE "$site"
live_export PROJECT "$project"

#!/usr/bin/env bash
# The example of Compose, run as it is: the image built from the Dockerfile
# under the name the file gives, brought up, a device signed in and a person
# added, taken down and up again with its volume.
# test: none
. "$(dirname "$0")/../_lib/common.sh"

sudo apt-get update -qq
sudo apt-get install -y -qq musl-tools > /dev/null
target=x86_64-unknown-linux-musl
rustup target add "$target"
# Static, as released; small, not optimised.
CARGO_PROFILE_DEV_DEBUG=0 CARGO_PROFILE_DEV_STRIP=true \
  cargo build --locked --target "$target" -p paaped
mkdir -p dist
cp "${CARGO_TARGET_DIR:-target}/$target/debug/paaped" dist/paaped-amd64

image=$(sed -n 's/^ *image: *\([^ #]*\).*/\1/p' deploy/compose/compose.yaml)
[ -n "$image" ] || live_die "deploy/compose/compose.yaml names no image"
docker build --quiet --tag "$image" .

# A copy of the example, with a configuration beside it.
project=$LIVE_DIR/compose
cp -R deploy/compose "$project"
token=$(live_secret token)
printf '%s' "$token" > "$LIVE_DIR/token.form"
printf 'Authorization: Bearer %s\n' "$token" > "$LIVE_DIR/bearer"
cat > "$project/config.toml" << EOF
[server]
title = "A house"
[auth]
mode = "token"
[[auth.tokens]]
name = "owner"
role = "operator"
sha256 = "$(printf '%s' "$token" | dist/paaped-amd64 token hash | grep -oE '[0-9a-f]{64}')"
[state]
path = "/var/lib/paapeos/paapeos.redb"
EOF
# The server in the container is another user.
chmod 644 "$project/config.toml"

compose() { docker compose --project-directory "$project" --file "$project/compose.yaml" "$@"; }
ended() {
  local status=$?
  [ "$status" = 0 ] || compose logs --no-color | tail -n 60
  return "$status"
}
trap ended EXIT

url=http://127.0.0.1:8080
jar=$LIVE_DIR/cookies
status() { curl --silent --show-error --max-time 10 -o /dev/null -w '%{http_code}' "$@"; }
owner() { curl --fail --silent --show-error --max-time 10 -H @"$LIVE_DIR/bearer" "$@"; }
# What the remembered device reads with its cookie alone: the person added.
there() {
  curl --fail --silent --show-error --max-time 10 -b "$jar" "$url/api/v1/settings" |
    jq -e 'any(.values[]; .key == "people.ana" and .value != null)' > /dev/null
}

compose up --detach --quiet-pull
live_wait "$url/login" 60

echo "== a remembered device"
[ "$(status "$url/api/v1/settings")" = 401 ] || live_die "the settings are read without signing in"
# As a browser on this computer does: it counts 127.0.0.1 as secure and says so
# with this header, which it sends to no address in clear. The server sees the
# address of Docker's network, not this computer's, and without the header it
# rightly takes the sign-in for one over plain http and refuses it.
code=$(status -c "$jar" -H 'sec-fetch-site: same-origin' --data-urlencode "token@$LIVE_DIR/token.form" \
  --data "remember=on" --data "next=/" "$url/login")
[ "$code" = 303 ] || live_die "the sign-in answered $code"
awk '$6 == "__Host-paapeos_session" && $5 > 0 { kept = 1 } END { exit !kept }' "$jar" ||
  live_die "the device was not remembered"

echo "== a person"
version=$(owner "$url/api/v1/settings" | jq .version)
owner -H 'content-type: application/json' \
  --data "{\"arguments\":{\"name\":\"ana\",\"role\":\"member\",\"version\":$version}}" \
  "$url/api/v1/actions/people_add" | jq -c .
there || live_die "the person added is not in the settings"

echo "== down, and up again"
first=$(compose ps --quiet paapeos)
compose down
compose up --detach --quiet-pull
live_wait "$url/login" 60
[ "$(compose ps --quiet paapeos)" != "$first" ] || live_die "the container was not made again"
there || live_die "the cookie or the person did not survive"
echo "the device is still signed in, and the person is there"

#!/usr/bin/env bash
# Immich with its PostgreSQL and Valkey, machine learning off. One person has
# two photos and an album; another, who shares their timeline and an album
# with the first, has a photo the first person's library must never show.
. "$(dirname "$0")/../_lib/common.sh"

url=http://127.0.0.1:12283
password=$(live_secret admin-password)
other_password=$(live_secret other-password)
database=$(live_secret database-password)

docker network create live
docker run -d --name redis --network live \
  valkey/valkey:9@sha256:3add1a336a920ea54770a001ab6feb3da5fceea96a40373a3a2cd469b815f0b7
docker run -d --name database --network live --shm-size 128m \
  -e POSTGRES_USER=postgres -e POSTGRES_DB=immich -e POSTGRES_PASSWORD="$database" \
  -e POSTGRES_INITDB_ARGS=--data-checksums \
  ghcr.io/immich-app/postgres:19-vectorchord1.5.0@sha256:a1c18549fff597b92a7b7dbe25aac3f0a284195b2ca49d89a5fb15a1a226e0c3
# Over TCP: the server that prepares the database listens on its socket only.
live_until 90 PostgreSQL docker exec database pg_isready -h 127.0.0.1 -U postgres
docker run -d --name immich --network live -p 127.0.0.1:12283:2283 \
  -e DB_HOSTNAME=database -e DB_USERNAME=postgres -e DB_DATABASE_NAME=immich -e DB_PASSWORD="$database" \
  -e REDIS_HOSTNAME=redis \
  "$(live_image ghcr.io/immich-app/immich-server v4.0.1@sha256:f77527b0defb6cb2a031913d654664096258383d80888cae77c15661b9593907 release)"
live_wait "$url/api/server/ping" 240

post() { # <path> <body> [curl arguments]
  curl --fail-with-body --silent --show-error "$url/api$1" -H 'Content-Type: application/json' --data "$2" "${@:3}"
}
login() { # <e-mail> <password>
  local access
  access=$(post /auth/login "{\"email\":\"$1\",\"password\":\"$2\"}" | jq -r .accessToken)
  live_mask "$access"
  echo "Authorization: Bearer $access"
}
get() { # <path> <header> [curl arguments]
  curl --fail-with-body --silent --show-error "$url/api$1" -H "$2" "${@:3}"
}

ana=$(post /auth/admin-sign-up "{\"email\":\"ana@example.org\",\"name\":\"Ana\",\"password\":\"$password\"}" | jq -r .id)
as_ana=$(login ana@example.org "$password")
get /system-config "$as_ana" | jq '.machineLearning.enabled = false' > "$LIVE_DIR/config.json"
curl --fail-with-body --silent --show-error -o /dev/null -X PUT "$url/api/system-config" -H "$as_ana" \
  -H 'Content-Type: application/json' --data "@$LIVE_DIR/config.json"
bia=$(post /admin/users "{\"email\":\"bia@example.org\",\"name\":\"Bia\",\"password\":\"$other_password\",\"shouldChangePassword\":false}" \
  -H "$as_ana" | jq -r .id)
as_bia=$(login bia@example.org "$other_password")

key=$(post /api-keys '{"name":"paapeos","permissions":["user.read","asset.read","asset.view","asset.statistics","album.read"]}' \
  -H "$as_ana" | jq -r .secret)
live_keep token "$key"

upload() { # <header> <name> <colour, RRGGBB> <date>: the asset's id
  python3 - "$LIVE_DIR/$2" "$3" <<'PY'
import struct, sys, zlib
side, colour = 320, bytes.fromhex(sys.argv[2])
def chunk(kind, data):
    return struct.pack(">I", len(data)) + kind + data + struct.pack(">I", zlib.crc32(kind + data))
with open(sys.argv[1], "wb") as png:
    png.write(b"\x89PNG\r\n\x1a\n" + chunk(b"IHDR", struct.pack(">IIBBBBB", side, side, 8, 2, 0, 0, 0))
              + chunk(b"IDAT", zlib.compress((b"\0" + colour * side) * side)) + chunk(b"IEND", b""))
PY
  touch -d "$4" "$LIVE_DIR/$2"
  curl --fail-with-body --silent --show-error "$url/api/assets" -H "$1" \
    -F "assetData=@$LIVE_DIR/$2" -F "fileCreatedAt=$4" -F "fileModifiedAt=$4" | jq -r .id
}
older=$(upload "$as_ana" harbour.png 1f4e79 2026-11-30T10:00:00.000Z)
newer=$(upload "$as_ana" garden.png 2e7d32 2026-12-01T10:00:00.000Z)
theirs=$(upload "$as_bia" garden-of-bia.png c62828 2026-12-02T10:00:00.000Z)

post /albums "{\"albumName\":\"Holidays\",\"assetIds\":[\"$older\",\"$newer\"]}" -H "$as_ana" > /dev/null
post /albums "{\"albumName\":\"Of Bia\",\"assetIds\":[\"$theirs\"],\"albumUsers\":[{\"userId\":\"$ana\",\"role\":\"viewer\"}]}" \
  -H "$as_bia" > /dev/null
post /partners "{\"sharedWithId\":\"$ana\"}" -H "$as_bia" > /dev/null
curl --fail-with-body --silent --show-error -o /dev/null -X PUT "$url/api/partners/$bia" -H "$as_ana" \
  -H 'Content-Type: application/json' --data '{"inTimeline":true}'

# The dates and the thumbnails are the work of its own queue.
thumbnail() { get "/assets/$2/thumbnail?size=thumbnail" "$1" -o /dev/null; }
ready() { thumbnail "$as_ana" "$older" && thumbnail "$as_ana" "$newer" && thumbnail "$as_bia" "$theirs"; }
live_until 120 "the thumbnails" ready

mkdir -p live-artifacts
with_key="x-api-key: $key"
post /search/metadata '{"size":10,"order":"desc","visibility":"timeline","withExif":false,"withPeople":false}' \
  -H "$with_key" > live-artifacts/search.json
get '/albums?isOwned=true' "$with_key" > live-artifacts/albums.json
get '/assets/statistics?isTrashed=false' "$with_key" > live-artifacts/statistics.json
curl --silent "$url/api/search/smart" -H "$with_key" -H 'Content-Type: application/json' \
  --data '{"query":"garden","size":10,"withExif":false}' > live-artifacts/smart-off.json

live_export URL "$url"
live_export TOKEN_FILE "$LIVE_DIR/token"
live_export NEWER "$newer"
live_export OLDER "$older"
live_export THEIRS "$theirs"

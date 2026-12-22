#!/usr/bin/env bash
# RomM with its MariaDB and no metadata provider: two versions of a homebrew
# game for the Game Boy, which a browser plays, and a file for Windows, which
# it does not. One of the games is a favourite of the token's account and has
# a cover.
. "$(dirname "$0")/../_lib/common.sh"

url=http://127.0.0.1:18080
password=$(live_secret admin-password)
database=$(live_secret database-password)
session=$(live_secret session-key)

# Libbet and the Magic Floor, by Damian Yerrick, under the zlib licence.
roms=$LIVE_DIR/library/roms
mkdir -p "$roms/gb" "$roms/win"
libbet() { # <version> <sha256> <file name>
  curl --fail --silent --show-error --location --retry 3 -o "$roms/gb/$3" \
    "https://github.com/pinobatch/libbet/releases/download/$1/libbet.gb"
  echo "$2  $roms/gb/$3" | sha256sum --check
}
libbet v0.08 3607412031c8287cf878299ce96e581e85b852dde703806343b95576fa3ff1a9 "Libbet and the Magic Floor (World).gb"
libbet v0.07 079d161bf2bff4f3baec01339b4f6f02ff6f966c69456885a165b97aac11fa12 "Libbet and the Magic Floor (World) (Rev 7).gb"
echo "Written by this script, to be a file of a platform no browser plays." > "$LIVE_DIR/notes.txt"
(cd "$LIVE_DIR" && zip -q "$roms/win/Paper Boat (World).zip" notes.txt)
chmod -R a+rX "$LIVE_DIR/library"
chmod a+x "$LIVE_DIR"

docker network create live
docker run -d --name database --network live \
  -e MARIADB_DATABASE=romm -e MARIADB_USER=romm -e MARIADB_PASSWORD="$database" -e MARIADB_RANDOM_ROOT_PASSWORD=1 \
  mariadb:11.8.5@sha256:345fa26d595e8c7fe298e0c4098ed400356f502458769c8902229b3437d6da2b
live_until 90 MariaDB docker exec database healthcheck.sh --connect --innodb_initialized
docker run -d --name romm --network live -p 127.0.0.1:18080:8080 \
  -v "$LIVE_DIR/library:/romm/library:ro" \
  -e DB_HOST=database -e DB_NAME=romm -e DB_USER=romm -e DB_PASSWD="$database" \
  -e ROMM_AUTH_SECRET_KEY="$session" \
  "$(live_image rommapp/romm 5.5.2@sha256:2a25d29b01e74189b6d64565a9a71ca4c5bd578a2acf45abdc13477599da7076)"
live_wait "$url/api/heartbeat" 240

call() { # <method> <path> [curl arguments]
  curl --fail-with-body --silent --show-error -u "admin:$password" -X "$1" "$url$2" "${@:3}"
}
json() { call "$1" "$2" -H 'Content-Type: application/json' --data "$3"; }

# Open to anyone until there is an administrator. The credentials are of nobody
# yet; without any, the request would need the cookie of RomM's own page.
json POST /api/users "{\"username\":\"admin\",\"email\":\"admin@example.org\",\"password\":\"$password\",\"role\":\"admin\"}" > /dev/null
token=$(json POST /api/client-tokens '{"name":"paapeos","scopes":["platforms.read","roms.read"]}' | jq -r .raw_token)
live_keep token "$token"

# The worker that scans starts after the server answers.
live_until 90 "the scan" json POST /api/tasks/scan '{"type":"quick","apis":[]}'
scanned() { [ "$(call GET '/api/roms?limit=10' | jq .total)" = 3 ]; }
live_until 120 "the three games" scanned

rom=$(call GET '/api/roms?limit=10' | jq '.items[] | select(.fs_name == "Libbet and the Magic Floor (World).gb") | .id')
collection=$(call POST '/api/collections?is_favorite=true' -F name=Favourites | jq .id)
json POST "/api/collections/$collection/roms" "{\"rom_ids\":[$rom]}" > /dev/null

# A cover of one colour, uploaded as a person does; RomM makes the small one.
python3 - "$LIVE_DIR/cover.png" <<'PY'
import struct, sys, zlib
def chunk(kind, data):
    return struct.pack(">I", len(data)) + kind + data + struct.pack(">I", zlib.crc32(kind + data))
wide, high = 300, 400
with open(sys.argv[1], "wb") as png:
    png.write(b"\x89PNG\r\n\x1a\n" + chunk(b"IHDR", struct.pack(">IIBBBBB", wide, high, 8, 2, 0, 0, 0))
              + chunk(b"IDAT", zlib.compress((b"\0" + b"\x2e\x7d\x32" * wide) * high)) + chunk(b"IEND", b""))
PY
call PUT "/api/roms/$rom" -F "artwork=@$LIVE_DIR/cover.png;type=image/png" > /dev/null

mkdir -p live-artifacts
call GET /api/platforms > live-artifacts/platforms.json
call GET '/api/roms?limit=10&order_by=created_at&order_dir=desc&with_char_index=false&with_provider_metadata=false' > live-artifacts/roms.json

live_export URL "$url"
live_export TOKEN_FILE "$LIVE_DIR/token"

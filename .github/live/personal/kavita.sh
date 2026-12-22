#!/usr/bin/env bash
# Kavita with its first user, a library of one comic archive of five pages,
# and two of them read.
. "$(dirname "$0")/../_lib/common.sh"

url=http://127.0.0.1:18080
password=$(live_secret admin-password)
password=${password:0:32} # the longest it takes
live_mask "$password"

python3 - "$LIVE_DIR/manga/The Example Saga" <<'PY'
import os, struct, sys, zipfile, zlib

def png(shade, width=60, height=90):
    def chunk(kind, data):
        body = kind + data
        return struct.pack(">I", len(data)) + body + struct.pack(">I", zlib.crc32(body))
    rows = (b"\0" + bytes([shade]) * width) * height
    header = struct.pack(">IIBBBBB", width, height, 8, 0, 0, 0, 0)
    return b"\x89PNG\r\n\x1a\n" + chunk(b"IHDR", header) + chunk(b"IDAT", zlib.compress(rows)) + chunk(b"IEND", b"")

os.makedirs(sys.argv[1])
with zipfile.ZipFile(sys.argv[1] + "/The Example Saga v01.cbz", "w") as comic:
    for page in range(1, 6):
        comic.writestr(f"{page:03}.png", png(page * 40))
PY
chmod -R a+rX "$LIVE_DIR/manga"

docker run -d --name kavita -p 127.0.0.1:18080:5000 -v "$LIVE_DIR/manga:/manga:ro" \
  "$(live_image jvmilazz0/kavita 0.9.2@sha256:699638256eaf484bb634deb9a68dbf93b9aeb77562bfe2f90c9b57dbdfff2571)"
live_wait "$url/api/Health" 180

key=$(curl --fail-with-body --silent --show-error "$url/api/Account/register" -H 'Content-Type: application/json' \
  --data "{\"username\":\"reader\",\"email\":\"reader@example.org\",\"password\":\"$password\"}" | jq -r .apiKey)
live_keep token "$key"

api() { # <path> [body]
  curl --fail-with-body --silent --show-error "$url/api/$1" -H "x-api-key: $key" \
    -H 'Accept: application/json' -H 'Content-Type: application/json' ${2:+--data "$2"}
}
# A manga library (0) of archives (1), which is scanned when it is made.
api Library/create '{"id":0,"name":"Manga","type":0,"folders":["/manga"],"fileGroupTypes":[1],"excludePatterns":[],
  "metadataProvider":3,"defaultLanguage":"","includeInDashboard":true,"includeInSearch":true,"manageCollections":false,
  "manageReadingLists":false,"allowScrobbling":false,"allowMetadataMatching":false,"enableMetadata":true,
  "removePrefixForSortName":false,"inheritWebLinksFromFirstChapter":false}' > /dev/null
scanned() { api 'Series/volumes?seriesId=1' | jq -e '.[0].chapters[0].pages == 5'; }
live_until 120 "the scan of the library" scanned
api 'Series/volumes?seriesId=1' \
  | jq '{libraryId: 1, seriesId: 1, volumeId: .[0].id, chapterId: .[0].chapters[0].id, pageNum: 2}' > "$LIVE_DIR/progress"
api Reader/progress "$(cat "$LIVE_DIR/progress")"

mkdir -p live-artifacts
api Library/libraries > live-artifacts/libraries.json
api 'Series/on-deck?PageNumber=1&PageSize=20&libraryId=0' '{}' > live-artifacts/on-deck.json

live_export URL "$url"
live_export TOKEN_FILE "$LIVE_DIR/token"

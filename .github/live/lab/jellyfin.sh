#!/usr/bin/env bash
# Jellyfin with clips made here and no metadata provider: a film, a series of
# two episodes, a library of no kind, an empty one, and a person with three
# devices: one plays an episode, paused, one a film, and one plays nothing.
. "$(dirname "$0")/../_lib/common.sh"

url=http://127.0.0.1:18096
password=$(live_secret admin-password)
image=$(live_image jellyfin/jellyfin 12.4@sha256:fea863d0cd9ec445985d9c75fc6ed64e38a1d2766cf0c250a33d553f4fc1b771)

media=$LIVE_DIR/media
episodes="$media/shows/Paper Boats/Season 01"
mkdir -p "$media/films/Paper Boat (2026)" "$episodes" "$media/other/Paper Kite (2025)" "$media/music"
chmod a+x "$LIVE_DIR"
docker run --rm --user "$(id -u):$(id -g)" -v "$media:/media" --entrypoint /usr/lib/jellyfin-ffmpeg/ffmpeg "$image" \
  -loglevel error -f lavfi -i testsrc=duration=60:size=320x180:rate=5 -c:v libx264 -pix_fmt yuv420p /media/clip.mp4
cp "$media/clip.mp4" "$media/films/Paper Boat (2026)/Paper Boat (2026).mp4"
cp "$media/clip.mp4" "$media/other/Paper Kite (2025)/Paper Kite (2025).mp4"
cp "$media/clip.mp4" "$episodes/Paper Boats S01E01.mp4"
mv "$media/clip.mp4" "$episodes/Paper Boats S01E02.mp4"
echo '<episodedetails><title>Pilot</title><season>1</season><episode>1</episode></episodedetails>' \
  > "$episodes/Paper Boats S01E01.nfo"
chmod -R a+rX "$media"

docker run -d --name jellyfin -p 127.0.0.1:18096:8096 -v "$media:/media:ro" "$image"

device="Living room" session=""
call() { # <method> <path> [JSON]
  curl --fail-with-body --silent --show-error --max-time 60 -X "$1" "$url$2" \
    -H "Authorization: MediaBrowser Client=\"live\", Device=\"$device\", DeviceId=\"live-$device\", Version=\"1.0\"${session:+, Token=\"$session\"}" \
    ${3:+-H 'Content-Type: application/json' --data "$3"}
}

live_until 180 "Jellyfin" call GET /Startup/User
call POST /Startup/Configuration '{"ServerName":"live","UICulture":"en-US","MetadataCountryCode":"US","PreferredMetadataLanguage":"en"}'
call POST /Startup/User "{\"Name\":\"ana\",\"Password\":\"$password\"}"
call POST /Startup/Complete
sign_in() { # <device>: what `call` is from then on
  device=$1 session=""
  session=$(call POST /Users/AuthenticateByName "{\"Username\":\"ana\",\"Pw\":\"$password\"}" | jq -r .AccessToken)
  live_keep session "$session"
}
sign_in "Living room"

library() { # <name> <directory> [kind]
  call POST "/Library/VirtualFolders?name=$1&refreshLibrary=false${3:+&collectionType=$3}" \
    "{\"LibraryOptions\":{\"Enabled\":true,\"EnableInternetProviders\":false,\"PathInfos\":[{\"Path\":\"/media/$2\"}]}}"
}
library Films films movies
library Shows shows tvshows
library Music music music
library Other other
call POST /Library/Refresh

items() { call GET "/Items?recursive=true&includeItemTypes=$1"; }
scanned() {
  [ "$(items Episode | jq .TotalRecordCount)" = 2 ] && [ "$(items Movie | jq .TotalRecordCount)" = 2 ] &&
    items Episode | jq -e 'any(.Items[]; .Name == "Pilot")' &&
    # Counted under the name of its folder first, and named a moment later.
    items Movie | jq -e 'any(.Items[]; .Name == "Paper Boat")'
}
live_until 180 "the scan" scanned

call POST '/Auth/Keys?app=paapeos'
live_keep token "$(call GET /Auth/Keys | jq -r '.Items[] | select(.AppName == "paapeos") | .AccessToken')"

# A player says so again and again, or the server takes it for gone.
play() { # <item> <whether it is paused>
  local playing="{\"ItemId\":\"$1\",\"MediaSourceId\":\"$1\",\"CanSeek\":true,\"IsPaused\":$2,\"PlayMethod\":\"DirectPlay\",\"PositionTicks\":10000000}"
  call POST /Sessions/Playing "$playing"
  (while sleep 20; do call POST /Sessions/Playing/Progress "$playing" || true; done) > /dev/null 2>&1 < /dev/null &
}
episode=$(items Episode | jq -r '.Items[] | select(.Name == "Pilot") | .Id')
film=$(items Movie | jq -r '.Items[] | select(.Name == "Paper Boat") | .Id')
play "$episode" true
sign_in Tablet
play "$film" false
sign_in Laptop

# What the server really says to a key, to renew the fixtures from.
mkdir -p live-artifacts
ask() { curl --fail-with-body --silent --show-error -H "Authorization: MediaBrowser Token=\"$(cat "$LIVE_DIR/token")\"" "$url$1" | jq .; }
ask /Library/VirtualFolders > live-artifacts/folders.json
ask /Sessions > live-artifacts/sessions.json
films=$(jq -r '.[] | select(.Name == "Films") | .ItemId' live-artifacts/folders.json)
ask "/Items?parentId=$films&recursive=true&includeItemTypes=Movie&limit=0&enableTotalRecordCount=true" > live-artifacts/count.json

live_export URL "$url"
live_export TOKEN_FILE "$LIVE_DIR/token"

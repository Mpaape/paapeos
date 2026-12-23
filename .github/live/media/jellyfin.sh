#!/usr/bin/env bash
# Jellyfin with clips made here and no metadata provider: a film with a
# poster and a TMDB id, a series of two seasons, one watched and one begun, a
# series nobody began, two people, one of whom sees only the films, and a
# player: a session with an open connection that writes down what it is told
# to play.
. "$(dirname "$0")/../_lib/common.sh"

url=http://127.0.0.1:18097
password=$(live_secret admin-password)
image=$(live_image jellyfin/jellyfin 12.4@sha256:fea863d0cd9ec445985d9c75fc6ed64e38a1d2766cf0c250a33d553f4fc1b771)

media=$LIVE_DIR/media
film="$media/films/Paper Boat (2026)" boats="$media/shows/Paper Boats" kites="$media/shows/Paper Kites"
mkdir -p "$film" "$boats/Season 01" "$boats/Season 02" "$kites/Season 01"
chmod a+x "$LIVE_DIR"
made() {
  docker run --rm --user "$(id -u):$(id -g)" -v "$media:/media" --entrypoint /usr/lib/jellyfin-ffmpeg/ffmpeg "$image" \
    -loglevel error -f lavfi "$@"
}
made -i testsrc=duration=60:size=320x180:rate=5 -c:v libx264 -pix_fmt yuv420p /media/clip.mp4
made -i testsrc=size=400x600 -frames:v 1 /media/poster.jpg
cp "$media/clip.mp4" "$film/Paper Boat (2026).mp4"
cp "$media/clip.mp4" "$boats/Season 01/Paper Boats S01E01.mp4"
cp "$media/clip.mp4" "$boats/Season 02/Paper Boats S02E01.mp4"
cp "$media/clip.mp4" "$boats/Season 02/Paper Boats S02E02.mp4"
mv "$media/clip.mp4" "$kites/Season 01/Paper Kites S01E01.mp4"
cp "$media/poster.jpg" "$film/poster.jpg"
mv "$media/poster.jpg" "$boats/poster.jpg"
echo '<tvshow><title>Paper Boats</title><plot>They float.</plot><tvdbid>12345</tvdbid><uniqueid type="tvdb">12345</uniqueid></tvshow>' \
  > "$boats/tvshow.nfo"
# An id TMDB does not have: with a real one the server fetches that film's
# pictures, whatever the library says about providers.
echo '<movie><title>Paper Boat</title><year>2026</year><tmdbid>999999603</tmdbid><uniqueid type="tmdb">999999603</uniqueid></movie>' \
  > "$film/movie.nfo"
chmod -R a+rX "$media"

docker run -d --name jellyfin -p 127.0.0.1:18097:8096 -v "$media:/media:ro" "$image"

session=""
who='MediaBrowser Client="Jellyfin for Tizen", Device="Samsung Smart TV", DeviceId="live-tv", Version="1.0"'
call() { # <method> <path> [JSON]
  curl --fail-with-body --silent --show-error --max-time 60 -X "$1" "$url$2" \
    -H "Authorization: $who${session:+, Token=\"$session\"}" \
    ${3:+-H 'Content-Type: application/json' --data "$3"}
}

live_until 180 "Jellyfin" call GET /Startup/User
call POST /Startup/Configuration '{"ServerName":"live","UICulture":"en-US","MetadataCountryCode":"US","PreferredMetadataLanguage":"en"}'
call POST /Startup/User "{\"Name\":\"ana\",\"Password\":\"$password\"}"
call POST /Startup/Complete
session=$(call POST /Users/AuthenticateByName "{\"Username\":\"ana\",\"Pw\":\"$password\"}" | jq -r .AccessToken)
live_keep session "$session"
call POST /Users/New "{\"Name\":\"bo\",\"Password\":\"$password\"}" > /dev/null

library() { # <name> <directory> <kind>
  call POST "/Library/VirtualFolders?name=$1&refreshLibrary=false&collectionType=$3" \
    "{\"LibraryOptions\":{\"Enabled\":true,\"EnableInternetProviders\":false,\"PathInfos\":[{\"Path\":\"/media/$2\"}]}}"
}
library Films films movies
library Shows shows tvshows
# The second person may not see the series.
bo=$(call GET /Users | jq -r '.[] | select(.Name == "bo") | .Id')
films=$(call GET /Library/VirtualFolders | jq -r '.[] | select(.Name == "Films") | .ItemId')
call POST "/Users/$bo/Policy" \
  "$(call GET "/Users/$bo" | jq --arg films "$films" '.Policy | .EnableAllFolders = false | .EnabledFolders = [$films]')"
call POST /Library/Refresh

items() { call GET "/Items?recursive=true&includeItemTypes=$1"; }
scanned() {
  [ "$(items Episode | jq .TotalRecordCount)" = 4 ] && [ "$(items Movie | jq .TotalRecordCount)" = 1 ] &&
    items Series | jq -e '[.Items[] | select(.ImageTags.Primary)] | length == 1'
}
live_until 180 "the scan" scanned

episode() { items Episode | jq -r ".Items[] | select(.SeriesName == \"Paper Boats\" and .ParentIndexNumber == $1 and .IndexNumber == $2) | .Id"; }
call POST "/UserPlayedItems/$(episode 1 1)" > /dev/null
# 20 of its 60 seconds.
call POST "/UserItems/$(episode 2 1)/UserData" '{"PlaybackPositionTicks":200000000,"Played":false}' > /dev/null

call POST '/Auth/Keys?app=paapeos'
live_keep token "$(call GET /Auth/Keys | jq -r '.Items[] | select(.AppName == "paapeos") | .AccessToken')"

# The player: it says what it can do, keeps a connection open and writes down
# each command.
cat > "$LIVE_DIR/player.py" <<'PY'
import base64, json, os, socket, struct, sys, time

port, header, told = int(sys.argv[1]), os.environ["PLAYER"], sys.argv[2]
link = socket.create_connection(("127.0.0.1", port))
link.sendall((f"GET /socket HTTP/1.1\r\nHost: 127.0.0.1:{port}\r\nUpgrade: websocket\r\nConnection: Upgrade\r\n"
              f"Sec-WebSocket-Version: 13\r\nSec-WebSocket-Key: {base64.b64encode(os.urandom(16)).decode()}\r\n"
              f"Authorization: {header}\r\n\r\n").encode())
data = b""
while b"\r\n\r\n" not in data:
    data += link.recv(4096)
answer, data = data.split(b"\r\n\r\n", 1)
assert b" 101 " in answer.split(b"\r\n")[0], answer
print("connected", flush=True)

def say(code, body):  # what a client sends is masked, here with zeros
    link.sendall(bytes([0x80 | code, 0x80 | len(body)]) + b"\0" * 4 + body)

def need(size):
    global data
    while len(data) < size:
        try:
            more = link.recv(65536)
        except socket.timeout:
            say(1, b'{"MessageType":"KeepAlive"}')
            continue
        if not more:
            sys.exit("closed")
        data += more
    taken, data = data[:size], data[size:]
    return taken

link.settimeout(20)
text = b""
while True:
    first, size = need(2)
    size = size & 0x7F
    if size == 126:
        size, = struct.unpack(">H", need(2))
    elif size == 127:
        size, = struct.unpack(">Q", need(8))
    body = need(size)
    if first & 0x0F == 9:
        say(10, body)
    if first & 0x0F > 1:
        continue
    text += body
    if first & 0x80:
        message, text = json.loads(text), b""
        print(message["MessageType"], flush=True)
        if message["MessageType"] == "Play":
            with open(told, "a") as file:
                file.write(json.dumps(message["Data"]) + "\n")
PY
call POST /Sessions/Capabilities/Full '{"PlayableMediaTypes":["Audio","Video"],"SupportedCommands":[],"SupportsMediaControl":true}'
: > "$LIVE_DIR/told"
PLAYER="$who, Token=\"$session\"" nohup python3 "$LIVE_DIR/player.py" 18097 "$LIVE_DIR/told" > "$LIVE_DIR/player.log" 2>&1 < /dev/null &
ready() { call GET /Sessions | jq -e 'any(.[]; .DeviceName == "Samsung Smart TV" and .SupportsRemoteControl)'; }
live_until 30 "the player" ready

# What the server really says to a key, to renew the fixtures from.
mkdir -p live-artifacts
ask() { curl --fail-with-body --silent --show-error -H "Authorization: MediaBrowser Token=\"$(cat "$LIVE_DIR/token")\"" "$url$1" | jq .; }
ana=$(ask /Users | jq -r '.[] | select(.Name == "ana") | .Id')
ask /Sessions > live-artifacts/players.json
ask "/UserViews?userId=$ana" > live-artifacts/views.json
ask "/UserItems/Resume?userId=$ana" > live-artifacts/resume.json
ask "/Items/Latest?userId=$ana&includeItemTypes=Movie,Episode" > live-artifacts/latest.json
ask "/Items/$(episode 2 1)?userId=$ana" > live-artifacts/episode.json

live_export URL "$url"
live_export TOKEN_FILE "$LIVE_DIR/token"
live_export TOLD "$LIVE_DIR/told"

# The desktop client (ADR 42) as a person meets it: installed, started from
# the entry `install` wrote, approved from another device, closed, opened
# again without an approval, a service in a window of its own, uninstalled.
# shellcheck shell=bash
#
# A system's script defines these, then calls `smoke`:
#   desk_config         prints where the program reads its configuration
#   desk_entry          prints the menu entry, and the program's own directory
#   desk_start          starts the program from that entry
#   desk_pid            prints the running program's process, or fails
#   desk_titles         prints the titles of its windows, one per line
#   desk_texts          prints what its first window shows, one text per line
#   desk_shot <bmp>     takes a picture of its first window
#   desk_search <text>  types `/`, the text and Enter into its first window: the
#                       shell's search, and its first result
#   desk_close          closes its first window, as a person does
#   desk_stop           ends the program
#   smoke_png <bmp> <png>   writes the picture as PNG

PYTHON=${PYTHON:-python3}
SMOKE_URL=http://127.0.0.1:18741
SMOKE_SERVICE_URL=http://127.0.0.1:18742/
SMOKE_SERVICE="Smoke service"
SMOKE_OUT=$PWD/live-artifacts

# Git Bash gives a Windows program its paths in the form it reads.
native() { if command -v cygpath > /dev/null; then cygpath -m "$1"; else echo "$1"; fi; }

smoke_end() {
  local status=$?
  set +e
  if [ "$status" != 0 ]; then
    # What the window showed when it went wrong.
    desk_titles > "$SMOKE_OUT/failed-titles.txt" 2>&1
    desk_texts > "$SMOKE_OUT/failed-texts.txt" 2>&1
    desk_shot "$LIVE_DIR/failed.bmp" && smoke_png "$LIVE_DIR/failed.bmp" "$SMOKE_OUT/failed.png"
    tail -n 60 "$SMOKE_OUT"/*.txt "$LIVE_DIR/server.log" "$LIVE_DIR/service.log"
  fi
  # shellcheck disable=SC2046
  kill $(jobs -p) 2> /dev/null
  return "$status"
}

# smoke_colours <bmp>: how many different colours a picture has.
smoke_colours() {
  "$PYTHON" - "$(native "$1")" << 'PY'
import struct, sys
data = open(sys.argv[1], "rb").read()
start, = struct.unpack_from("<I", data, 10)
width, height = struct.unpack_from("<ii", data, 18)
size = struct.unpack_from("<H", data, 28)[0] // 8
row = (width * size + 3) // 4 * 4
print(len({data[at:at + 3]
           for y in range(0, abs(height), 2)
           for at in range(start + y * row, start + y * row + width * size, 2 * size)}))
PY
}

# smoke_picture <name>: the first window's picture, kept, and more than a
# blank page or a few flat colours.
smoke_picture() {
  local colours
  desk_shot "$LIVE_DIR/$1.bmp"
  smoke_png "$LIVE_DIR/$1.bmp" "$SMOKE_OUT/$1.png"
  colours=$(smoke_colours "$LIVE_DIR/$1.bmp")
  echo "$1: $colours colours"
  [ "$colours" -gt 32 ] || live_die "$1: only $colours colours, nothing was drawn"
}

smoke_api() { curl --fail --silent --show-error --max-time 10 -H @"$LIVE_DIR/bearer" "$SMOKE_URL$1"; }
# The credentials of programs the server holds, as <id> <name> <created>.
smoke_devices() { smoke_api /api/v1/sessions | jq -r '.sessions.data[] | select(.kind == "device") | "\(.id) \(.name) \(.created_at)"' | tr -d '\r'; }
smoke_has_code() {
  SMOKE_CODE=$(desk_texts | grep -oE '\b[A-Z0-9]{4}-[A-Z0-9]{4}\b' | head -n 1)
  [ -n "$SMOKE_CODE" ]
}
# The code to compare, which only the window shows: the text after its name.
smoke_verification() {
  desk_texts | sed 's/[[:space:]]*$//' | grep . | grep -xF -A 1 "Verification code" | tail -n 1 | grep -xE '[0-9]+'
}
smoke_signed_in() { [ -n "$(smoke_devices)" ]; }
# The shell's dock, which none of the program's own pages has.
smoke_shell_shown() { desk_texts | grep -qxF "All apps"; }
smoke_gone() { ! desk_pid; }
smoke_service_window() { desk_titles | grep -qxF "$SMOKE_SERVICE"; }
smoke_service_bar() {
  local texts
  texts=$(desk_texts)
  printf '%s\n' "$texts" | grep -qxF "Back to paapeOS" &&
    printf '%s\n' "$texts" | grep -qxF "Close"
}

# Approves the code the window shows, through the forms of the server's
# pages, as crates/paapeos-desktop/tests/signin.rs does: whoever approves
# types the verification code they read there.
smoke_approve() {
  local jar=$LIVE_DIR/cookies csrf typed
  typed=$(smoke_verification) || live_die "the window shows no verification code"
  curl --fail --silent --show-error -o /dev/null -c "$jar" \
    --data-urlencode "token@$LIVE_DIR/token.form" --data "next=/" "$SMOKE_URL/login"
  csrf=$(curl --fail --silent --show-error -b "$jar" "$SMOKE_URL/device?code=$SMOKE_CODE" \
    | grep -oE 'name="csrf" value="[^"]+"' | head -n 1 | cut -d'"' -f4)
  [ -n "$csrf" ] || live_die "the approval page has no form for the window's code"
  live_mask "$csrf"
  curl --fail --silent --show-error -o /dev/null -b "$jar" \
    --data "code=$SMOKE_CODE" --data "role=viewer" --data "name=desktop" --data "typed=$typed" \
    --data "decision=approve" --data "csrf=$csrf" "$SMOKE_URL/device"
}

smoke_serve() {
  local token
  token=$(live_secret token)
  printf '%s' "$token" > "$LIVE_DIR/token.form"
  printf 'Authorization: Bearer %s\n' "$token" > "$LIVE_DIR/bearer"

  # The service: a page whose picture only a browser asks for.
  mkdir -p "$LIVE_DIR/service"
  cat > "$LIVE_DIR/service/index.html" << 'HTML'
<!doctype html><title>A page</title><body style="background:linear-gradient(teal,gold)">
<h1>The test service</h1><img src="opened.svg" alt="">
HTML
  echo '<svg xmlns="http://www.w3.org/2000/svg" width="99" height="99"><circle cx="50" cy="50" r="40"/></svg>' \
    > "$LIVE_DIR/service/opened.svg"
  # Bound as a plain TCP server: Python's own way asks the network for this
  # machine's name, which is slow and opens a permission dialog on macOS.
  "$PYTHON" -u -c '
import os, sys
from http.server import HTTPServer, SimpleHTTPRequestHandler
from socketserver import TCPServer
os.chdir(sys.argv[1])
HTTPServer.server_bind = TCPServer.server_bind
HTTPServer(("127.0.0.1", 18742), SimpleHTTPRequestHandler).serve_forever()' "$(native "$LIVE_DIR/service")" \
    > "$LIVE_DIR/service.log" 2>&1 &

  cat > "$LIVE_DIR/server.toml" << EOF
[server]
listen = "127.0.0.1:18741"
shell = true
[auth]
mode = "token"
[[auth.tokens]]
name = "owner"
role = "operator"
sha256 = "$(printf '%s' "$token" | "$BIN/paaped" token hash | grep -oE '[0-9a-f]{64}')"
[state]
path = "$(native "$LIVE_DIR")/state.redb"
[[services]]
id = "smoke"
adapter = "web"
name = "$SMOKE_SERVICE"
url = "$SMOKE_SERVICE_URL"
EOF
  "$BIN/paaped" --config "$(native "$LIVE_DIR/server.toml")" > "$LIVE_DIR/server.log" 2>&1 &
  live_wait "$SMOKE_SERVICE_URL" 30
  live_wait "$SMOKE_URL/login" 60
}

smoke() {
  local desktop=$BIN/paapeos-desktop config first entry
  mkdir -p "$SMOKE_OUT"
  # Without debug assertions the client is what a release is: no console on
  # Windows, no developer tools.
  cargo build --locked -p paaped -p paapeos-desktop --features paapeos-desktop/window \
    --config profile.dev.package.paapeos-desktop.debug-assertions=false
  trap smoke_end EXIT
  smoke_serve

  # The address a person types on the first run, already written.
  config=$(desk_config)
  mkdir -p "$(dirname "$config")"
  echo "url = \"$SMOKE_URL\"" > "$config"

  echo "== install"
  "$desktop" install
  while read -r entry; do
    [ -e "$entry" ] || live_die "install did not write $entry"
  done < <(desk_entry)

  echo "== first start: an approval"
  desk_start
  live_until 90 "the window's code" smoke_has_code
  smoke_picture 1-code
  smoke_approve
  live_until 60 "the device's credential" smoke_signed_in
  live_until 90 "the shell" smoke_shell_shown
  desk_titles | tee "$SMOKE_OUT/titles.txt"
  sleep 3
  smoke_picture 2-shell
  first=$(smoke_devices)
  echo "$first"
  desk_close
  live_until 30 "the closed program" smoke_gone

  echo "== second start: no approval"
  desk_start
  live_until 90 "the shell, the second time" smoke_shell_shown
  if smoke_has_code; then live_die "the second start asked for an approval"; fi
  [ "$(smoke_devices)" = "$first" ] || live_die "the second start signed in again"
  sleep 3
  smoke_picture 3-second-start

  echo "== the service in its own window"
  desk_search "$SMOKE_SERVICE"
  live_until 60 "the service's window" smoke_service_window
  live_until 60 "the service's page in it" grep -q 'GET /opened.svg' "$LIVE_DIR/service.log"
  live_until 60 "the service's bar" smoke_service_bar
  desk_titles | tee -a "$SMOKE_OUT/titles.txt"
  sleep 2
  smoke_picture 4-service
  desk_pid > /dev/null || live_die "the program ended"

  echo "== sign out and uninstall"
  desk_stop
  live_until 30 "the ended program" smoke_gone
  "$desktop" sign-out
  [ -z "$(smoke_devices)" ] || live_die "sign-out left the credential on the server"
  "$desktop" uninstall
  while read -r entry; do
    if [ -e "$entry" ] || [ -L "$entry" ]; then live_die "uninstall left $entry"; fi
  done < <(desk_entry)
  echo "nothing of the entry remains"
}

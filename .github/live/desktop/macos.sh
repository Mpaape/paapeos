#!/usr/bin/env bash
# The desktop client on macOS: the bundle in ~/Applications, WKWebView, the
# Keychain. The steps are in _smoke.sh.
# runs-on: macos-15-intel
# test: none
. "$(dirname "$0")/../_lib/common.sh"
. "$(dirname "$0")/_smoke.sh"

BIN=$PWD/target/debug

# events <AppleScript>: said to the program's process, through System Events.
events() {
  local pid
  pid=$(desk_pid) || return 1
  osascript -e "with timeout of 60 seconds
    tell application \"System Events\" to tell (first process whose unix id is $pid)
      $1
    end tell
  end timeout"
}

desk_config() { echo "$HOME/Library/Application Support/paapeos/config.toml"; }
desk_entry() { echo "$HOME/Applications/paapeOS.app"; }
desk_start() { open "$HOME/Applications/paapeOS.app"; }
desk_pid() { pgrep -x paapeos-desktop | head -n 1 | grep .; }
desk_titles() {
  events 'set AppleScript'"'"'s text item delimiters to linefeed
      return (name of every window) as text'
}
desk_texts() {
  events 'set shown to ""
      repeat with part in (entire contents of window 1)
        try
          set shown to shown & (value of part as text) & linefeed
        end try
        try
          set shown to shown & (description of part as text) & linefeed
        end try
      end repeat
      return shown'
}
desk_shot() {
  local area
  events 'set frontmost to true' > /dev/null
  area=$(events 'set {x, y} to position of window 1
      set {w, h} to size of window 1
      return (x as text) & "," & y & "," & w & "," & h')
  screencapture -x -t bmp -R "$area" "$1"
}
desk_type() {
  events 'set frontmost to true' > /dev/null
  if [ "$1" = "{enter}" ]; then events 'key code 36'; else events "keystroke \"$1\""; fi
}
desk_close() { events 'click (first button of window 1 whose subrole is "AXCloseButton")'; }
desk_stop() { kill "$(desk_pid)"; }
smoke_png() { sips -s format png "$1" --out "$2" > /dev/null; }

smoke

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
  local pid
  pid=$(desk_pid) || return 1
  osascript - "$pid" << 'EOF'
on told(part)
  set shown to ""
  tell application "System Events"
    try
      set said to value of part
      if class of said is text then set shown to shown & said & linefeed
    end try
    try
      set said to description of part
      if class of said is text then set shown to shown & said & linefeed
    end try
    try
      set parts to UI elements of part
    on error
      set parts to {}
    end try
  end tell
  repeat with inner in parts
    set shown to shown & my told(inner)
  end repeat
  return shown
end told

on run {pid}
  tell application "System Events" to set seen to window 1 of (first process whose unix id is (pid as integer))
  return my told(seen)
end run
EOF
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
desk_close() { events 'click (first button of window 1 whose subrole is "AXCloseButton")' > /dev/null; }
desk_stop() { kill "$(desk_pid)"; }
smoke_png() { sips -s format png "$1" --out "$2" > /dev/null; }

smoke

#!/usr/bin/env bash
# The desktop client on Windows: the Start menu's shortcut, WebView2, the
# Credential Manager. The steps are in _smoke.sh.
# runs-on: windows-latest
# test: none
. "$(dirname "$0")/../_lib/common.sh"
PYTHON=python
. "$(dirname "$0")/_smoke.sh"

BIN=$PWD/target/debug
ROAMING=$(cygpath -u "$APPDATA")
WINDOW=$(native "$PWD/.github/live/desktop/_window.ps1")

# What is typed is no path: Git Bash must not turn `/` into one.
window() { MSYS_NO_PATHCONV=1 powershell -NoProfile -ExecutionPolicy Bypass -File "$WINDOW" "$@" | tr -d '\r'; }

desk_config() { echo "$ROAMING/paapeos/config.toml"; }
desk_entry() {
  echo "$ROAMING/Microsoft/Windows/Start Menu/Programs/paapeOS.lnk"
  echo "$ROAMING/paapeos-desktop"
}
desk_start() { powershell -NoProfile -Command "Start-Process -FilePath (Join-Path \$env:APPDATA 'Microsoft/Windows/Start Menu/Programs/paapeOS.lnk')"; }
desk_pid() { window pid; }
desk_titles() { window titles; }
desk_texts() { window texts; }
desk_shot() { window shot "$(native "$1")"; }
desk_type() { window type "$1"; }
desk_close() { window close; }
desk_stop() { window stop; }
smoke_png() { window png "$(native "$1")" "$(native "$2")"; }

smoke

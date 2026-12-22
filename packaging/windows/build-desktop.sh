#!/usr/bin/env bash
# The desktop client's MSI (paapeos-desktop.wxs), on Windows in Git Bash.
#   build-desktop.sh <version> <paapeos-desktop.exe> <file.msi>
# The WiX Toolset 3.14 (free, MS-RL) is downloaded and checked against its
# known sum, whichever one the computer has.
set -euo pipefail
version=${1:?version} exe=${2:?program} out=${3:?file to write}
root=$(cd "$(dirname "$0")/../.." && pwd -W)
work=$(cygpath -m "$(mktemp -d)")
trap 'rm -rf "$work"' EXIT

curl -fsSL --retry 3 -o "$work/wix.zip" \
  https://github.com/wixtoolset/wix3/releases/download/wix3141rtm/wix314-binaries.zip
echo "6ac824e1642d6f7277d0ed7ea09411a508f6116ba6fae0aa5f2c7daa2ff43d31  $work/wix.zip" | sha256sum -c -
# Windows' own tar reads zip files; Git Bash may have no unzip.
mkdir "$work/wix"
"$(cygpath -S)/tar.exe" -xf "$work/wix.zip" -C "$work/wix"

cp "$exe" "$work/paapeos-desktop.exe"
"$work/paapeos-desktop.exe" icon "$work/paapeos.ico"
# MSI versions are numbers only: a pre-release is built with its numbers.
"$work/wix/candle.exe" -nologo -arch x64 "-dVersion=${version%%-*}" "-dBinaries=$work" "-dRoot=$root" \
  -out "$work/desktop.wixobj" "$root/packaging/windows/paapeos-desktop.wxs"
"$work/wix/light.exe" -nologo -spdb -out "$out" "$work/desktop.wixobj"

#!/usr/bin/env bash
# Makes the Android TV application of a release from its module file, unsigned
# and with no server in it:
#   paapeos-android-tv-VERSION-unsigned.apk
# ../android/sign.sh makes of it what a television installs. Needs rustup, a
# JDK 17 and Android's command-line tools (ANDROID_HOME).
#
# usage: build.sh VERSION MODULE OUT
set -euo pipefail
[ $# = 3 ] || { sed -n '8s/^# //p' "$0" >&2; exit 2; }
version=$1
module=$(realpath "$2")
mkdir -p "$3"
out=$(realpath "$3")
cd "$(dirname "$0")/../.."
work=$(mktemp -d)
trap 'rm -rf "$work"' EXIT

# The same parts as the phone's client (../android/build.sh), and no others:
# the command takes the newest it finds.
sdk=${ANDROID_HOME:-${ANDROID_SDK_ROOT:-/usr/local/lib/android/sdk}}
sdkmanager=$(find "$sdk/cmdline-tools" -type f -name sdkmanager -print -quit)
[ -n "$sdkmanager" ] || { echo "no sdkmanager under $sdk/cmdline-tools" >&2; exit 1; }
"$sdkmanager" --sdk_root="$sdk" --install 'platforms;android-36' 'build-tools;36.0.0'
mkdir -p "$work/sdk/platforms" "$work/sdk/build-tools"
ln -s "$sdk/platforms/android-36" "$work/sdk/platforms/"
ln -s "$sdk/build-tools/36.0.0" "$work/sdk/build-tools/"

export JAVA_HOME=${JAVA_HOME_17_X64:-${JAVA_HOME:?a JDK 17}}
cargo run --locked -q -p paapeos-cli -- tv pack-android --module "$module" \
  --sdk "$work/sdk" --unsigned --out "$out/paapeos-android-tv-$version-unsigned.apk"

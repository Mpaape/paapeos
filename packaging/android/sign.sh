#!/usr/bin/env bash
# Signs the packages of build.sh and reads each one back. Builds nothing:
# needs only build-tools 36.0.0 (ANDROID_HOME) and a JDK, so that the key is
# never where other people's code runs.
#
#   ANDROID_KEYSTORE_FILE      the keystore (PKCS12), with one key
#   ANDROID_KEYSTORE_PASSWORD  its password, which is the key's too
#   ANDROID_KEY_ALIAS          the name of the key in it
#
# Leaves in OUT paapeos-android-VERSION-ABI.apk, and the SHA-256 of the
# certificate that signed them in android-certificate.txt. A package that does
# not say what it should never reaches OUT.
#
# usage: sign.sh IN OUT
set -euo pipefail
[ $# = 2 ] || { sed -n '14s/^# //p' "$0" >&2; exit 2; }
: "${ANDROID_KEYSTORE_FILE:?}" "${ANDROID_KEYSTORE_PASSWORD:?}" "${ANDROID_KEY_ALIAS:?}"
export ANDROID_KEYSTORE_PASSWORD
die() { echo "sign.sh: $*" >&2; exit 1; }

in=$(realpath "$1")
mkdir -p "$2"
out=$(realpath "$2")
table=$(dirname "$(realpath "$0")")/version-codes.txt
tools=${ANDROID_HOME:-${ANDROID_SDK_ROOT:-/usr/local/lib/android/sdk}}/build-tools/36.0.0
[ -x "$tools/apksigner" ] || die "no build-tools 36.0.0 in $tools"
work=$(mktemp -d)
trap 'rm -rf "$work"' EXIT

first=$(find "$in" -name 'paapeos-android-*-arm64-v8a-unsigned.apk')
[ -f "$first" ] || die "not exactly one package for arm64-v8a in $in"
version=$(basename "$first" -arm64-v8a-unsigned.apk)
version=${version#paapeos-android-}
code=$(awk -v version="$version" '$1 == version { print $2 }' "$table")
[ -n "$code" ] || die "$version has no line in $table"

# What a package must say of itself, to the letter.
says() { grep -qF -e "$1" <<< "$badging" || die "$name does not say: $1"; }

for abi in arm64-v8a x86_64; do
  name=paapeos-android-$version-$abi.apk
  "$tools/zipalign" -P 16 -f 4 "$in/${name%.apk}-unsigned.apk" "$work/aligned.apk"
  # The passwords are named, not given: an argument is seen by every process.
  "$tools/apksigner" sign --ks "$ANDROID_KEYSTORE_FILE" --ks-key-alias "$ANDROID_KEY_ALIAS" \
    --ks-pass env:ANDROID_KEYSTORE_PASSWORD --key-pass env:ANDROID_KEYSTORE_PASSWORD \
    --v4-signing-enabled false --out "$work/$name" "$work/aligned.apk"

  "$tools/zipalign" -c -P 16 4 "$work/$name"
  certs=$("$tools/apksigner" verify --print-certs "$work/$name")
  echo "$certs"
  if grep -qi 'CN=Android Debug' <<< "$certs"; then die "that is a debug key: every computer has its own"; fi
  sed -n 's/^.*certificate SHA-256 digest: *\([0-9a-f]\{64\}\)$/\1/p' <<< "$certs" >> "$work/certificates"

  badging=$("$tools/aapt" dump badging "$work/$name")
  says "package: name='org.paapeos.android' versionCode='$code' versionName='$version'"
  # The whole line: one architecture and no other.
  grep -qxF -e "native-code: '$abi'" <<< "$badging" || die "$name is not for $abi alone"
  if grep -q '^application-debuggable' <<< "$badging"; then die "$name can be debugged"; fi
done

certificate=$(sort -u "$work/certificates")
[[ $certificate =~ ^[0-9a-f]{64}$ ]] || die "the packages do not have one certificate: $certificate"
cp "$work"/paapeos-android-*.apk "$out/"
echo "$certificate" > "$out/android-certificate.txt"
echo "certificate SHA-256: $certificate"

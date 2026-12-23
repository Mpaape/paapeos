#!/usr/bin/env bash
# Signs the packages of build.sh, and the one of ../android-tv/build.sh when it
# is there, and reads each one back. Builds nothing: needs only build-tools
# 36.0.0 (ANDROID_HOME) and a JDK, so that the key is never where other
# people's code runs.
#
#   ANDROID_KEYSTORE_FILE      the keystore (PKCS12), with one key
#   ANDROID_KEYSTORE_PASSWORD  its password, which is the key's too
#   ANDROID_KEY_ALIAS          the name of the key in it
#
# Leaves in OUT paapeos-android-VERSION-ABI.apk and
# paapeos-android-tv-VERSION.apk, and the SHA-256 of the certificate that
# signed them in android-certificate.txt. When one package does not say what
# it should, none reaches OUT.
#
# usage: sign.sh IN OUT
set -euo pipefail
[ $# = 2 ] || { sed -n '16s/^# //p' "$0" >&2; exit 2; }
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

# The phone's client is there whole, or not at all.
phone=$(find "$in" -name 'paapeos-android-[0-9]*-unsigned.apk')
tv=$(find "$in" -name 'paapeos-android-tv-*-unsigned.apk')
version=""
if [ -n "$phone" ]; then
  first=$(grep -e '-arm64-v8a-unsigned\.apk$' <<< "$phone" || true)
  [ -f "$first" ] || die "not exactly one package for arm64-v8a in $in"
  version=$(basename "$first" -arm64-v8a-unsigned.apk)
  version=${version#paapeos-android-}
fi
if [ -n "$tv" ]; then
  [ -f "$tv" ] || die "more than one package for Android TV in $in"
  of=$(basename "$tv" -unsigned.apk)
  of=${of#paapeos-android-tv-}
  [ "${version:-$of}" = "$of" ] || die "packages of two versions, $version and $of"
  version=$of
fi
[ -n "$version" ] || die "no package in $in"
code=$(awk -v version="$version" '$1 == version { print $2 }' "$table")
[ -n "$code" ] || die "$version has no line in $table"

# What a package must say of itself, to the letter.
says() { grep -qF -e "$1" <<< "$badging" || die "$name does not say: $1"; }

# sign NAME ID: signs NAME-unsigned.apk as NAME.apk, and reads back what every
# package says. What this one says of itself stays in $badging.
sign() {
  name=$1.apk
  "$tools/zipalign" -P 16 -f 4 "$in/$1-unsigned.apk" "$work/aligned"
  # The passwords are named, not given: an argument is seen by every process.
  "$tools/apksigner" sign --ks "$ANDROID_KEYSTORE_FILE" --ks-key-alias "$ANDROID_KEY_ALIAS" \
    --ks-pass env:ANDROID_KEYSTORE_PASSWORD --key-pass env:ANDROID_KEYSTORE_PASSWORD \
    --v4-signing-enabled false --out "$work/$name" "$work/aligned"

  "$tools/zipalign" -c -P 16 4 "$work/$name"
  certs=$("$tools/apksigner" verify --print-certs "$work/$name")
  echo "$certs"
  if grep -qi 'CN=Android Debug' <<< "$certs"; then die "that is a debug key: every computer has its own"; fi
  sed -n 's/^.*certificate SHA-256 digest: *\([0-9a-f]\{64\}\)$/\1/p' <<< "$certs" >> "$work/certificates"

  badging=$("$tools/aapt" dump badging "$work/$name")
  says "package: name='$2' versionCode='$code' versionName='$version'"
  if grep -q '^application-debuggable' <<< "$badging"; then die "$name can be debugged"; fi
}

if [ -n "$phone" ]; then
  for abi in arm64-v8a x86_64; do
    sign "paapeos-android-$version-$abi" org.paapeos.android
    # The whole line: one architecture and no other.
    grep -qxF -e "native-code: '$abi'" <<< "$badging" || die "$name is not for $abi alone"
  done
fi
if [ -n "$tv" ]; then
  sign "paapeos-android-tv-$version" org.paapeos.tv
  # For every television: the module is WebAssembly.
  if grep -q '^native-code:' <<< "$badging"; then die "$name is not for every architecture"; fi
  says "leanback-launchable-activity: name='org.paapeos.tv.MainActivity'"
  # Android TV shows no application without its banner.
  grep -q "^application: .* banner='res/[^']" <<< "$badging" || die "$name has no banner"
  # It asks for the house's address: nobody's is in it.
  manifest=$("$tools/aapt2" dump xmltree --file AndroidManifest.xml "$work/$name")
  grep -A1 '"paapeos\.server"' <<< "$manifest" | grep -q 'value([^)]*)=""' || die "$name has a server in it"
fi

certificate=$(sort -u "$work/certificates")
[[ $certificate =~ ^[0-9a-f]{64}$ ]] || die "the packages do not have one certificate: $certificate"
cp "$work"/paapeos-android-*.apk "$out/"
echo "$certificate" > "$out/android-certificate.txt"
echo "certificate SHA-256: $certificate"

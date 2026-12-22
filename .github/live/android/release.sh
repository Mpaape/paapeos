#!/usr/bin/env bash
# The Android client built as a release builds it and signed with a key made
# up here and thrown away. The job "release package for Android" of ci.yml
# runs this same script.
# test: none
# cache: android-release
. "$(dirname "$0")/../_lib/common.sh"

version=$(sed -n 's/^version *= *"\(.*\)"/\1/p' Cargo.toml | head -n1)
packaging/android/build.sh "$version" "$LIVE_DIR/unsigned"

ANDROID_KEYSTORE_PASSWORD=$(live_secret keystore-password)
export ANDROID_KEYSTORE_PASSWORD
export ANDROID_KEYSTORE_FILE=$LIVE_DIR/throwaway.p12 ANDROID_KEY_ALIAS=throwaway
rm -f "$ANDROID_KEYSTORE_FILE"
make_key() {
  keytool -genkeypair -storetype PKCS12 -keystore "$1" -alias throwaway -dname "$2" \
    -keyalg RSA -keysize 2048 -validity 1 -storepass:env ANDROID_KEYSTORE_PASSWORD
}
make_key "$ANDROID_KEYSTORE_FILE" "CN=paapeOS throwaway key"
packaging/android/sign.sh "$LIVE_DIR/unsigned" live-artifacts

# The debug key signs nothing, whatever the keystore is called.
make_key "$LIVE_DIR/debug.p12" "CN=Android Debug, O=Android, C=US"
if ANDROID_KEYSTORE_FILE=$LIVE_DIR/debug.p12 \
  packaging/android/sign.sh "$LIVE_DIR/unsigned" "$LIVE_DIR/debug-signed"; then
  live_die "a debug key was accepted"
fi
[ -z "$(ls "$LIVE_DIR/debug-signed")" ] || live_die "a package signed with the debug key was left"
ls -l live-artifacts

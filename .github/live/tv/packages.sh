#!/usr/bin/env bash
# The television's module file and both packages made from it, as a release
# makes them; the Android one signed with a key made up here and thrown away.
# The job "television packages" of ci.yml runs this same script.
# test: none
# cache: tv-packages
. "$(dirname "$0")/../_lib/common.sh"

version=$(sed -n 's/^version *= *"\(.*\)"/\1/p' Cargo.toml | head -n1)
file=paapeos-tv-module-$version.zip
mkdir -p live-artifacts

# Twice, the television's own crates compiled again: the same bytes.
packaging/tv/build.sh "$version" "$LIVE_DIR/once"
cargo clean -p paapeos-tv -p paapeos-tv-tls --target wasm32-unknown-unknown --profile tv
packaging/tv/build.sh "$version" "$LIVE_DIR/twice"
cmp "$LIVE_DIR/once/$file" "$LIVE_DIR/twice/$file" || live_die "the module file is not the same twice"
cp "$LIVE_DIR/once/$file" live-artifacts/
module=$PWD/live-artifacts/$file
unzip -l "$module"
if unzip -p "$module" 'module/*.wasm' | grep -aqF -e "$PWD" -e "$HOME"; then
  live_die "a path of this computer is in the module"
fi

# Outside the repository: a person has the command and the file, no more.
cargo build --locked -p paapeos-cli
paapeos=$(realpath "${CARGO_TARGET_DIR:-target}")/debug/paapeos
mkdir -p "$LIVE_DIR/person"
(
  cd "$LIVE_DIR/person"
  "$paapeos" tv pack --module "$module" --out empty.wgt
  "$paapeos" tv pack --module "$module" --server https://paapeos.example.org --out house.wgt
)
for package in empty house; do
  list=$(unzip -Z1 "$LIVE_DIR/person/$package.wgt")
  for name in config.xml icon.png index.html paapeos_tv_bg.wasm paapeos_tv_tls_bg.wasm; do
    grep -qxF -e "$name" <<< "$list" || live_die "$package.wgt has no $name"
  done
  unzip -p "$LIVE_DIR/person/$package.wgt" config.xml | grep -F '<icon src="icon.png"/>'
done
if unzip -p "$LIVE_DIR/person/empty.wgt" config.xml | grep -q '<access'; then
  live_die "a package without a server reaches one"
fi
unzip -p "$LIVE_DIR/person/house.wgt" config.xml | grep -F 'origin="https://paapeos.example.org"'
cp "$LIVE_DIR/person/empty.wgt" "live-artifacts/paapeos-tv-$version-unsigned.wgt"

packaging/android-tv/build.sh "$version" "$module" "$LIVE_DIR/unsigned"
ANDROID_KEYSTORE_PASSWORD=$(live_secret keystore-password)
export ANDROID_KEYSTORE_PASSWORD
export ANDROID_KEYSTORE_FILE=$LIVE_DIR/throwaway.p12 ANDROID_KEY_ALIAS=throwaway
rm -f "$ANDROID_KEYSTORE_FILE"
keytool -genkeypair -storetype PKCS12 -keystore "$ANDROID_KEYSTORE_FILE" -alias throwaway \
  -dname "CN=paapeOS throwaway key" -keyalg RSA -keysize 2048 -validity 1 \
  -storepass:env ANDROID_KEYSTORE_PASSWORD
packaging/android/sign.sh "$LIVE_DIR/unsigned" live-artifacts

# A package with somebody's server in it is not one of a release.
mkdir -p "$LIVE_DIR/named"
JAVA_HOME=${JAVA_HOME_17_X64:-$JAVA_HOME} "$paapeos" tv pack-android --module "$module" --unsigned \
  --server https://paapeos.example.org --out "$LIVE_DIR/named/paapeos-android-tv-$version-unsigned.apk"
if packaging/android/sign.sh "$LIVE_DIR/named" "$LIVE_DIR/named-signed"; then
  live_die "a package with a server in it was signed"
fi
[ -z "$(ls "$LIVE_DIR/named-signed")" ] || live_die "a package with a server in it was left"

# The index of a release with these files lists both programs.
cargo run --locked -q -p paapeos-release --bin paapeos-index -- --release "$version" --tag "v$version" \
  --repository example/paapeos --dist live-artifacts --out "$LIVE_DIR/index"
for pair in android-tv:android-tv tv-module:television; do
  jq -e --arg key "${pair%%:*}" --arg platform "${pair##*:}" \
    '.entries[] | select(.key == $key) | .files | length == 1 and .[0].platform == $platform' \
    "$LIVE_DIR/index/index.json" > /dev/null || live_die "the index does not list ${pair%%:*}"
done
ls -l live-artifacts

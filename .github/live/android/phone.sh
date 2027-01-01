#!/usr/bin/env bash
# The Android client on a telephone, as its owner meets it: the release
# package, walked by touch and keyboard against a server of the same commit,
# over https with an authority of the server's own, then installed over the
# release before it. Here are the telephone, the packages and the server;
# _phone.py walks. Every step leaves a picture.
#
#   PHONE_ANDROID   the Android of the telephone, as the SDK names it
#   PHONE_GPU       how the emulator draws (`emulator -help-gpu`)
#   PHONE_RUN       the run whose package and server are tried; without it, a
#                   run of this same commit, or else they are built here
# test: none
# when: by hand
# cache: android-release
. "$(dirname "$0")/../_lib/common.sh"

root=$PWD here=$PWD/.github/live/android out=$PWD/live-artifacts
name=paapeos.example.org
version=$(sed -n 's/^version *= *"\(.*\)"/\1/p' Cargo.toml | head -n1)
mkdir -p "$out" "$LIVE_DIR/log"
said() { echo "== ${SECONDS}s: $*"; }

phone_end() {
  local status=$?
  set +e
  docker logs phone-proxy > "$out/proxy.log" 2>&1
  # Only what the client said, and what the system said of it.
  if [ -s "$LIVE_DIR/log/logcat" ]; then python3 "$here/_phone.py" log "$LIVE_DIR/log/logcat" > "$out/application.log"; fi
  cp "$LIVE_DIR/log/emulator" "$out/emulator.log"
  # Where the emulator was, when it ended by itself.
  for core in "$LIVE_DIR"/core.*; do
    if [ -s "$core" ]; then stack "$core" > "$out/emulator-ended.log" 2>&1; fi
  done
  # shellcheck disable=SC2046
  kill $(jobs -p) 2> /dev/null
  docker rm -f phone-proxy > /dev/null 2>&1
  return "$status"
}
trap phone_end EXIT
stack() {
  command -v gdb > /dev/null || sudo apt-get install -qy --no-install-recommends gdb > /dev/null
  gdb -batch -ex 'info threads' -ex 'bt 40' -ex 'x/6i $pc' "$(find "$sdk/emulator/qemu" -name 'qemu-system-x86_64-headless')" "$1"
}

# ------------------------------------------------------------ the telephone

# The images are not kept in the cache of the repository, which the builds
# already fill: they come from Google in less than a minute.
sdk=${ANDROID_HOME:-${ANDROID_SDK_ROOT:-/usr/local/lib/android/sdk}}
export ANDROID_HOME=$sdk ANDROID_AVD_HOME=$LIVE_DIR/avd PATH=$sdk/platform-tools:$sdk/emulator:$PATH
image="system-images;${PHONE_ANDROID:-android-37.2};google_apis;x86_64"
phone_install() {
  local sdkmanager
  # What _phone.py asks the client's pages with.
  sudo apt-get update -qq
  sudo apt-get install -qy --no-install-recommends python3-websocket
  sdkmanager=$(find "$sdk/cmdline-tools" -type f -name sdkmanager -print -quit)
  [ -n "$sdkmanager" ] || live_die "no sdkmanager under $sdk/cmdline-tools"
  "$sdkmanager" --sdk_root="$sdk" --install emulator platform-tools 'platforms;android-36' 'build-tools;36.0.0' "$image" < <(yes)
  mkdir -p "$ANDROID_AVD_HOME"
  echo no | "$(dirname "$sdkmanager")/avdmanager" create avd --force -n phone -k "$image"
  # To a page it is as large as one of 1080x2340: 393 by 851. Without a graphics
  # card each picture is drawn by the processor, and this is less than half.
  cat >> "$ANDROID_AVD_HOME/phone.avd/config.ini" <<CONF
hw.lcd.width=720
hw.lcd.height=1560
hw.lcd.density=293
hw.keyboard=no
hw.mainKeys=no
hw.ramSize=4096
hw.cpu.ncore=4
disk.dataPartition.size=4096M
skin.name=720x1560
CONF
}
sudo chmod 666 /dev/kvm
said "installing $image"
phone_install > "$LIVE_DIR/log/sdk" 2>&1 || { tail -n 40 "$LIVE_DIR/log/sdk"; live_die "the telephone could not be installed"; }
# The telephone asks this computer for names: the server's is at its own
# address for the computer it runs on.
echo "10.0.2.2 $name" | sudo tee -a /etc/hosts > /dev/null
# It draws in software, by ANGLE. `swiftshader_indirect` draws OpenGL ES by an
# older renderer, whose generated code ended the emulator while the client was
# starting: three times on Android 16, once within fifty starts.
echo "$LIVE_DIR/core.%e" | sudo tee /proc/sys/kernel/core_pattern > /dev/null
ulimit -c unlimited
emulator -avd phone -no-window -no-audio -no-boot-anim -no-snapshot -no-metrics -gpu "${PHONE_GPU:-swangle}" \
  -camera-back none -camera-front none > "$LIVE_DIR/log/emulator" 2>&1 &
said "the telephone starts"

# ----------------------------------------------- the packages and the server

# artifact <name> <directory>: what a run of ci.yml for this commit left, unless
# the workflow put it there already.
artifact() {
  local run=${PHONE_RUN:-} commit
  if [ -d "$2" ]; then return; fi
  [ -n "${GH_TOKEN:-}" ] && [ -n "${GITHUB_REPOSITORY:-}" ] || return 1
  if [ -z "$run" ]; then
    commit=$(git rev-parse HEAD)
    run=$(gh api "repos/$GITHUB_REPOSITORY/actions/artifacts?name=$1&per_page=100" \
      --jq "[.artifacts[] | select((.expired | not) and .workflow_run.head_sha == \"$commit\")][0].workflow_run.id // empty") || return 1
  fi
  [ -n "$run" ] || return 1
  for _ in 1 2 3; do
    if gh run download "$run" -R "$GITHUB_REPOSITORY" -n "$1" -D "$2"; then
      said "$1 of run $run"
      return
    fi
    rm -rf "$2"
    sleep 5
  done
  return 1
}
packages=$LIVE_DIR/packages
mkdir -p "$packages"
server() {
  if artifact paaped-x86_64-linux-musl "$LIVE_DIR/server"; then return; fi
  said "building the server"
  cargo build --locked -p paaped --target-dir "$LIVE_DIR/target"
  install -D "$LIVE_DIR/target/debug/paaped" "$LIVE_DIR/server/paaped"
}
client() {
  if artifact paapeos-android-release-throwaway-key "$LIVE_DIR/client"; then return; fi
  said "building the client"
  packaging/android/build.sh "$version" "$LIVE_DIR/client" x86_64
}
# At the same time: each in a directory of its own, so that neither waits.
server > "$LIVE_DIR/log/server" 2>&1 &
building=$!
client
wait "$building" || { tail -n 60 "$LIVE_DIR/log/server"; live_die "there is no server"; }
# Nothing is said of a server the workflow put there already.
grep '^==' "$LIVE_DIR/log/server" || true
paaped=$LIVE_DIR/server/paaped
chmod +x "$paaped"
"$paaped" --version

# One key, made here and thrown away, for both packages: Android puts one over
# another only when the same key signed them.
ANDROID_KEYSTORE_PASSWORD=$(live_secret keystore-password)
export ANDROID_KEYSTORE_PASSWORD
keytool -genkeypair -storetype PKCS12 -keystore "$LIVE_DIR/throwaway.p12" -alias throwaway \
  -dname "CN=paapeOS throwaway key" -keyalg RSA -keysize 2048 -validity 1 -storepass:env ANDROID_KEYSTORE_PASSWORD
sign() {
  local tools=$sdk/build-tools/36.0.0
  "$tools/zipalign" -P 16 -f 4 "$1" "$LIVE_DIR/aligned.apk"
  "$tools/apksigner" sign --ks "$LIVE_DIR/throwaway.p12" --ks-key-alias throwaway \
    --ks-pass env:ANDROID_KEYSTORE_PASSWORD --key-pass env:ANDROID_KEYSTORE_PASSWORD \
    --v4-signing-enabled false --out "$2" "$LIVE_DIR/aligned.apk"
}
sign "$(find "$LIVE_DIR/client" -name 'paapeos-android-[0-9]*-x86_64*.apk' -print -quit)" "$packages/this.apk"
# The release before it, as anybody downloads it, signed again with that key.
before=$(bash .github/scripts/newest-full-release.sh)
[ -n "$before" ] || live_die "there is no release to update from"
gh release download "$before" -R "$GITHUB_REPOSITORY" -p 'paapeos-android-[0-9]*-x86_64.apk' -D "$LIVE_DIR/before"
sign "$(find "$LIVE_DIR/before" -name '*.apk' -print -quit)" "$packages/before.apk"
said "the packages: $version, and $before before it"

# The server's own authority, and the certificate it gave it.
tls=$LIVE_DIR/tls
mkdir -p "$tls"
certificates() (
  cd "$tls"
  openssl req -x509 -newkey rsa:2048 -nodes -keyout ca.key -out ca.pem -days 30 -sha256 \
    -subj "/CN=Example home authority" -addext 'basicConstraints=critical,CA:true' -addext 'keyUsage=critical,keyCertSign,cRLSign'
  openssl req -newkey rsa:2048 -nodes -keyout server.key -out server.csr -subj "/CN=$name"
  printf '%s\n' "subjectAltName=DNS:$name" 'basicConstraints=critical,CA:false' \
    'keyUsage=critical,digitalSignature,keyEncipherment' 'extendedKeyUsage=serverAuth' > server.ext
  openssl x509 -req -in server.csr -CA ca.pem -CAkey ca.key -set_serial 4711 -days 20 -sha256 -extfile server.ext -out leaf.pem
  cat leaf.pem ca.pem > server.pem
  # The proxy reads it as another account.
  chmod 644 server.key
)
certificates 2> "$LIVE_DIR/log/openssl" || { cat "$LIVE_DIR/log/openssl"; live_die "openssl made no certificates"; }

export PAAPEOS_CONFIG=$LIVE_DIR/server.toml
cat > "$PAAPEOS_CONFIG" <<CONF
[server]
listen = "127.0.0.1:18751"
shell = true
public_url = "https://$name"
trusted_proxies = ["127.0.0.1"]
[auth]
mode = "token"
[people.ana]
role = "operator"
display = "Ana"
[people.bo]
role = "member"
display = "Bo"
[state]
path = "$LIVE_DIR/state.redb"
[[services]]
id = "certificates"
adapter = "certificate-files"
[services.options]
authority_file = "$tls/ca.pem"
[[services]]
id = "example"
adapter = "web"
name = "Example service"
url = "http://$name/service/"
CONF
"$paaped" > "$out/server.log" 2>&1 &
live_wait http://127.0.0.1:18751/healthz 60
for person in ana bo; do
  # As long as one that a person types.
  live_keep "$person" "$(openssl rand -hex 8)"
  "$paaped" password --user "$person" < "$LIVE_DIR/$person"
done

# The service a person opens from the shell: two pages of its own, to try the
# bar of the client and the system's Back in a service's screen.
mkdir -p "$LIVE_DIR/service"
cat > "$LIVE_DIR/service/index.html" <<'HTML'
<!doctype html>
<meta charset="utf-8">
<meta name="viewport" content="width=device-width, initial-scale=1">
<title>Example service</title>
<style>
body { font: 20px/1.4 system-ui, sans-serif; background: #fff; color: #111; padding: 1rem; }
a { display: inline-block; padding: .75rem 1rem; }
</style>
<h1>Example service</h1>
<p><a href="/service/second.html">Second page</a></p>
HTML
cat > "$LIVE_DIR/service/second.html" <<'HTML'
<!doctype html>
<meta charset="utf-8">
<meta name="viewport" content="width=device-width, initial-scale=1">
<title>Second page</title>
<style>
body { font: 20px/1.4 system-ui, sans-serif; background: #fff; color: #111; padding: 1rem; }
a { display: inline-block; padding: .75rem 1rem; }
</style>
<h1>Second page</h1>
<p><a href="/service/">Back to first</a></p>
HTML

# The proxy before the server, which holds the certificate, passes plain http on
# (docs/how-to/trust-the-house.md) and says who asked for what. It has ports of
# its own, since a runner may have something at 443 already.
cat > "$LIVE_DIR/Caddyfile" <<CADDY
{
	admin off
	auto_https off
}
https://$name:18443 {
	log
	tls /tls/server.pem /tls/server.key
	@between path /api/v1/version
	reverse_proxy @between 127.0.0.1:18752
	reverse_proxy 127.0.0.1:18751
}
http://$name:18080 {
	log
	handle_path /service/* {
		root * /srv
		file_server
	}
	handle {
		reverse_proxy 127.0.0.1:18751
	}
}
CADDY
python3 "$here/_phone.py" between 18752 18751 "$LIVE_DIR" > "$LIVE_DIR/log/between" 2>&1 &
docker run -d --name phone-proxy --network host -v "$LIVE_DIR/Caddyfile:/etc/caddy/Caddyfile:ro" -v "$tls:/tls:ro" -v "$LIVE_DIR/service:/srv:ro" \
  caddy:2.11.9@sha256:ba5419d52b77fc3e52d78418342ed27f009d9d36dbae790d12a5dfbbde1b4ab7 > /dev/null
sudo iptables -t nat -I OUTPUT -p tcp -d 127.0.0.1 --dport 443 -j REDIRECT --to-ports 18443
sudo iptables -t nat -I OUTPUT -p tcp -d 127.0.0.1 --dport 80 -j REDIRECT --to-ports 18080
live_until 60 "the server over https" \
  curl --fail --silent --cacert "$tls/ca.pem" --resolve "$name:443:127.0.0.1" "https://$name/healthz"
said "the server answers at https://$name"

# ------------------------------------------------------------------ the walk

# The launcher is there and packages can be installed.
booted() {
  [ "$(adb shell getprop sys.boot_completed | tr -d '\r')" = 1 ] &&
    adb shell pm path android && adb shell pidof com.google.android.apps.nexuslauncher
}
# Less than half of its processors are busy.
calm() {
  adb shell top -b -d 2 -n 2 -m 1 | awk '
    /%cpu/ { split($1, all, "%"); for (n = 2; n <= NF; n++) if ($n ~ /%idle/) { split($n, idle, "%"); left = idle[1] / all[1] } }
    END { exit !(left > 0.5) }'
}

# What reads its screen, for _phone.py.
eyes() (
  library=$sdk/platforms/android-36/android.jar
  mkdir -p "$LIVE_DIR/eyes"
  javac --release 11 -classpath "$library" -d "$LIVE_DIR/eyes" "$here/_Eyes.java"
  "$sdk/build-tools/36.0.0/d8" --min-api 28 --lib "$library" --output "$LIVE_DIR/eyes.jar" "$LIVE_DIR/eyes/Eyes.class"
)
eyes
telephone_is_ready() {
  live_until 300 "the telephone" booted
  said "the telephone started"
  # Its language, before anything is installed: the system starts over with it.
  live_until 60 "the telephone's account" adb root
  live_until 60 "the telephone's account" adb wait-for-device
  adb shell 'setprop sys.boot_completed 0; setprop persist.sys.locale pt-BR; setprop ctl.restart zygote'
  live_until 180 "the telephone in Portuguese" booted
  # A camera in the screen, as telephones have: the upper bar is as tall as it.
  # This one is as large to a page whatever the pixels are.
  adb shell cmd overlay enable com.android.internal.display.cutout.emulation.corner
  # The delay of touch and hold, which a person sets among the settings: where
  # a picture takes most of a second, the lift of a finger is read late, and a
  # touch on a button came to select its text.
  adb shell settings put secure long_press_timeout 3000
  adb push "$LIVE_DIR/eyes.jar" /data/local/tmp/eyes.jar
  # A telephone that was just started spends minutes on what nobody opens here.
  for application in apps.messaging googlequicksearchbox youtube apps.youtube.music apps.photos apps.maps apps.docs gm as as.oss; do
    adb shell pm disable-user --user 0 "com.google.android.$application" > /dev/null 2>&1 || true
  done
  # It goes on after two minutes in any case: slower, and still right.
  for _ in $(seq 30); do if calm; then break; fi; sleep 1; done
  said "the telephone is calm"
  said "it speaks $(adb shell getprop persist.sys.locale), Android $(adb shell getprop ro.build.version.release)," \
    "web view$(adb shell dumpsys package com.google.android.webview | sed -n 's/.*versionName=/ /p' | head -n 1)"
  adb logcat -b main,system,crash -v threadtime -v uid >> "$LIVE_DIR/log/logcat" 2>&1 &
}

export PHONE_OUT=$out PHONE_SERVER=$name PHONE_PACKAGES=$packages PHONE_SECRETS=$LIVE_DIR PHONE_PAAPED=$paaped
export PHONE_TEXTS=$root/locales/pt.toml PHONE_VERSION=$version PHONE_BEFORE=${before#v}
telephone_is_ready
# Once: what passes only when it is tried again is a fault to be explained.
python3 "$here/_phone.py" walk
said "walked"

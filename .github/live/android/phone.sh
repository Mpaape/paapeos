#!/usr/bin/env bash
# First look: the release package of a run of ci.yml, on a phone.
# test: none
# cache: android-release
. "$(dirname "$0")/../_lib/common.sh"
here=$PWD/.github/live/android
out=$PWD/live-artifacts
mkdir -p "$out"
run=${PHONE_RUN:-51752039594}
name=paapeos.example.org

began=$SECONDS
said() { echo "== $((SECONDS - began))s: $*"; }

sudo chmod 666 /dev/kvm
sdk=${ANDROID_HOME:-/usr/local/lib/android/sdk}
export ANDROID_HOME=$sdk
sdkmanager=$(find "$sdk/cmdline-tools" -type f -name sdkmanager -print -quit)
avdmanager=$(dirname "$sdkmanager")/avdmanager
image="system-images;${PHONE_ANDROID:-android-36};google_apis;x86_64"
said "installing $image"
"$sdkmanager" --sdk_root="$sdk" --install emulator platform-tools "$image" < <(yes) > "$LIVE_DIR/sdk.log" 2>&1 || { tail -n 40 "$LIVE_DIR/sdk.log"; live_die "sdk"; }
said "installed"
du -sh "$sdk/system-images" "$sdk/emulator"
which nginx caddy tesseract ffmpeg python3 node || true
python3 --version

export PATH=$sdk/platform-tools:$sdk/emulator:$PATH
export ANDROID_AVD_HOME=$LIVE_DIR/avd
mkdir -p "$ANDROID_AVD_HOME"
echo no | "$avdmanager" create avd --force -n phone -k "$image" > /dev/null
cat >> "$ANDROID_AVD_HOME/phone.avd/config.ini" <<CONF
hw.lcd.width=1080
hw.lcd.height=2340
hw.lcd.density=440
hw.keyboard=no
hw.mainKeys=no
hw.ramSize=4096
hw.cpu.ncore=4
disk.dataPartition.size=4096M
skin.name=1080x2340
CONF
echo "10.0.2.2 $name" | sudo tee -a /etc/hosts
emulator -avd phone -no-window -no-audio -no-boot-anim -no-snapshot -no-metrics -gpu swiftshader_indirect \
  -camera-back none -camera-front none -verbose > "$out/emulator.log" 2>&1 &
said "the phone starts"

mkdir -p "$LIVE_DIR/ci"
gh run download "$run" -R "$GITHUB_REPOSITORY" -n paapeos-android-release-throwaway-key -D "$LIVE_DIR/ci/apk"
gh run download "$run" -R "$GITHUB_REPOSITORY" -n paaped-x86_64-linux-musl -D "$LIVE_DIR/ci/server"
ls -lR "$LIVE_DIR/ci"
apk=$(ls "$LIVE_DIR"/ci/apk/paapeos-android-[0-9]*-x86_64.apk)
paaped=$LIVE_DIR/ci/server/paaped
chmod +x "$paaped"
"$paaped" --version

tls=$LIVE_DIR/tls
mkdir -p "$tls"
(
  cd "$tls"
  openssl req -x509 -newkey rsa:2048 -nodes -keyout ca.key -out ca.pem -days 30 -sha256 \
    -subj "/CN=Example home authority" -addext "basicConstraints=critical,CA:true" -addext "keyUsage=critical,keyCertSign,cRLSign"
  openssl req -newkey rsa:2048 -nodes -keyout server.key -out server.csr -subj "/CN=$name"
  printf 'subjectAltName=DNS:%s,IP:10.0.2.2\nbasicConstraints=critical,CA:false\nkeyUsage=critical,digitalSignature,keyEncipherment\nextendedKeyUsage=serverAuth\n' "$name" > ext
  openssl x509 -req -in server.csr -CA ca.pem -CAkey ca.key -set_serial 4711 -days 20 -sha256 -extfile ext -out leaf.pem
  cat leaf.pem ca.pem > server.pem
  chmod 644 server.key
) 2> "$LIVE_DIR/openssl.log" || { cat "$LIVE_DIR/openssl.log"; live_die "no certificates"; }

cat > "$LIVE_DIR/server.toml" <<CONF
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
id = "house-ca"
adapter = "certificate-files"
[services.options]
authority_file = "$tls/ca.pem"
CONF
RUST_LOG=info "$paaped" --config "$LIVE_DIR/server.toml" > "$out/server.log" 2>&1 &
live_wait http://127.0.0.1:18751/healthz 30
password=$(live_secret password)
password=${password:0:16}
printf '%s\n' "$password" | "$paaped" --config "$LIVE_DIR/server.toml" password --user ana

cat > "$LIVE_DIR/Caddyfile" <<CADDY
{
	admin off
	auto_https off
}
https://$name:18443 {
	tls /tls/server.pem /tls/server.key
	reverse_proxy 127.0.0.1:18751
	log {
		output file /log/access.json
	}
}
http://$name:18080 {
	reverse_proxy 127.0.0.1:18751
}
CADDY
docker run -d --name caddy --network host -v "$LIVE_DIR/Caddyfile:/etc/caddy/Caddyfile:ro" -v "$tls:/tls:ro" -v "$out:/log" \
  caddy:2.11.9@sha256:ba5419d52b77fc3e52d78418342ed27f009d9d36dbae790d12a5dfbbde1b4ab7
sudo ss -ltnp || true
sudo iptables -t nat -I OUTPUT -p tcp -d 127.0.0.1 --dport 443 -j REDIRECT --to-ports 18443
sudo iptables -t nat -I OUTPUT -p tcp -d 127.0.0.1 --dport 80 -j REDIRECT --to-ports 18080
live_until 60 "the server over https" curl --fail --silent --cacert "$tls/ca.pem" --resolve "$name:443:127.0.0.1" "https://$name/healthz"
said "the server answers over https"

adb wait-for-device
booted() { [ "$(adb shell getprop sys.boot_completed | tr -d '\r')" = 1 ] && adb shell pm path android && [ -n "$(adb shell pidof com.google.android.apps.nexuslauncher)" ]; }
live_until 300 "the phone" booted
said "the phone started"
adb root
sleep 2
adb wait-for-device
adb shell 'setprop sys.boot_completed 0; setprop persist.sys.locale pt-BR; setprop ctl.restart zygote'
live_until 120 "the phone in Portuguese" booted
said "the phone speaks Portuguese"
sleep 5
hash=$(openssl x509 -in "$tls/ca.pem" -noout -subject_hash_old)
adb shell mkdir -p /data/misc/user/0/cacerts-added
adb push "$tls/ca.pem" "/data/misc/user/0/cacerts-added/$hash.0"
adb shell "chown -R system:system /data/misc/user/0/cacerts-added; chmod 755 /data/misc/user/0/cacerts-added; chmod 644 /data/misc/user/0/cacerts-added/*; restorecon -R /data/misc/user/0/cacerts-added; ls -lZ /data/misc/user/0/cacerts-added"
adb shell "getprop persist.sys.locale; getprop ro.build.version.release; getprop ro.build.type; wm size; wm density; dumpsys package com.google.android.webview | grep versionName; dumpsys package com.android.chrome | grep versionName; settings get secure default_input_method"
adb shell ping -c 1 "$name" || true
adb shell dumpsys connectivity | grep -i dns | head -n 5 || true
resolvectl query "$name" || true

adb logcat -c || true
adb logcat -v threadtime > "$out/logcat.txt" 2>&1 &
export PHONE_APK=$apk PHONE_OUT=$out PHONE_SERVER=$name PHONE_PASSWORD=$password
end=0
python3 "$here/_phone.py" || end=$?
said "done"
exit "$end"

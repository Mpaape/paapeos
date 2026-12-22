#!/usr/bin/env bash
# The helper for security updates under a real systemd and apt (ADR 56): the
# agent is installed as a service with `--security-updates`, a server drains
# the machine and asks, and the one-shot must run as root, install what a
# security archive offers and nothing else, say how it ended and restart
# nothing. The archives are two directories of small packages made here.
# test: none
# cache: lint-check-parts
. "$(dirname "$0")/../_lib/common.sh"

cargo build --locked -p paaped -p paapeos-cli -p paapeos-agent
bin=target/debug
url=http://127.0.0.1:8080
data=/var/lib/paapeos-agent
unit=paapeos-agent-updates
item=packages:pool/machines/live
trap 'sudo journalctl --no-pager -u paapeos -u paapeos-agent -u "$unit.service" -u "$unit.path" | tail -n 200' ERR

# GitHub's runners leave it writable by everyone, which the installer refuses.
sudo chown root /usr/local/bin
sudo chmod 755 /usr/local/bin

# Two archives in place of the runner's: one of security updates, one not.
archives=/srv/paapeos-live
sudo install -d -o "$USER" "$archives/security" "$archives/ordinary"
make_package() { # <archive> <name> <version>
  local tree="$LIVE_DIR/$2-$3"
  mkdir -p "$tree/DEBIAN" "$tree/usr/share/$2"
  printf '%s\n' "$3" > "$tree/usr/share/$2/version"
  printf 'Package: %s\nVersion: %s\nArchitecture: all\nMaintainer: Live <live@example.org>\nDescription: made for a test\n' \
    "$2" "$3" > "$tree/DEBIAN/control"
  # What a package may ask for, and who installs it.
  printf '#!/bin/sh\nid -u > /usr/share/%s/uid\n[ %s = 1.0 ] || touch /run/reboot-required\n' "$2" "$3" \
    > "$tree/DEBIAN/postinst"
  chmod 755 "$tree/DEBIAN/postinst"
  dpkg-deb --root-owner-group --build "$tree" "$archives/$1/$2_$3_all.deb" > /dev/null
}
publish() { # <archive> <suite>
  (
    cd "$archives/$1"
    apt-ftparchive packages . > Packages
    apt-ftparchive -o "APT::FTPArchive::Release::Suite=$2" -o APT::FTPArchive::Release::Label=Live \
      release . > "$LIVE_DIR/Release"
    mv "$LIVE_DIR/Release" Release
  )
}
command -v apt-ftparchive > /dev/null || { sudo apt-get update; sudo apt-get install -y apt-utils; }
for name in live-fixed live-library live-other; do make_package ordinary "$name" 1.0; done
sudo dpkg -i "$archives"/ordinary/*_1.0_all.deb
sudo apt-mark auto live-library
make_package security live-fixed 1.1
make_package security live-library 1.1
make_package ordinary live-other 1.1
publish security live-security
publish ordinary live-updates
sudo mkdir -p /etc/apt/aside
sudo find /etc/apt/sources.list /etc/apt/sources.list.d -type f -exec mv -t /etc/apt/aside {} +
printf 'deb [trusted=yes] file:%s ./\n' "$archives/security" "$archives/ordinary" |
  sudo tee /etc/apt/sources.list > /dev/null
sudo apt-get update
# Newer than the lists say: the helper refreshes them itself.
make_package security live-fixed 1.2
publish security live-security

# A server with a pool that applies updates, and this machine in it. The
# night and the window are half a day away: only what is asked here happens.
sudo "$bin/paaped" install
live_wait "$url/healthz"
"$bin/paaped" token new --name live --role operator > "$LIVE_DIR/token"
operator=$(sed -n 3p "$LIVE_DIR/token" | tr -d ' ')
live_mask "$operator"
config=/etc/paapeos/config.toml
from=$(((10#$(date -u +%H) + 12) % 24))
{
  sudo cat "$config" | sed 's/^mode = "open"/mode = "token"/'
  printf '\n[pool]\nenabled = true\n\n'
  printf '[updates]\nenabled = true\napply = true\nhealth_minutes = 5\nsettle_seconds = 5\n\n'
  printf '[updates.nights]\nstart = "%02d:00"\nend = "%02d:00"\n\n' "$from" $(((from + 1) % 24))
  printf '[updates.window]\nstart = "%02d:00"\nhours = 1\n\n' "$from"
  sed -n '/^\[\[auth.tokens\]\]/,$p' "$LIVE_DIR/token"
} > "$LIVE_DIR/config"
sudo cp "$LIVE_DIR/config" "$config"
sudo "$bin/paaped" install
live_wait "$url/healthz"
cli() { "$bin/paapeos" --url "$url" --token "$operator" "$@"; }
PAAPEOS_ENROLMENT_TOKEN=$(cli pool enroll --note live | grep -o 'paapeos_enrol_[A-Za-z0-9_-]*' | head -n1)
live_mask "$PAAPEOS_ENROLMENT_TOKEN"
export PAAPEOS_ENROLMENT_TOKEN
sudo --preserve-env=PAAPEOS_ENROLMENT_TOKEN "$bin/paapeos-agent" install --url "$url" --name live --security-updates
unset PAAPEOS_ENROLMENT_TOKEN
[ "$(systemctl is-active "$unit.path")" = active ] || live_die "the path unit does not watch"
[ "$(systemctl show -p User --value paapeos-agent)" = paapeos-agent ] || live_die "the agent is not unprivileged"
sudo rm -f /run/reboot-required /run/reboot-required.pkgs

ended() { # <invocation before>: a new run of the one-shot is over
  [ "$(systemctl show -p InvocationID --value "$unit.service")" != "$1" ] &&
    case $(systemctl show -p ActiveState --value "$unit.service") in inactive | failed) ;; *) false ;; esac
}
version() { dpkg-query -W -f '${Version}' "$1"; }

# Only so many scans are taken in a minute.
offered() {
  sleep 9
  cli updates scan
  cli updates list --json | jq -e --arg item "$item" '.scan.items[] |
    select((.installed.item | tostring) == $item or .installed.item == $item) | .appliable'
}
live_until 90 "the machine's update" offered
boot=$(cat /proc/sys/kernel/random/boot_id)
agent=$(systemctl show -p MainPID --value paapeos-agent)
last=$(systemctl show -p InvocationID --value "$unit.service")
cli updates apply "$item" --yes
live_until 120 "the one-shot" ended "$last"
sudo journalctl --sync
sudo journalctl --no-pager -o json -u "$unit.service" | jq -c 'select(._TRANSPORT == "stdout")' > "$LIVE_DIR/said.json"
jq -r .MESSAGE "$LIVE_DIR/said.json"
[ "$(jq -r ._UID "$LIVE_DIR/said.json" | sort -u)" = 0 ] || live_die "it did not run as root"
[ "$(systemctl show -p Result --value "$unit.service")" = success ] || live_die "it failed"
last_run() { cli updates runs --item "$item" --json; }
over() { last_run | jq -e '(.runs? // .)[0].state | IN("succeeded", "failed", "skipped", "broken", "restored")'; }
live_until 120 "the end of the run" over
last_run | jq '(.runs? // .)[0]'
[ "$(last_run | jq -r '(.runs? // .)[0].state')" = succeeded ] || live_die "the run did not succeed"

[ "$(version live-fixed)" = 1.2 ] || live_die "the lists were not refreshed: live-fixed is $(version live-fixed)"
[ "$(version live-library)" = 1.1 ] || live_die "live-library was not updated"
[ "$(version live-other)" = 1.0 ] || live_die "it installed what is no security update"
[ "$(cat /usr/share/live-fixed/uid)" = 0 ] || live_die "the package was not installed as root"
apt-mark showauto live-library | grep -q live-library || live_die "an automatic package is now marked manual"
if apt-mark showauto live-fixed | grep -q live-fixed; then live_die "a wanted package is now marked automatic"; fi
last_run | jq -r '(.runs? // .)[0].detail' | grep -F "restart the machine" || live_die "the restart it needs is not said"
[ "$(cat /proc/sys/kernel/random/boot_id)" = "$boot" ] || live_die "the machine was restarted"
[ "$(systemctl show -p MainPID --value paapeos-agent)" = "$agent" ] || live_die "the agent was restarted"
cli pool machines --json | jq -e '(.machines? // .)[0] | .drain | not' || live_die "the machine is still drained"
[ "$(sudo stat -c '%U %a' "/var/lib/$unit" "/var/lib/$unit/result.json" | sort -u | tr '\n' ' ')" = "root 644 root 755 " ] ||
  live_die "others may write where root does"

# A task may ask too, with whatever it likes: nothing reads it.
last=$(systemctl show -p InvocationID --value "$unit.service")
sudo -u paapeos-agent ln -s /etc/shadow "$data/updates.request"
live_until 60 "the one-shot after a forged request" ended "$last"
sudo test -s /etc/shadow || live_die "the link was followed"
if sudo test -L "$data/updates.request"; then live_die "the request is still there"; fi
[ "$(version live-other)" = 1.0 ] || live_die "a forged request installed something else"

# Installing again keeps the choice, `off` ends it.
sudo "$bin/paapeos-agent" install
[ "$(systemctl is-active "$unit.path")" = active ] || live_die "installing again turned it off"
sudo "$bin/paapeos-agent" install --security-updates off
if systemctl cat "$unit.path" > /dev/null 2>&1; then live_die "off left the path unit"; fi
sudo "$bin/paapeos-agent" install --security-updates
sudo "$bin/paapeos-agent" uninstall --purge
for path in /etc/systemd/system/$unit.path /etc/systemd/system/$unit.service "/var/lib/$unit" "$data"; do
  if sudo test -e "$path"; then live_die "uninstall --purge left $path"; fi
done
sudo "$bin/paaped" uninstall --purge

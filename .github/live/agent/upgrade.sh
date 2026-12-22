#!/usr/bin/env bash
# The agent's upgrade helper under a real systemd (ADR 53): the agent is
# installed as a service with `--upgrades patch`, a request is written as its
# account, and the one-shot must run as root, refuse what it cannot verify,
# say which check failed and leave the agent as it was. An upgrade from one
# release to the next needs two releases that have this helper.
# test: none
# cache: lint-check-parts
. "$(dirname "$0")/../_lib/common.sh"

cargo build --locked -p paaped -p paapeos-cli -p paapeos-agent
bin=target/debug
url=http://127.0.0.1:8080 mirror=http://127.0.0.1:18099
data=/var/lib/paapeos-agent
unit=paapeos-agent-upgrade
trap 'sudo journalctl --no-pager -u paapeos -u paapeos-agent -u "$unit.service" -u "$unit.path" | tail -n 200' ERR

# GitHub's runners leave it writable by everyone, which the installer refuses.
sudo chown root /usr/local/bin
sudo chmod 755 /usr/local/bin

# A server with a pool, and this machine in it.
sudo "$bin/paaped" install
live_wait "$url/healthz"
"$bin/paaped" token new --name live --role operator > "$LIVE_DIR/token"
operator=$(sed -n 3p "$LIVE_DIR/token" | tr -d ' ')
live_mask "$operator"
config=/etc/paapeos/config.toml
{
  sudo cat "$config" | sed 's/^mode = "open"/mode = "token"/'
  printf '\n[pool]\nenabled = true\n\n'
  sed -n '/^\[\[auth.tokens\]\]/,$p' "$LIVE_DIR/token"
} > "$LIVE_DIR/config"
sudo cp "$LIVE_DIR/config" "$config"
sudo "$bin/paaped" install
live_wait "$url/healthz"
PAAPEOS_ENROLMENT_TOKEN=$("$bin/paapeos" --url "$url" --token "$operator" pool enroll --note live |
  grep -o 'paapeos_enrol_[A-Za-z0-9_-]*' | head -n1)
live_mask "$PAAPEOS_ENROLMENT_TOKEN"
export PAAPEOS_ENROLMENT_TOKEN
sudo --preserve-env=PAAPEOS_ENROLMENT_TOKEN "$bin/paapeos-agent" install --url "$url" \
  --upgrades patch --upgrades-from "$mirror"
unset PAAPEOS_ENROLMENT_TOKEN
connected() { sudo jq -e '.connected and .last_heartbeat_unix != null' "$data/status.json"; }
live_until 60 "the agent's first heartbeat" connected
[ "$(systemctl is-active "$unit.path")" = active ] || live_die "the path unit does not watch"
[ "$(systemctl show -p User --value paapeos-agent)" = paapeos-agent ] || live_die "the agent is not unprivileged"

# A mirror of the next patch, with a real signature: of another release.
installed=$(/usr/local/bin/paapeos-agent --version | cut -d' ' -f2)
next=${installed%.*}.$((${installed##*.} + 1))
beyond=$((${installed%%.*} + 1)).0.0
signed=crates/paapeos-provenance/src/fixtures
mkdir -p "$LIVE_DIR/mirror/v$next"
cp "$signed/SHA256SUMS-0.12.0.sigstore.json" "$LIVE_DIR/mirror/v$next/SHA256SUMS.sigstore.json"
cp "$signed/SHA256SUMS-0.12.0" "$LIVE_DIR/mirror/v$next/SHA256SUMS"
python3 -m http.server 18099 --bind 127.0.0.1 --directory "$LIVE_DIR/mirror" > "$LIVE_DIR/mirror.log" 2>&1 &
trap 'kill %1' EXIT
live_wait "$mirror/v$next/SHA256SUMS"

before=$(sha256sum /usr/local/bin/paapeos-agent)
pid=$(systemctl show -p MainPID --value paapeos-agent)

ended() { # <invocation before>: a new run of the one-shot is over
  [ "$(systemctl show -p InvocationID --value "$unit.service")" != "$1" ] &&
    case $(systemctl show -p ActiveState --value "$unit.service") in inactive | failed) ;; *) false ;; esac
}
refuses() { # <what it must say> <command that writes the request, as the agent's account...>
  local what=$1 last cursor
  shift
  last=$(systemctl show -p InvocationID --value "$unit.service")
  cursor=$(sudo journalctl -n 0 --show-cursor | sed -n 's/^-- cursor: //p')
  sudo -u paapeos-agent "$@"
  live_until 60 "the one-shot ($what)" ended "$last"
  sudo journalctl --sync
  sudo journalctl --no-pager -o json -u "$unit.service" --after-cursor "$cursor" |
    jq -c 'select(._TRANSPORT == "stdout")' > "$LIVE_DIR/said.json"
  jq -r .MESSAGE "$LIVE_DIR/said.json"
  jq -r .MESSAGE "$LIVE_DIR/said.json" | grep -F "$what" > /dev/null || live_die "it did not say: $what"
  [ "$(jq -r ._UID "$LIVE_DIR/said.json" | sort -u)" = 0 ] || live_die "it did not run as root"
  [ "$(systemctl show -p ExecMainStatus --value "$unit.service")" = 4 ] || live_die "it did not end as refused"
  if sudo test -e "$data/upgrade.request" || sudo test -L "$data/upgrade.request"; then
    live_die "the request is still there"
  fi
  [ "$(sha256sum /usr/local/bin/paapeos-agent)" = "$before" ] || live_die "the program changed"
  [ "$(systemctl show -p MainPID --value paapeos-agent)" = "$pid" ] || live_die "the agent was restarted"
}
request() { refuses "$1" sh -c "printf %s '$2' > $data/new && mv $data/new $data/upgrade.request"; }

request "signed by https://github.com/Mpaape/paapeos/.github/workflows/release.yml@refs/tags/v0.12.0, not by" "$next"
sed -i '1s/^./x/' "$LIVE_DIR/mirror/v$next/SHA256SUMS"
request "the file is not the one that was signed" "$next"
request "further from the installed $installed" "$beyond"
request "is not a release newer" 0.1.0
request "the request is not a version" '1.0.0 --within any'
refuses "the request is a link" ln -s /etc/shadow "$data/upgrade.request"
sudo test -s /etc/shadow || live_die "the link was followed"
[ "$(sudo stat -c '%U %a' "/var/lib/$unit")" = "root 700" ] || live_die "others may enter the helper's directory"

# The agent still works; installing again keeps the choice, `off` ends it.
live_until 30 "the agent after the refusals" connected
sudo "$bin/paapeos-agent" install
[ "$(systemctl is-active "$unit.path")" = active ] || live_die "installing again turned upgrades off"
sudo "$bin/paapeos-agent" install --upgrades off
if systemctl cat "$unit.path" > /dev/null 2>&1; then live_die "off left the path unit"; fi
sudo "$bin/paapeos-agent" install --upgrades minor
sudo "$bin/paapeos-agent" uninstall --purge
for path in /etc/systemd/system/$unit.path /etc/systemd/system/$unit.service "/var/lib/$unit" "$data"; do
  if sudo test -e "$path"; then live_die "uninstall --purge left $path"; fi
done
sudo "$bin/paaped" uninstall --purge

#!/bin/sh
# Runs as root on a clean Debian or Ubuntu: installs the packages of /debs
# for the architecture $1 and checks what a person would use. No systemd runs
# in a container, so the units are verified, not started.
set -eu
export DEBIAN_FRONTEND=noninteractive
apt-get update -qq
apt-get install -y -qq systemd >/dev/null
apt-get install -y -qq /debs/paapeos_*_"$1".deb /debs/paapeos-server_*_"$1".deb /debs/paapeos-agent_*_"$1".deb >/dev/null
# The generated token is root-only, random, and loaded like systemd does in
# this container without a service manager.
test "$(stat -c %U:%a /etc/paapeos/operator.token)" = root:600
grep -Eq '^[0-9a-f]{64}$' /etc/paapeos/operator.token
token_sum=$(sha256sum /etc/paapeos/operator.token)
install -d -m 0700 /run/credentials/paapeos.service
install -m 0600 /etc/paapeos/operator.token /run/credentials/paapeos.service/operator.token
paapeos --version
paapeos-agent --version
paaped --check
systemd-analyze verify /usr/lib/systemd/system/paapeos.service /usr/lib/systemd/system/paapeos-agent.service
test "$(systemctl is-enabled paapeos)" = enabled
test "$(systemctl is-enabled paapeos-agent || true)" = disabled
test "$(stat -c %U:%a /var/lib/paapeos-agent)" = paapeos-agent:700
for package in paapeos paapeos-server paapeos-agent; do dpkg --verify "$package"; done
dpkg-deb -c /debs/paapeos_*_"$1".deb | grep man1/paapeos-status.1.gz >/dev/null
# The server answers the command, with the configuration of the package.
sed 's#/var/lib/paapeos/#/tmp/#' /etc/paapeos/config.toml > /tmp/config.toml
paaped --config /tmp/config.toml >/tmp/paaped.log 2>&1 &
server=$!
tries=0
until paapeos --url http://127.0.0.1:8080 ping; do
  tries=$((tries + 1))
  [ "$tries" -lt 20 ] || { cat /tmp/paaped.log; exit 1; }
  sleep 0.5
done
paapeos --url http://127.0.0.1:8080 version
paapeos --url http://127.0.0.1:8080 --token-file /etc/paapeos/operator.token status
kill "$server"
# An edited configuration survives a reinstall; removing leaves it, purging does not.
echo "# mine" >> /etc/paapeos/config.toml
apt-get install -y -qq --reinstall /debs/paapeos-server_*_"$1".deb >/dev/null
grep -q "# mine" /etc/paapeos/config.toml
test "$token_sum" = "$(sha256sum /etc/paapeos/operator.token)"
apt-get purge -y -qq paapeos paapeos-server paapeos-agent >/dev/null
test ! -e /etc/paapeos/config.toml
test ! -e /var/lib/paapeos-agent
echo "ok: $(. /etc/os-release && echo "$PRETTY_NAME")"

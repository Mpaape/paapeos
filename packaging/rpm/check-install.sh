#!/bin/sh
# Runs as root on a clean Fedora or Enterprise Linux: installs the packages
# of /rpms for the architecture $1 (x86_64 or aarch64) and checks what a
# person would use. No systemd runs in a container, so the units are
# verified, not started.
set -eu
dnf install -y -q /rpms/paapeos-*"$1".rpm >/dev/null
paapeos --version
paapeos-agent --version
paaped --check
systemd-analyze verify /usr/lib/systemd/system/paapeos.service /usr/lib/systemd/system/paapeos-agent.service
test "$(systemctl is-enabled paapeos)" = enabled
test "$(systemctl is-enabled paapeos-agent || true)" = disabled
test "$(stat -c %U:%a /var/lib/paapeos-agent)" = paapeos-agent:700
for package in paapeos paapeos-server paapeos-agent; do rpm -V "$package"; done
rpm -ql paapeos | grep -q man1/paapeos-status.1.gz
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
kill "$server"
# An edited configuration survives a reinstall; removing keeps it aside.
echo "# mine" >> /etc/paapeos/config.toml
dnf reinstall -y -q /rpms/paapeos-server-*"$1".rpm >/dev/null
grep -q "# mine" /etc/paapeos/config.toml
dnf remove -y -q paapeos paapeos-server paapeos-agent >/dev/null
test ! -e /usr/bin/paapeos-agent
test ! -e /var/lib/paapeos-agent
grep -q "# mine" /etc/paapeos/config.toml.rpmsave
echo "ok: $(. /etc/os-release && echo "$PRETTY_NAME")"

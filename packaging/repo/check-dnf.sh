#!/bin/sh
# Runs as root on a clean Fedora or Enterprise Linux, for test.sh: /repo holds
# the files a person fetches from URL/good, where URL is $1.
set -eu
url=$1
repo=/etc/yum.repos.d/paapeos.repo
install -m 644 /repo/paapeos.repo "$repo"
dnf install -y -q paapeos
paapeos --version
rpm -q paapeos
# The server and the agent are offered too.
dnf list paapeos-server paapeos-agent
dnf remove -y -q paapeos

for bad in index signature; do
  sed "s#$url/[a-z]*/#$url/$bad/#" /repo/paapeos.repo > "$repo"
  dnf clean all > /dev/null
  if dnf --repo=paapeos install -y paapeos > /tmp/log 2>&1; then
    cat /tmp/log
    echo "a changed $bad was accepted" >&2
    exit 1
  fi
  cat /tmp/log
  # Refused for what was changed, not for a server that did not answer.
  grep -Eiq 'checksum|mismatch|bad (pgp |gpg )?signature|signature' /tmp/log
  ! rpm -q paapeos > /dev/null
done
echo "ok: $(. /etc/os-release && echo "$PRETTY_NAME")"

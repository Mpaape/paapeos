#!/bin/sh
# Runs as root on a clean Debian or Ubuntu, for test.sh: /repo holds the files
# a person fetches from URL/good, where URL is $1.
set -eu
export DEBIAN_FRONTEND=noninteractive
url=$1
list=/etc/apt/sources.list.d/paapeos.sources
install -D -m 644 /repo/paapeos.asc /etc/apt/keyrings/paapeos.asc
install -m 644 /repo/paapeos.sources "$list"
apt-get update -qq
apt-get install -y -qq paapeos > /dev/null
paapeos --version
apt-cache policy paapeos | grep -q "$url/good/apt"
# The server and the agent are offered too.
apt-get install -y -qq --simulate paapeos-server paapeos-agent > /dev/null
apt-get purge -y -qq paapeos > /dev/null

# Only this repository from here on, with nothing of it kept.
mkdir /tmp/only
only="-o Dir::Etc::sourcelist=/dev/null -o Dir::Etc::sourceparts=/tmp/only -o APT::Update::Error-Mode=any"
for bad in index signature; do
  sed "s#$url/good/#$url/$bad/#" "$list" > /tmp/only/paapeos.sources
  rm -rf /var/lib/apt/lists/*
  # shellcheck disable=SC2086
  if apt-get $only update > /tmp/log 2>&1; then
    cat /tmp/log
    echo "a changed $bad was accepted" >&2
    exit 1
  fi
  grep -E '^(E|W|Err):|^  ' /tmp/log
  # Refused for what was changed, not for a server that did not answer.
  case $bad in
    index) why='unexpected size|hash sum mismatch' ;;
    # gpgv says the first, the sqv of newer systems the second.
    signature) why='BADSIG|manipulated' ;;
  esac
  grep -Eq "$why" /tmp/log
  # shellcheck disable=SC2086
  if apt-get $only install -y -qq paapeos > /dev/null 2>&1; then
    echo "installed from a changed $bad" >&2
    exit 1
  fi
done
echo "ok: $(. /etc/os-release && echo "$PRETTY_NAME")"

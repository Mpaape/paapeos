#!/usr/bin/env bash
# Installs packages on a hosted runner, and gives up on a mirror that stopped
# answering instead of waiting for it: one held a pull request for twelve
# minutes. usage: apt-install.sh <package>...
set -euo pipefail
options=(-o Acquire::Retries=3 -o Acquire::http::Timeout=20 -o Acquire::https::Timeout=20 -o DPkg::Lock::Timeout=60)
for try in 1 2 3; do
  if sudo timeout 90 apt-get "${options[@]}" -qq update &&
    sudo timeout 240 apt-get "${options[@]}" -qq install -y --no-install-recommends "$@"; then
    exit 0
  fi
  echo "::warning::apt did not finish, try $try of 3"
  sudo dpkg --configure -a || true
done
exit 1

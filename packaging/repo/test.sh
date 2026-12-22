#!/bin/bash
# usage: test.sh PACKAGES
# The repositories of PACKAGES, signed with a key made for this run, laid out
# as the pages publish them, served on this machine and installed from with
# apt and dnf, in a container of each system the packages are for. An index
# changed after signing, and a changed signed file, are refused.
set -euo pipefail
packages=$(realpath "$1")
here=$(realpath "$(dirname "$0")")
work=$(mktemp -d)
server=""
trap '[ -z "$server" ] || kill "$server"; rm -rf "$work"' EXIT
url=http://127.0.0.1:${PORT:-8765}

export GNUPGHOME=$work/gnupg
mkdir -m 700 "$GNUPGHOME"
gpg --batch --quiet --pinentry-mode loopback --passphrase '' \
  --quick-generate-key 'paapeOS test <test@example.org>' rsa4096 sign never
key=$(gpg --batch --armor --export-secret-keys)
gpgconf --kill all
unset GNUPGHOME

PAAPEOS_REPO_SIGNING_KEY=$key "$here/build.sh" "$packages" "$url/good" "$work/metadata.tar.gz"
www=$work/www
"$here/lay.sh" "$work/metadata.tar.gz" "$packages" "$www/good"

# change FILE EXPRESSION: rewritten in place, compressed again if it was.
change() {
  case "$1" in
    *.gz) gzip -dc "$1" | sed "$2" | gzip -9n > "$work/changed" ;;
    *) sed "$2" "$1" > "$work/changed" ;;
  esac
  ! cmp -s "$work/changed" "$1" || { echo "nothing to change in $1" >&2; exit 1; }
  cp "$work/changed" "$1"
}
cp -r "$www/good" "$www/index"
cp -r "$www/good" "$www/signature"
for index in "$www"/index/apt/dists/stable/main/binary-*/Packages{,.gz}; do
  change "$index" 's/^Priority: optional/Priority: extra/'
done
for index in "$www"/index/dnf/*/repodata/*primary.xml.gz; do
  change "$index" 's/<summary>/<summary>changed /'
done
for signed in "$www"/signature/apt/dists/stable/{InRelease,Release}; do
  change "$signed" 's/^Label: paapeOS/Label: changed/'
done
for signed in "$www"/signature/dnf/*/repodata/repomd.xml; do
  change "$signed" 's#<revision>[0-9]*</revision>#<revision>1</revision>#'
done

python3 -m http.server "${url##*:}" --bind 127.0.0.1 --directory "$www" > "$work/http.log" 2>&1 &
server=$!
curl --fail --silent --retry 20 --retry-delay 1 --retry-connrefused "$url/good/paapeos.asc" > /dev/null

# check SCRIPT IMAGE
check() {
  echo "== $2"
  docker run --rm --network host -v "$www/good:/repo:ro" -v "$here/$1:/check.sh:ro" \
    "$2" sh /check.sh "$url"
}
for image in debian:12 debian:13 ubuntu:24.04; do check check-apt.sh "$image"; done
for image in fedora:41 rockylinux:9; do check check-dnf.sh "$image"; done

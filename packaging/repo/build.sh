#!/bin/bash
# The metadata of the APT and DNF repositories of one release: indexes of its
# packages, signed, the public key, and the source files a person installs.
# The packages themselves are not in it: lay.sh puts them beside.
# Needs apt-ftparchive (apt-utils), createrepo_c (createrepo-c) and gpg.
#
# usage: PAAPEOS_REPO_SIGNING_KEY=<key> build.sh PACKAGES URL ARCHIVE
#   PACKAGES  directory with the .deb and .rpm files of the release
#   URL       where the repositories will be served
#   ARCHIVE   the .tar.gz to write
# The key is an armored OpenPGP secret key without a passphrase.
set -euo pipefail
[ $# = 3 ] || { sed -n '7,11s/^# \{0,1\}//p' "$0" >&2; exit 2; }
: "${PAAPEOS_REPO_SIGNING_KEY:?the armored secret key that signs the repositories}"
packages=$(realpath "$1") url=${2%/} archive=$(realpath -m "$3")
here=$(realpath "$(dirname "$0")")
export SOURCE_DATE_EPOCH=${SOURCE_DATE_EPOCH:-$(git -C "$here" log -1 --format=%ct)}
work=$(mktemp -d)
# A keyring of this run only, gone with it.
export GNUPGHOME=$work/gnupg
mkdir -m 700 "$GNUPGHOME"
trap 'gpgconf --kill all 2>/dev/null || true; rm -rf "$work"' EXIT
gpg --batch --quiet --import <<< "$PAAPEOS_REPO_SIGNING_KEY"
[ "$(gpg --batch --list-secret-keys --with-colons | grep -c '^sec:')" = 1 ] ||
  { echo "PAAPEOS_REPO_SIGNING_KEY must hold one secret key" >&2; exit 1; }
tree=$work/tree

mkdir -p "$tree/apt/pool"
cp "$packages"/*.deb "$tree/apt/pool/"
cd "$tree/apt"
for arch in amd64 arm64; do
  index=dists/stable/main/binary-$arch/Packages
  mkdir -p "$(dirname "$index")"
  apt-ftparchive --arch "$arch" packages pool > "$index"
  grep -q '^Package: ' "$index" || { echo "no package for $arch" >&2; exit 1; }
  gzip -9nk "$index"
done
# Written outside dists first: it sums the files it finds there.
apt-ftparchive \
  -o APT::FTPArchive::Release::Origin=paapeOS \
  -o APT::FTPArchive::Release::Label=paapeOS \
  -o APT::FTPArchive::Release::Suite=stable \
  -o APT::FTPArchive::Release::Codename=stable \
  -o APT::FTPArchive::Release::Components=main \
  -o 'APT::FTPArchive::Release::Architectures=amd64 arm64' \
  release dists/stable > "$work/Release"
mv "$work/Release" dists/stable/Release
gpg --batch --clearsign -o dists/stable/InRelease dists/stable/Release
gpg --batch --armor --detach-sign -o dists/stable/Release.gpg dists/stable/Release

for arch in x86_64 aarch64; do
  mkdir -p "$tree/dnf/$arch"
  cp "$packages"/*."$arch".rpm "$tree/dnf/$arch/"
  # gzip, which every dnf these packages are for can read.
  createrepo_c --quiet --no-database --general-compress-type=gz \
    --revision "$SOURCE_DATE_EPOCH" --set-timestamp-to-revision "$tree/dnf/$arch"
  gpg --batch --armor --detach-sign -o "$tree/dnf/$arch/repodata/repomd.xml.asc" \
    "$tree/dnf/$arch/repodata/repomd.xml"
done

gpg --batch --armor --export > "$tree/paapeos.asc"
for file in paapeos.sources paapeos.repo; do
  sed "s#@URL@#$url#g" "$here/$file" > "$tree/$file"
done
find "$tree" \( -name '*.deb' -o -name '*.rpm' \) -delete
tar -C "$tree" --sort=name --mtime="@$SOURCE_DATE_EPOCH" --owner=0 --group=0 --numeric-owner \
  -cf - apt dnf paapeos.asc paapeos.sources paapeos.repo | gzip -9n > "$archive"

#!/bin/bash
# Packs binaries that are already built into the three Debian packages:
#   paapeos         the command and the terminal interface
#   paapeos-server  the server, as a systemd service
#   paapeos-agent   the machine agent, as a systemd service
# Needs only dpkg-deb, from Debian itself.
#
# usage: build.sh VERSION ARCH BINARIES RUNNABLE OUT
#   ARCH      amd64 or arm64
#   BINARIES  directory with paaped, paapeos and paapeos-agent for ARCH
#   RUNNABLE  the same three for the machine this runs on: they write the
#             manual pages and the completions (the same for every ARCH)
#   OUT       where the .deb files go
set -euo pipefail
[ $# = 5 ] || { sed -n '8,14s/^# \{0,1\}//p' "$0" >&2; exit 2; }
version=${1/-/\~} # 1.0.0-rc.1 sorts before 1.0.0 as 1.0.0~rc.1
arch=$2 bin=$(realpath "$3") run=$(realpath "$4")
mkdir -p "$5"
out=$(realpath "$5")
root=$(realpath "$(dirname "$0")/../..")
here=$root/packaging/debian
work=$(mktemp -d)
trap 'rm -rf "$work"' EXIT
export SOURCE_DATE_EPOCH=${SOURCE_DATE_EPOCH:-$(git -C "$root" log -1 --format=%ct)}

# start PACKAGE BINARY: the files every package has.
start() {
  dir=$work/$1
  install -D -m 755 "$bin/$2" "$dir/usr/bin/$2"
  install -d "$dir/usr/share/man/man1" "$dir/DEBIAN"
  "$run/$2" man "$dir/usr/share/man/man1"
  gzip -9n "$dir"/usr/share/man/man1/*.1
  install -D -m 644 "$here/copyright" "$dir/usr/share/doc/$1/copyright"
}

# unit SOURCE NAME: a unit of deploy/, with the path packages install to.
unit() {
  install -d "$dir/usr/lib/systemd/system"
  sed -e '/^\[Unit\]/,$!d' -e 's#/usr/local/bin/#/usr/bin/#g' "$1" \
    > "$dir/usr/lib/systemd/system/$2"
}

# finish PACKAGE DEPENDS SUMMARY DESCRIPTION
finish() {
  local script
  for script in postinst prerm postrm; do
    if [ -f "$here/$1/$script" ]; then install -m 755 "$here/$1/$script" "$dir/DEBIAN/"; fi
  done
  {
    echo "Package: $1"
    echo "Version: $version"
    echo "Architecture: $arch"
    echo "Maintainer: paapeOS contributors <noreply@github.com>"
    echo "Installed-Size: $(du -sk --exclude=DEBIAN "$dir" | cut -f1)"
    if [ -n "$2" ]; then echo "Depends: $2"; fi
    echo "Section: admin"
    echo "Priority: optional"
    echo "Homepage: https://github.com/Mpaape/paapeos"
    echo "Description: $3"
    fold -s -w 76 <<< "$4" | sed 's/^/ /; s/ *$//'
  } > "$dir/DEBIAN/control"
  (cd "$dir" && find . -type f -not -path './DEBIAN/*' -printf '%P\0' | sort -z | xargs -0 md5sum) > "$dir/DEBIAN/md5sums"
  chmod -R u=rwX,go=rX "$dir"
  dpkg-deb --root-owner-group -Zxz --build "$dir" "$out/$1_${version}_$arch.deb"
}

start paapeos paapeos
install -d "$dir/usr/share/bash-completion/completions" \
  "$dir/usr/share/zsh/vendor-completions" "$dir/usr/share/fish/vendor_completions.d"
"$run/paapeos" completions bash > "$dir/usr/share/bash-completion/completions/paapeos"
"$run/paapeos" completions zsh > "$dir/usr/share/zsh/vendor-completions/_paapeos"
"$run/paapeos" completions fish > "$dir/usr/share/fish/vendor_completions.d/paapeos.fish"
finish paapeos "" "command line and terminal interface of paapeOS" \
  "See and operate a home lab from a terminal: the paapeos command, its interactive interface (paapeos tui), manual pages and shell completions. It talks to a paapeOS server, on this machine or another."

start paapeos-server paaped
install -D -m 644 "$here/paapeos-server/config.toml" "$dir/etc/paapeos/config.toml"
install -m 644 "$root/config.example.toml" "$dir/usr/share/doc/paapeos-server/"
echo /etc/paapeos/config.toml > "$dir/DEBIAN/conffiles"
unit "$root/deploy/systemd/paapeos.service" paapeos.service
# Root reads the token; systemd gives only the service its credential copy.
sed -i '/^DynamicUser=yes$/a LoadCredential=operator.token:/etc/paapeos/operator.token' \
  "$dir/usr/lib/systemd/system/paapeos.service"
finish paapeos-server "init-system-helpers" "paapeOS server" \
  "The server of paapeOS: the web interface, the JSON API and the MCP tools, as a systemd service. Once installed it listens only on this machine, until /etc/paapeos/config.toml says otherwise."

start paapeos-agent paapeos-agent
unit "$root/deploy/agent/paapeos-agent.service" paapeos-agent.service
finish paapeos-agent "adduser, init-system-helpers" "paapeOS machine agent" \
  "Joins this machine to the pool of a paapeOS server, reports its capacity and load, and runs the tasks the scheduler places on it, as a user without privileges. It starts only once the machine has joined."

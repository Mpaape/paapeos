#!/bin/bash
# Packs binaries that are already built into three RPM packages, the same
# three as the Debian ones and from the same static binaries:
#   paapeos         the command and the terminal interface
#   paapeos-server  the server, as a systemd service
#   paapeos-agent   the machine agent, as a systemd service
# Needs only rpmbuild (the `rpm` package of Debian and Ubuntu has it).
#
# usage: build.sh VERSION ARCH BINARIES RUNNABLE OUT
#   ARCH      amd64 or arm64 (written x86_64 and aarch64 in the packages)
#   BINARIES  directory with paaped, paapeos and paapeos-agent for ARCH
#   RUNNABLE  the same three for the machine this runs on: they write the
#             manual pages and the completions (the same for every ARCH)
#   OUT       where the .rpm files go
set -euo pipefail
[ $# = 5 ] || { sed -n '9,15s/^# \{0,1\}//p' "$0" >&2; exit 2; }
# 1.0.0-rc.1 sorts before 1.0.0 as 1.0.0~rc.1; RPM refuses '-' in a version.
version=${1/-/\~}
case $2 in
  amd64) arch=x86_64 ;;
  arm64) arch=aarch64 ;;
  *) echo "unknown architecture $2" >&2; exit 2 ;;
esac
bin=$(realpath "$3") run=$(realpath "$4")
mkdir -p "$5"
out=$(realpath "$5")
root=$(realpath "$(dirname "$0")/../..")
here=$root/packaging/rpm
work=$(mktemp -d)
trap '[ -n "${KEEP_WORK:-}" ] || rm -rf "$work"' EXIT
export SOURCE_DATE_EPOCH=${SOURCE_DATE_EPOCH:-$(git -C "$root" log -1 --format=%ct)}

# What the packages hold, laid out as installed.
files=$work/files
mkdir -p "$files"
for name in paapeos paaped paapeos-agent; do
  install -D -m 755 "$bin/$name" "$files/usr/bin/$name"
  install -d "$files/man/$name"
  "$run/$name" man "$files/man/$name"
  gzip -9n "$files/man/$name"/*.1
done
install -d "$files/usr/share/bash-completion/completions" \
  "$files/usr/share/zsh/site-functions" "$files/usr/share/fish/vendor_completions.d"
"$run/paapeos" completions bash > "$files/usr/share/bash-completion/completions/paapeos"
"$run/paapeos" completions zsh > "$files/usr/share/zsh/site-functions/_paapeos"
"$run/paapeos" completions fish > "$files/usr/share/fish/vendor_completions.d/paapeos.fish"
install -D -m 644 "$root/packaging/debian/paapeos-server/config.toml" "$files/etc/paapeos/config.toml"
install -D -m 644 "$root/config.example.toml" "$files/usr/share/doc/paapeos-server/config.example.toml"
for unit in systemd/paapeos.service agent/paapeos-agent.service; do
  sed -e '/^\[Unit\]/,$!d' -e 's#/usr/local/bin/#/usr/bin/#g' "$root/deploy/$unit" \
    > "$work/$(basename "$unit")"
  if [ "$unit" = systemd/paapeos.service ]; then
    # Root reads the token; systemd gives only the service its credential copy.
    sed -i '/^DynamicUser=yes$/a LoadCredential=operator.token:/etc/paapeos/operator.token' \
      "$work/paapeos.service"
  fi
  install -D -m 644 "$work/$(basename "$unit")" "$files/usr/lib/systemd/system/$(basename "$unit")"
done
install -D -m 644 "$root/LICENSE" "$files/usr/share/licenses/paapeos/LICENSE"

# The manual pages of each package, as %files lines.
pages() { (cd "$files/man/$1" && ls) | sed "s#^#%{_mandir}/man1/#"; }

sed -e "s/@VERSION@/$version/" "$here/paapeos.spec" > "$work/paapeos.spec"
{
  echo "%files -n paapeos"
  echo "%license /usr/share/licenses/paapeos/LICENSE"
  echo "/usr/bin/paapeos"
  echo "/usr/share/bash-completion/completions/paapeos"
  echo "/usr/share/zsh/site-functions/_paapeos"
  echo "/usr/share/fish/vendor_completions.d/paapeos.fish"
  pages paapeos
  echo
  echo "%files -n paapeos-server"
  echo "/usr/bin/paaped"
  echo "%dir /etc/paapeos"
  echo "%config(noreplace) /etc/paapeos/config.toml"
  echo "%doc /usr/share/doc/paapeos-server/config.example.toml"
  echo "/usr/lib/systemd/system/paapeos.service"
  pages paaped
  echo
  echo "%files -n paapeos-agent"
  echo "/usr/bin/paapeos-agent"
  echo "/usr/lib/systemd/system/paapeos-agent.service"
  pages paapeos-agent
} >> "$work/paapeos.spec"

rpmbuild -bb "$work/paapeos.spec" \
  --target "$arch" \
  --define "_topdir $work/top" \
  --define "_rpmdir $out" \
  --define "_build_name_fmt %%{NAME}-%%{VERSION}-%%{RELEASE}.%%{ARCH}.rpm" \
  --define "payload $files" \
  --define "_buildhost reproducible" \
  --define "use_source_date_epoch_as_buildtime 1" \
  --define "clamp_mtime_to_source_date_epoch 1" \
  --define "__strip /bin/true" \
  --define "_binary_payload w9.xzdio" \
  --quiet

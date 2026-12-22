#!/bin/sh
# Installs the paapeOS agent as a service of this machine (Linux or macOS),
# or in the terminal app Termux of an Android phone, or removes it and
# everything it made. A paapeOS server serves this file at /install, with
# the block below filled in from a release whose signature it checked; the
# enrolment page gives the line that checks this file and runs it. What it
# does and why: docs/adr/0043-installers.md.
#
#   sh install.sh --url https://paapeos.example.org [paapeos-agent install options]
#   sh install.sh --uninstall
#
# The enrolment token comes from the environment (PAAPEOS_ENROLMENT_TOKEN),
# never from an argument. Everything after the download is done by
# paapeos-agent itself.
set -eu

# --- release: written by the server ---
release_version=''
release_source=''
release_sums=''
# --- end of release ---

say() { printf 'paapeos-install: %s\n' "$*" >&2; }
fail() {
	say "$*"
	exit 1
}

action=install
dry_run=''
for arg in "$@"; do
	case $arg in
	--dry-run) dry_run=--dry-run ;;
	esac
done

# Android says it is Linux to uname -s. There the agent is Termux's own,
# without root: sudo is not asked for.
android=''
if [ "$(uname -o 2>/dev/null)" = Android ]; then
	android=yes
	[ -n "${PREFIX:-}" ] || fail "on Android this works only in a Termux session (PREFIX is not set); nothing was changed"
fi

# Root, through sudo when needed; the token goes through the environment.
if [ -z "$android" ] && [ "$(id -u)" != 0 ] && [ -z "$dry_run" ]; then
	command -v sudo >/dev/null 2>&1 || fail "run this as root: sudo is not here"
	exec sudo --preserve-env=PAAPEOS_ENROLMENT_TOKEN sh "$0" "$@"
fi

url=''
while [ $# -gt 0 ]; do
	case $1 in
	--url)
		[ $# -ge 2 ] || fail "--url needs the server's address"
		url=$2
		shift 2
		;;
	--url=*)
		url=${1#--url=}
		shift
		;;
	--uninstall)
		action=uninstall
		shift
		;;
	--dry-run) shift ;;
	-h | --help)
		sed -n '2,14p' "$0" | sed 's/^# \{0,1\}//'
		exit 0
		;;
	--)
		shift
		break
		;;
	*) break ;; # the rest goes to paapeos-agent install
	esac
done

if [ -z "$release_version" ] || [ -z "$release_source" ] || [ -z "$release_sums" ]; then
	fail "this copy names no release: download it from a paapeOS server (its /install)"
fi

case $(uname -s) in
Linux) system=unknown-linux-musl ;;
Darwin) system=apple-darwin ;;
*) fail "this script knows Linux, macOS and Android, not $(uname -s); nothing was changed" ;;
esac
[ -z "$android" ] || system=linux-android
machine=$(uname -m)
# A shell translated by Rosetta says x86_64 on Apple silicon.
if [ "$system" = apple-darwin ] && [ "$(sysctl -n sysctl.proc_translated 2>/dev/null || echo 0)" = 1 ]; then
	machine=arm64
fi
case $machine in
x86_64 | amd64) arch=x86_64 ;;
aarch64 | arm64) arch=aarch64 ;;
*) fail "no paapeos-agent is built for $machine; nothing was changed" ;;
esac
name=paapeos-agent-$release_version-$arch-$system
archive=$name.tar.gz

expected=$(printf '%s\n' "$release_sums" | awk -v want="$archive" '$2 == want { print $1 }')
[ -n "$expected" ] || fail "release $release_version has no $archive; nothing was changed"

# Downloads only over HTTPS, unless the server was given a plain HTTP mirror.
# curl's --proto holds for every redirect too. wget (BusyBox's on a small
# system) cannot be told so; whatever it fetches still has to match the
# checksum below before anything runs.
case $release_source in
https://*) curl_proto="=https" ;;
http://*) curl_proto="=http,https" ;;
*) fail "the release source $release_source is not an http or https address; nothing was changed" ;;
esac
fetch() {
	if command -v curl >/dev/null 2>&1; then
		curl --proto "$curl_proto" -fsSL -o "$2" "$1"
	elif command -v wget >/dev/null 2>&1; then
		wget -q -O "$2" "$1"
	else
		fail "neither curl nor wget is here to download $1"
	fi
}
sha256() {
	if command -v sha256sum >/dev/null 2>&1; then
		sha256sum "$1" | awk '{ print $1 }'
	elif command -v shasum >/dev/null 2>&1; then
		shasum -a 256 "$1" | awk '{ print $1 }'
	elif command -v openssl >/dev/null 2>&1; then
		openssl dgst -sha256 -r "$1" | awk '{ print $1 }'
	else
		fail "no tool here computes a SHA-256 (sha256sum, shasum or openssl)"
	fi
}

work=$(mktemp -d "${TMPDIR:-/tmp}/paapeos-install.XXXXXX")
trap 'rm -rf "$work"' EXIT
trap 'exit 130' INT TERM

say "downloading $archive"
fetch "$release_source/v$release_version/$archive" "$work/$archive" ||
	fail "could not download $release_source/v$release_version/$archive; nothing was changed"
actual=$(sha256 "$work/$archive")
[ "$actual" = "$expected" ] ||
	fail "$archive does not match its checksum (expected $expected, got $actual); nothing was changed"
say "$archive matches the checksum of the signed release"
tar -xzf "$work/$archive" -C "$work"
agent=$work/$name/paapeos-agent
[ -x "$agent" ] || fail "$archive holds no paapeos-agent"

# On Android the boot script names the agent's own file, so it has to stay:
# in Termux's programs, not in the directory removed at the end.
kept=''
if [ -n "$android" ]; then
	kept=$PREFIX/bin/paapeos-agent
fi
if [ "$action" = uninstall ]; then
	"$agent" uninstall --purge $dry_run
	if [ -n "$kept" ] && [ -z "$dry_run" ]; then
		rm -f "$kept"
	fi
	exit
fi
if [ -n "$kept" ] && [ -z "$dry_run" ]; then
	# Renamed into place: an agent that runs keeps the file it has.
	cp "$agent" "$kept.new"
	mv -f "$kept.new" "$kept"
	agent=$kept
fi
if [ -n "$url" ]; then
	"$agent" install --url "$url" $dry_run "$@"
else
	"$agent" install $dry_run "$@"
fi

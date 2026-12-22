# Shared by the scripts of .github/live. Source it first:
#   . "$(dirname "$0")/../_lib/common.sh"
# What a script owes is in CONTRIBUTING.md, "Live tests".
# shellcheck shell=bash
set -euo pipefail

LIVE_PRODUCT=$(basename "$0" .sh)
LIVE_DIR=${LIVE_DIR:-$(mktemp -d)}
mkdir -p "$LIVE_DIR"
# Outside a workflow the variables for the test go to a file to source.
LIVE_ENV=${GITHUB_ENV:-$LIVE_DIR/env}

live_die() {
  echo "::error::$LIVE_PRODUCT: $*" >&2
  exit 1
}

# live_image <repository> <tag@sha256:digest> [moving tag, default latest]
# The image to run: the pinned one, or the moving tag when LIVE_LATEST=1.
live_image() {
  case "$2" in *@sha256:*) ;; *) live_die "$1:$2 is not pinned by digest" ;; esac
  if [ "${LIVE_LATEST:-}" = 1 ]; then echo "$1:${3:-latest}"; else echo "$1:$2"; fi
}

# live_mask <value>: the workflow's log never shows it.
live_mask() {
  if [ -n "${GITHUB_ACTIONS:-}" ]; then echo "::add-mask::$1" >&2; fi
}

# live_keep <name> <value>: a secret the product gave, kept in $LIVE_DIR/<name>
# for a `_TOKEN_FILE`, and masked.
live_keep() {
  if [ -z "$2" ] || [ "$2" = null ]; then live_die "the product gave no $1"; fi
  live_mask "$2"
  (umask 077 && printf '%s\n' "$2" > "$LIVE_DIR/$1")
}

# live_secret <name>: a password made up for this run, kept as live_keep does
# and printed for the caller to capture.
live_secret() {
  local value
  value=$(openssl rand -hex 24)
  live_keep "$1" "$value"
  printf '%s' "$value"
}

# live_until <seconds> <what> <command...>: run the command until it succeeds.
live_until() {
  local end=$((SECONDS + $1)) what=$2
  shift 2
  until "$@" > /dev/null 2>&1; do
    if [ "$SECONDS" -ge "$end" ]; then live_die "$what: not ready in time"; fi
    sleep 1
  done
}

# live_wait <url> [seconds]: until the address answers with success.
live_wait() {
  live_until "${2:-120}" "$1" curl --fail --silent --show-error --max-time 5 "$1"
}

# live_export <NAME> <value>: PAAPEOS_LIVE_<PRODUCT>_<NAME> for the test.
live_export() {
  local product=${LIVE_PRODUCT^^}
  echo "PAAPEOS_LIVE_${product//-/_}_$1=$2" >> "$LIVE_ENV"
}

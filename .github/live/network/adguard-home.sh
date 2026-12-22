#!/usr/bin/env bash
# AdGuard Home, set up through the API of its first-start page, with a rule
# of the owner's in a form paapeOS does not write.
. "$(dirname "$0")/../_lib/common.sh"

url=http://127.0.0.1:13000
password=$(live_secret password)

docker run -d --name adguard-home -p 127.0.0.1:13000:3000 -p 127.0.0.1:15353:53/udp \
  "$(live_image adguard/adguardhome v1.0.3@sha256:3b4649c9b1488ba0f4aca57c9a054bf70af1d712d34accd061c7d6fb7e450eb5)"
live_wait "$url/control/install/get_addresses"

curl --fail-with-body --silent --show-error "$url/control/install/configure" \
  -H 'Content-Type: application/json' --data "$(jq -n --arg password "$password" \
    '{web: {ip: "0.0.0.0", port: 3000}, dns: {ip: "0.0.0.0", port: 53}, username: "ana", password: $password}')"

api() { # <path> [body]
  curl --fail-with-body --silent --show-error -u "ana:$password" "$url/control$1" \
    ${2:+-H 'Content-Type: application/json' --data "$2"}
}
live_until 60 "the DNS server" api /status
api /filtering/set_rules '{"rules": ["! mine", "||tracker.example^$important"]}'

# What the server really says, to renew the fixtures from.
mkdir -p live-artifacts
for path in status stats filtering/status rewrite/list dhcp/status; do
  api "/$path" | jq . > "live-artifacts/${path//\//-}.json"
done

live_export URL "$url"
live_export TOKEN_FILE "$LIVE_DIR/password"
live_export DNS_PORT 15353

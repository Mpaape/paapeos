#!/usr/bin/env bash
# Pi-hole 6 with a password, with a rule of the owner's in a form paapeOS
# does not write.
. "$(dirname "$0")/../_lib/common.sh"

url=http://127.0.0.1:18053
password=$(live_secret password)

docker run -d --name pihole -p 127.0.0.1:18053:80 -p 127.0.0.1:15354:53/udp \
  -e FTLCONF_webserver_api_password="$password" -e FTLCONF_dns_listeningMode=all \
  "$(live_image pihole/pihole 2026.12.0@sha256:dfc42061ef48df869b8ac128ff7a5d4af021d113419ac1458995f100f870d026)"

# The first start fetches its block lists, and answers when it has them.
answers() { curl --fail --silent --max-time 5 "$url/api/info/login" | jq -e .dns; }
live_until 180 "Pi-hole" answers
docker exec pihole pihole --regex '(\.|^)tracker\.example$'

# What the server really says, to renew the fixtures from.
mkdir -p live-artifacts
sid=$(curl --fail-with-body --silent --show-error "$url/api/auth" \
  --data "$(jq -n --arg password "$password" '{password: $password}')" | jq -r .session.sid)
live_mask "$sid"
api() { curl --fail-with-body --silent --show-error -H "X-FTL-SID: $sid" "$url/api$1" "${@:2}"; }
for path in dns/blocking stats/summary domains config/dns/hosts config/dhcp/active info/version; do
  api "/$path" | jq . > "live-artifacts/${path//\//-}.json"
done
api /auth -X DELETE

live_export URL "$url"
live_export TOKEN_FILE "$LIVE_DIR/password"
live_export DNS_PORT 15354

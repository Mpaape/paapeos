#!/usr/bin/env bash
# A certificate authority that speaks ACME (Pebble, the test server of Let's
# Encrypt) and a DNS server that takes signed updates (Knot), which is where
# the authority looks for the challenge's records.
# test: paapeos-providers live_acme acme
. "$(dirname "$0")/../_lib/common.sh"

zone=home.example.org
secret=$(openssl rand -base64 32)
live_keep tsig "$secret"
docker network create acme

mkdir -p "$LIVE_DIR/knot"
cat > "$LIVE_DIR/knot/knot.conf" <<EOF
server:
    listen: 0.0.0.0@53
log:
  - target: stderr
    any: info
key:
  - id: paapeos
    algorithm: hmac-sha256
    secret: $secret
acl:
  - id: paapeos
    key: paapeos
    action: update
zone:
  - domain: $zone
    file: /etc/zone
    zonefile-sync: -1
    zonefile-load: difference-no-serial
    journal-content: all
    acl: paapeos
EOF
cat > "$LIVE_DIR/knot/zone" <<EOF
\$ORIGIN $zone.
\$TTL 60
@ SOA ns hostmaster 1 3600 600 86400 1
@ NS ns
ns A 192.0.2.53
EOF
docker create --name knot --network acme -p 127.0.0.1:15353:53/tcp \
  "$(live_image debian 12-slim@sha256:8fc23199a66929a35c183c2592c022cd5a99f07fd512fc0e1b9cee4b7329fe2c 12-slim)" \
  sh -c 'apt-get update -qq && apt-get install -qq -y --no-install-recommends knot > /dev/null &&
    mkdir -p /run/knot /var/lib/knot && exec knotd -c /etc/knot.conf'
docker cp "$LIVE_DIR/knot/knot.conf" knot:/etc/knot.conf
docker cp "$LIVE_DIR/knot/zone" knot:/etc/zone
docker start knot
rm "$LIVE_DIR/knot/knot.conf"

# Every order proves its names again, so each one writes the zone.
docker run -d --name pebble --network acme -e PEBBLE_VA_NOSLEEP=1 -e PEBBLE_AUTHZREUSE=0 \
  -p 127.0.0.1:14000:14000 -p 127.0.0.1:15000:15000 \
  "$(live_image ghcr.io/letsencrypt/pebble 2.10.3@sha256:0c81f05db371f436c97fb894bd6d2ab8fc9c8e2ce40f8bef8a8e15941bcd75ef)" \
  -config test/config/pebble-config.json -dnsserver knot:53
# The authority of Pebble's own pages, which a house gives as extra_ca_files,
# and the one that signs what it issues, new at each start.
docker cp pebble:/test/certs/pebble.minica.pem "$LIVE_DIR/pages.pem"
live_until 60 "Pebble" curl --fail --silent --cacert "$LIVE_DIR/pages.pem" https://localhost:14000/dir
curl --fail --silent --show-error --cacert "$LIVE_DIR/pages.pem" \
  https://localhost:15000/roots/0 --output "$LIVE_DIR/root.pem"
answers() { timeout 5 bash -c 'exec 3<> /dev/tcp/127.0.0.1/15353' && docker exec knot knotc -c /etc/knot.conf zone-status "$1"; }
live_until 180 "Knot" answers "$zone"

live_export URL https://localhost:14000/dir
live_export TOKEN_FILE "$LIVE_DIR/tsig"
live_export CA_FILE "$LIVE_DIR/pages.pem"
live_export ROOT_FILE "$LIVE_DIR/root.pem"
live_export DNS 127.0.0.1:15353
live_export ZONE "$zone"

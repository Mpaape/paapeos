#!/usr/bin/env bash
# Headscale with a user and an API key, and a Tailscale client that has not
# joined: the test gives it the command the adapter answers.
. "$(dirname "$0")/../_lib/common.sh"

url=http://127.0.0.1:18080

mkdir -p "$LIVE_DIR/headscale"
# Devices reach it by its name in the containers' network.
cat > "$LIVE_DIR/headscale/config.yaml" <<'YAML'
server_url: http://headscale:8080
listen_addr: 0.0.0.0:8080
noise:
  private_key_path: /var/lib/headscale/noise_private.key
prefixes:
  v4: 100.64.0.0/10
  v6: fd7a:115c:a1e0::/48
derp:
  urls:
    - https://controlplane.tailscale.com/derpmap/default
disable_check_updates: true
database:
  type: sqlite
  sqlite:
    path: /var/lib/headscale/db.sqlite
dns:
  magic_dns: false
  override_local_dns: false
  base_domain: mesh.example.org
unix_socket: /var/run/headscale/headscale.sock
YAML
chmod -R a+rX "$LIVE_DIR/headscale"

docker network create live
# Not `live_image`: 0.30 freezes the API this adapter speaks and 0.33 removes
# it, so the weekly run with moving tags stays on 0.29 too.
docker run -d --name headscale --network live -p 127.0.0.1:18080:8080 \
  -v "$LIVE_DIR/headscale:/etc/headscale:ro" --tmpfs /var/lib/headscale --tmpfs /var/run/headscale \
  headscale/headscale:0.29.9@sha256:283bc78297214ae91da36c90ac0ee71c81a98afc2d47e0f4bd1eecde049ae1c8 serve
live_wait "$url/health"

docker exec headscale headscale users create somebody-else
docker exec headscale headscale users create family
key=$(docker exec headscale headscale apikeys create --expiration 1h | tail -n1)
live_keep token "$key"

docker run -d --name phone --network live --entrypoint tailscaled \
  tailscale/tailscale:v1.106.6@sha256:b6f00ab1c0a8423591e587847c58ac21f64c043fc644a161a7f85791dbd94f45 \
  --tun=userspace-networking --state=/tmp/tailscaled.state --socket=/var/run/tailscale/tailscaled.sock
live_until 30 "the Tailscale client" docker exec phone test -S /var/run/tailscale/tailscaled.sock

live_export URL "$url"
live_export TOKEN_FILE "$LIVE_DIR/token"

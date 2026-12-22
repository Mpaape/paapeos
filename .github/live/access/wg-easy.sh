#!/usr/bin/env bash
# wg-easy set up without a person, and a device with WireGuard's own tools
# that has no configuration: the test gives it the one the adapter answers.
. "$(dirname "$0")/../_lib/common.sh"

url=http://127.0.0.1:51821
password=$(live_secret password)
image=$(live_image ghcr.io/wg-easy/wg-easy 15.5.0@sha256:071f79a639e9361123a5e57733107320207b844ddbbd92dfa6962f541fe8aac8 15)

# The runner's own modules: the tunnel, and what wg-easy's firewall rules use.
for module in wireguard iptable_filter iptable_nat ip6table_filter ip6table_nat; do
  sudo modprobe "$module"
done

docker network create live
docker run -d --name wg-easy --network live -p 127.0.0.1:51821:51821 \
  --cap-add NET_ADMIN --cap-add SYS_MODULE -v /lib/modules:/lib/modules:ro \
  --sysctl net.ipv4.ip_forward=1 --sysctl net.ipv4.conf.all.src_valid_mark=1 \
  --sysctl net.ipv6.conf.all.disable_ipv6=0 --sysctl net.ipv6.conf.all.forwarding=1 \
  -e INSECURE=true -e DISABLE_VERSION_CHECK=true \
  -e INIT_ENABLED=true -e INIT_USERNAME=admin -e INIT_PASSWORD="$password" \
  -e INIT_HOST=wg-easy -e INIT_PORT=51820 -e INIT_ALLOWED_IPS=10.8.0.0/24 \
  "$image"
live_until 120 "$url" curl --fail --silent --max-time 5 -u "admin:$password" "$url/api/client"

docker run -d --name phone --network live --cap-add NET_ADMIN \
  --sysctl net.ipv6.conf.all.disable_ipv6=0 --entrypoint sleep "$image" infinity

live_export URL "$url"
live_export TOKEN_FILE "$LIVE_DIR/password"

#!/usr/bin/env bash
# frp's server and client on one network, a service beside them: a proxy by
# host name, one by port to the client's own machine, and one only a visitor
# with its key reaches. The client's web server asks for a password.
# test: paapeos-providers live_frp frp
. "$(dirname "$0")/../_lib/common.sh"

password=$(live_secret password)
# frp publishes no moving tag: the pinned one stands for it too.
server=$(live_image ghcr.io/fatedier/frps v0.72.1@sha256:046bd956b6c3cae4ce0756081536ec09d2fe797b4e55a0dcea3e8b63123a6b1a v0.72.1)
client=$(live_image ghcr.io/fatedier/frpc v0.72.1@sha256:3029c5c8e8bed962eecedcda1d31b42b2be09c056ca33178c2b0c91155d2b3b6 v0.72.1)
backend=traefik/whoami:v1.12.0@sha256:c4717a8d1f0134a7444e24f881160e033991f23027c6c5a9a3f8fd22e70d1d44

docker network create --subnet 192.0.2.0/24 house
docker run -d --name wiki --network house --ip 192.0.2.21 "$backend"

cat > "$LIVE_DIR/frps.toml" <<TOML
bindPort = 7000
vhostHTTPPort = 8080
TOML
cat > "$LIVE_DIR/frpc.toml" <<TOML
serverAddr = "192.0.2.10"
serverPort = 7000
webServer.addr = "0.0.0.0"
webServer.port = 7400
webServer.user = "paapeos"
webServer.password = "$password"

[[proxies]]
name = "wiki"
type = "http"
localIP = "192.0.2.21"
localPort = 80
customDomains = ["wiki.example.org"]

# No localIP: the client's own machine.
[[proxies]]
name = "own"
type = "tcp"
localPort = 7400
remotePort = 6000

[[proxies]]
name = "private"
type = "stcp"
secretKey = "for-visitors-only"
localIP = "192.0.2.21"
localPort = 80
TOML

docker run -d --name frps --network house --ip 192.0.2.10 -p 127.0.0.1:18080:8080 \
  -v "$LIVE_DIR/frps.toml:/etc/frp/frps.toml:ro" "$server" -c /etc/frp/frps.toml
docker run -d --name frpc --network house --ip 192.0.2.11 -p 127.0.0.1:17400:7400 \
  -v "$LIVE_DIR/frpc.toml:/etc/frp/frpc.toml:ro" "$client" -c /etc/frp/frpc.toml

# The public side: the service answers through the server.
live_until 60 "the tunnel" curl --fail --silent --max-time 5 \
  -H 'Host: wiki.example.org' http://127.0.0.1:18080/

# What it really says, to renew the fixture from.
mkdir -p live-artifacts
curl --fail --silent --show-error -u "paapeos:$password" \
  http://127.0.0.1:17400/api/status | jq . | tee live-artifacts/status.json

live_export URL http://127.0.0.1:17400
live_export TOKEN_FILE "$LIVE_DIR/password"

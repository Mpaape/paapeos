#!/usr/bin/env bash
# Traefik with the file provider, on two networks: the house's (192.0.2.0/24)
# and one outside it (203.0.113.0/24), with a client in each and two services
# behind it.
# test: paapeos-providers live_traefik traefik
. "$(dirname "$0")/../_lib/common.sh"

url=http://127.0.0.1:18080
dynamic=$LIVE_DIR/dynamic
mkdir -p "$dynamic"
password=$(live_secret password)
image=$(live_image traefik v3.8.3@sha256:1b619d8d1a5b81c0669c88bb131d09e8fbf578f5105e6d4bc516121ef7db0a09 v3)
backend=traefik/whoami:v1.12.0@sha256:c4717a8d1f0134a7444e24f881160e033991f23027c6c5a9a3f8fd22e70d1d44

docker network create --subnet 192.0.2.0/24 house
docker network create --subnet 203.0.113.0/24 outside
docker run -d --name wiki --network house --ip 192.0.2.21 "$backend"
docker run -d --name photos --network house --ip 192.0.2.22 "$backend"

# The owner's own file: paapeOS never writes to it.
cat > "$dynamic/owner.toml" <<TOML
[http.routers.wiki]
rule = "Host(\`wiki.home.example.org\`)"
entryPoints = ["web"]
service = "wiki"

# Two entry points, a chain with a sign-in, a priority of its own.
[http.routers.photos]
rule = "Host(\`photos.home.example.org\`) || Host(\`pictures.home.example.org\`)"
service = "photos"
middlewares = ["guarded"]
priority = 500

[http.routers.admin]
rule = "Host(\`proxy.home.example.org\`)"
entryPoints = ["web"]
service = "api@internal"
middlewares = ["sign-in"]

[http.routers.half]
rule = "Host(\`half.home.example.org\`)"
entryPoints = ["web"]
service = "half"

[http.routers.broken]
rule = "Host(\`broken.home.example.org\`)"
entryPoints = ["web"]
service = "nowhere"

[http.services.wiki.loadBalancer]
servers = [{ url = "http://192.0.2.21:80" }]
[http.services.photos.loadBalancer]
servers = [{ url = "http://192.0.2.22" }]
[http.services.left.loadBalancer]
servers = [{ url = "http://192.0.2.23:3000" }]
[http.services.right.loadBalancer]
servers = [{ url = "http://localhost:3000" }]
[[http.services.half.weighted.services]]
name = "left"
weight = 1
[[http.services.half.weighted.services]]
name = "right"
weight = 1

# Who asks: the lines paapeOS gives, another server, and a rule of paths
# alone that comes before the names.
[http.routers.diary]
rule = "Host(\`diary.home.example.org\`)"
entryPoints = ["web"]
service = "diary"
middlewares = ["paapeos-sign-in"]

[http.routers.tasks]
rule = "Host(\`tasks.home.example.org\`)"
entryPoints = ["web"]
service = "tasks"
middlewares = ["other-sign-in"]

[http.routers.paths]
rule = "PathPrefix(\`/outpost/\`)"
entryPoints = ["web"]
priority = 1000
service = "tasks"

[http.services.diary.loadBalancer]
servers = [{ url = "http://192.0.2.25:80" }]
[http.services.tasks.loadBalancer]
servers = [{ url = "http://192.0.2.26:80" }]
[http.middlewares.other-sign-in.forwardAuth]
address = "http://192.0.2.24:80/verify"

[http.middlewares.guarded.chain]
middlewares = ["sign-in"]
[http.middlewares.sign-in.basicAuth]
users = ["ana:$(openssl passwd -apr1 "$password")"]
[http.middlewares.plain.headers.customResponseHeaders]
X-House = "yes"
TOML

# The lines of the settings page, word for word.
lines=$(dirname "$0")/../../../crates/paapeos-providers/src/exposure/lines
sed "s#{{ask}}#http://paapeos.internal:18090/forward-auth#g" "$lines/traefik.toml" \
  > "$dynamic/paapeos.toml"

docker create --name traefik --network house --ip 192.0.2.10 \
  -p 127.0.0.1:18080:8080 -v "$dynamic:/etc/traefik/dynamic:ro" "$image" \
  --api.insecure=true --entrypoints.web.address=:80 --entrypoints.websecure.address=:443 \
  --entrypoints.websecure.http.tls=true --entrypoints.websecure.http.middlewares=plain@file \
  --providers.file.directory=/etc/traefik/dynamic --providers.file.watch=true
docker network connect --ip 203.0.113.10 outside traefik
docker start traefik
live_until 60 "the owner's routers" curl --fail --silent "$url/api/http/routers/wiki@file"

# Someone in the house and someone outside it, who ask with wget.
docker run -d --name inside --network house --entrypoint sleep "$image" 3600
docker run -d --name stranger --network outside --entrypoint sleep "$image" 3600

# What it really says, to renew the fixtures from; never the hash of a password.
mkdir -p live-artifacts
for path in http/routers http/services http/middlewares entrypoints version; do
  curl --fail --silent --show-error -D - -o "$LIVE_DIR/answer" "$url/api/$path" | grep -i '^x-' || true
  jq 'if type == "array" then map(del(.basicAuth.users)) else . end' "$LIVE_DIR/answer" \
    > "live-artifacts/${path//\//-}.json"
done

live_export URL "$url"
live_export DYNAMIC_DIR "$dynamic"

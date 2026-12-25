#!/usr/bin/env bash
# Traefik with the file provider and TLS, on 127.0.0.1 only, in front of two
# applications and of paapeOS itself, which the test starts on this machine:
# the middlewares of the settings page, word for word, ask it about every
# request to an application.
# test: paaped live_forward_auth traefik
. "$(dirname "$0")/../_lib/common.sh"

port=18090
dynamic=$LIVE_DIR/dynamic
mkdir -p "$dynamic"
image=$(live_image traefik v3.8.3@sha256:1b619d8d1a5b81c0669c88bb131d09e8fbf578f5105e6d4bc516121ef7db0a09 v3)
backend=traefik/whoami:v1.12.0@sha256:c4717a8d1f0134a7444e24f881160e033991f23027c6c5a9a3f8fd22e70d1d44

docker network create --subnet 192.0.2.0/24 house
docker run -d --name wiki --network house --ip 192.0.2.21 "$backend"
docker run -d --name notes --network house --ip 192.0.2.22 "$backend"

openssl req -x509 -newkey ec -pkeyopt ec_paramgen_curve:prime256v1 -nodes -days 2 \
  -subj "/CN=home.example.org" -addext "subjectAltName=DNS:*.home.example.org" \
  -keyout "$dynamic/key.pem" -out "$dynamic/certificate.pem"
chmod 644 "$dynamic/key.pem"
cat > "$dynamic/certificates.toml" <<TOML
[[tls.certificates]]
certFile = "/etc/traefik/dynamic/certificate.pem"
keyFile = "/etc/traefik/dynamic/key.pem"
TOML

# Word for word in the guide: a test compares them.
cat > "$dynamic/applications.toml" <<'TOML'
# paapeOS itself: never behind its own sign-in.
[http.routers.paapeos]
rule = "Host(`paapeos.home.example.org`)"
service = "paapeos"
[http.services.paapeos.loadBalancer]
servers = [{ url = "http://paapeos.internal:18090" }]

# One router for each application, with the same middleware.
[http.routers.wiki]
rule = "Host(`wiki.home.example.org`)"
service = "wiki"
middlewares = ["paapeos-sign-in"]
[http.services.wiki.loadBalancer]
servers = [{ url = "http://192.0.2.21:80" }]

[http.routers.notes]
rule = "Host(`notes.home.example.org`)"
service = "notes"
middlewares = ["paapeos-sign-in"]
[http.services.notes.loadBalancer]
servers = [{ url = "http://192.0.2.22:80" }]
TOML

# The lines of the settings page, word for word.
lines=$(dirname "$0")/../../../crates/paapeos-providers/src/exposure/lines
sed "s#{{ask}}#http://paapeos.internal:$port/forward-auth#g" "$lines/traefik.toml" \
  > "$dynamic/paapeos.toml"

docker run -d --name traefik --network house --ip 192.0.2.10 \
  --add-host paapeos.internal:host-gateway \
  -p 127.0.0.1:80:80 -p 127.0.0.1:443:443 -p 127.0.0.1:18080:8080 \
  -v "$dynamic:/etc/traefik/dynamic:ro" "$image" \
  --api.insecure=true --log.level=INFO \
  --entrypoints.web.address=:80 --entrypoints.websecure.address=:443 \
  --entrypoints.websecure.http.tls=true \
  --providers.file.directory=/etc/traefik/dynamic
live_until 60 "the routers" curl --fail --silent http://127.0.0.1:18080/api/http/routers/notes@file

live_export PORT "$port"

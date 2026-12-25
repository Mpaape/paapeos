#!/usr/bin/env bash
# nginx with TLS, on 127.0.0.1 only, in front of two applications and of
# paapeOS itself, which the test starts on this machine: the lines of the
# settings page, word for word, ask it about every request to an application.
# test: paaped live_forward_auth nginx
. "$(dirname "$0")/../_lib/common.sh"

port=18090
config=$LIVE_DIR/nginx
mkdir -p "$config/conf.d" "$config/paapeos"
image=$(live_image nginx 1.30.9-alpine@sha256:83cc137be6094da4a311e2882a048eb15d463ff06250f4c05dd611d27468bdce 1-alpine)
backend=traefik/whoami:v1.12.0@sha256:c4717a8d1f0134a7444e24f881160e033991f23027c6c5a9a3f8fd22e70d1d44

docker network create --subnet 192.0.2.0/24 house
docker run -d --name wiki --network house --ip 192.0.2.21 "$backend"
docker run -d --name notes --network house --ip 192.0.2.22 "$backend"

openssl req -x509 -newkey ec -pkeyopt ec_paramgen_curve:prime256v1 -nodes -days 2 \
  -subj "/CN=home.example.org" -addext "subjectAltName=DNS:*.home.example.org" \
  -keyout "$config/paapeos/key.pem" -out "$config/paapeos/certificate.pem"
chmod 644 "$config/paapeos/key.pem"

# The lines of the settings page, word for word.
lines=$(dirname "$0")/../../../crates/paapeos-providers/src/exposure/lines
sed -e "s#{{ask}}#http://paapeos.internal:$port/forward-auth#g" \
  -e "s#{{upstream}}#http://paapeos.internal:$port#g" -e "s#{{path}}#/forward-auth#g" \
  "$lines/nginx-server.conf" > "$config/paapeos/server.conf"
cp "$lines/nginx-location.conf" "$config/paapeos/location.conf"

# Word for word in the guide: a test compares them.
cat > "$config/conf.d/default.conf" <<'SITES'
# For web sockets.
map $http_upgrade $connection_upgrade {
    default upgrade;
    "" close;
}

ssl_certificate /etc/nginx/paapeos/certificate.pem;
ssl_certificate_key /etc/nginx/paapeos/key.pem;

# paapeOS itself: never behind its own sign-in.
server {
    listen 443 ssl;
    server_name paapeos.home.example.org;
    location / {
        proxy_set_header Host $host;
        proxy_set_header X-Forwarded-For $remote_addr;
        proxy_set_header X-Forwarded-Proto $scheme;
        proxy_set_header X-Forwarded-Host $host;
        proxy_pass http://paapeos.internal:18090;
    }
}

# Each application: the lines of the server, and those of the names in each
# location that passes requests to it.
server {
    listen 80;
    listen 443 ssl;
    server_name wiki.home.example.org;
    include /etc/nginx/paapeos/server.conf;
    client_max_body_size 4m;
    location / {
        include /etc/nginx/paapeos/location.conf;
        proxy_set_header Host $host;
        proxy_http_version 1.1;
        proxy_set_header Upgrade $http_upgrade;
        proxy_set_header Connection $connection_upgrade;
        proxy_pass http://192.0.2.21:80;
    }
}

server {
    listen 80;
    listen 443 ssl;
    server_name notes.home.example.org;
    include /etc/nginx/paapeos/server.conf;
    location / {
        include /etc/nginx/paapeos/location.conf;
        proxy_set_header Host $host;
        proxy_pass http://192.0.2.22:80;
    }
}
SITES

docker run -d --name nginx --network house --ip 192.0.2.10 \
  --add-host paapeos.internal:host-gateway \
  -p 127.0.0.1:80:80 -p 127.0.0.1:443:443 \
  -v "$config/conf.d:/etc/nginx/conf.d:ro" -v "$config/paapeos:/etc/nginx/paapeos:ro" "$image"
live_until 60 "nginx" docker exec nginx nginx -t

live_export PORT "$port"

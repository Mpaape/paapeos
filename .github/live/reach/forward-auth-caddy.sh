#!/usr/bin/env bash
# Caddy with TLS, on 127.0.0.1 only, in front of two applications and of
# paapeOS itself, which the test starts on this machine: the snippet of the
# settings page, word for word, asks it about every request to an application.
# test: paaped live_forward_auth caddy
. "$(dirname "$0")/../_lib/common.sh"

port=18090
config=$LIVE_DIR/caddy
mkdir -p "$config"
image=$(live_image caddy 2.11.9@sha256:ba5419d52b77fc3e52d78418342ed27f009d9d36dbae790d12a5dfbbde1b4ab7 2)
backend=traefik/whoami:v1.12.0@sha256:c4717a8d1f0134a7444e24f881160e033991f23027c6c5a9a3f8fd22e70d1d44

docker network create --subnet 192.0.2.0/24 house
docker run -d --name wiki --network house --ip 192.0.2.21 "$backend"
docker run -d --name notes --network house --ip 192.0.2.22 "$backend"

openssl req -x509 -newkey ec -pkeyopt ec_paramgen_curve:prime256v1 -nodes -days 2 \
  -subj "/CN=home.example.org" -addext "subjectAltName=DNS:*.home.example.org" \
  -keyout "$config/key.pem" -out "$config/certificate.pem"
chmod 644 "$config/key.pem"

# No redirect of Caddy's own to https: the answer by http is paapeOS's.
cat > "$config/Caddyfile" <<'TOP'
{
	auto_https disable_redirects
}

TOP
# The lines of the settings page, word for word.
lines=$(dirname "$0")/../../../crates/paapeos-providers/src/exposure/lines
sed -e "s#{{upstream}}#http://paapeos.internal:$port#g" -e "s#{{path}}#/forward-auth#g" \
  "$lines/caddy.caddyfile" >> "$config/Caddyfile"
printf '\n' >> "$config/Caddyfile"

# Word for word in the guide: a test compares them.
cat >> "$config/Caddyfile" <<'SITES'
# paapeOS itself: never behind its own sign-in.
https://paapeos.home.example.org {
	tls /etc/caddy/certificate.pem /etc/caddy/key.pem
	reverse_proxy paapeos.internal:18090
}

# Each application, by https and by http.
https://wiki.home.example.org {
	tls /etc/caddy/certificate.pem /etc/caddy/key.pem
	import paapeos_sign_in 192.0.2.21:80
}
http://wiki.home.example.org {
	import paapeos_sign_in 192.0.2.21:80
}

https://notes.home.example.org {
	tls /etc/caddy/certificate.pem /etc/caddy/key.pem
	import paapeos_sign_in 192.0.2.22:80
}
http://notes.home.example.org {
	import paapeos_sign_in 192.0.2.22:80
}
SITES

docker run -d --name caddy --network house --ip 192.0.2.10 \
  --add-host paapeos.internal:host-gateway \
  -p 127.0.0.1:80:80 -p 127.0.0.1:443:443 \
  -v "$config:/etc/caddy:ro" "$image"
live_until 60 "Caddy" docker exec caddy wget -q -O /dev/null http://127.0.0.1:2019/config/

live_export PORT "$port"

#!/usr/bin/env bash
# Caddy configured by a Caddyfile, on two networks: the house's (192.0.2.0/24)
# and one outside it (203.0.113.0/24), with a client in each and services
# behind it.
# test: paapeos-providers live_caddy caddy
. "$(dirname "$0")/../_lib/common.sh"

url=http://127.0.0.1:12019
password=$(live_secret password)
image=$(live_image caddy 2.11.9@sha256:ba5419d52b77fc3e52d78418342ed27f009d9d36dbae790d12a5dfbbde1b4ab7 2)
backend=traefik/whoami:v1.12.0@sha256:c4717a8d1f0134a7444e24f881160e033991f23027c6c5a9a3f8fd22e70d1d44

docker network create --subnet 192.0.2.0/24 house
docker network create --subnet 203.0.113.0/24 outside
docker run -d --name wiki --network house --ip 192.0.2.21 "$backend"
docker run -d --name photos --network house --ip 192.0.2.22 "$backend"
docker run -d --name notes --network house --ip 192.0.2.23 "$backend"
docker run -d --name sso --network house --ip 192.0.2.24 "$backend"
docker run -d --name tasks --network house --ip 192.0.2.25 "$backend"
docker run -d --name secure --network house --ip 192.0.2.29 "$backend"
hash=$(docker run --rm -i "$image" caddy hash-password <<< "$password")

# The owner's own file: paapeOS never sees it.
cat > "$LIVE_DIR/Caddyfile" <<CADDY
{
	# Every address of the container; only 127.0.0.1 of the machine.
	admin :2019
	# Certificates for the sites that ask for one, and no redirect to them.
	auto_https disable_redirects
}

CADDY
# The lines of the settings page, word for word.
lines=$(dirname "$0")/../../../crates/paapeos-providers/src/exposure/lines
sed -e "s#{{upstream}}#http://paapeos.internal:18090#g" -e "s#{{path}}#/forward-auth#g" \
  "$lines/caddy.caddyfile" >> "$LIVE_DIR/Caddyfile"
cat >> "$LIVE_DIR/Caddyfile" <<CADDY

# A site that asks paapeOS, beside one below that asks another server.
http://diary.home.example.org {
	import paapeos_sign_in 192.0.2.30:80
}

# One site over HTTPS, with a certificate of Caddy's own authority.
https://secure.home.example.org {
	tls internal
	reverse_proxy 192.0.2.29:80
}

http://wiki.home.example.org {
	encode gzip
	reverse_proxy 192.0.2.21:80
}

http://photos.home.example.org, http://pictures.home.example.org {
	basic_auth {
		ana $hash
	}
	reverse_proxy 192.0.2.22:80
}

http://tasks.home.example.org {
	forward_auth 192.0.2.24:80 {
		uri /verify
		copy_headers Remote-User
	}
	reverse_proxy 192.0.2.25:80
}

# One site for every name of a zone, as one wildcard certificate asks for.
http://*.lab.example.org {
	@notes host notes.lab.example.org
	handle @notes {
		reverse_proxy 192.0.2.23:80
	}
	handle {
		respond "nothing here" 404
	}
}

# An allow-list of the owner's own.
http://private.home.example.org {
	@outside not remote_ip 192.0.2.0/24
	respond @outside 403
	reverse_proxy 192.0.2.26:80
}

# Two services under one name, one of them behind a sign-in.
http://half.home.example.org {
	handle /admin/* {
		basic_auth {
			ana $hash
		}
		reverse_proxy 192.0.2.27:3000
	}
	handle {
		reverse_proxy 192.0.2.28:3000
	}
}

http://files.home.example.org {
	root * /usr/share/caddy
	file_server
}

http://old.home.example.org {
	redir http://wiki.home.example.org{uri}
}

:8081 {
	reverse_proxy localhost:3000
}

# The admin API behind a sign-in, as the how-to gives it to another machine.
:8082 {
	basic_auth {
		paapeos $hash
	}
	reverse_proxy localhost:2019 {
		header_up Host localhost:2019
	}
}
CADDY

docker create --name caddy --network house --ip 192.0.2.10 \
  -p 127.0.0.1:12019:2019 -p 127.0.0.1:12020:8082 -v "$LIVE_DIR/Caddyfile:/etc/caddy/Caddyfile:ro" "$image"
docker network connect --ip 203.0.113.10 outside caddy
docker start caddy
live_wait "$url/config/" 60

# Someone in the house and someone outside it, who ask with wget. Each knows
# the HTTPS site's name at the proxy's address of their network, so that they
# send it and get its certificate.
docker run -d --name inside --network house --add-host secure.home.example.org:192.0.2.10 \
  --entrypoint sleep "$image" 3600
docker run -d --name stranger --network outside --add-host secure.home.example.org:203.0.113.10 \
  --entrypoint sleep "$image" 3600
live_until 60 "the certificate" docker exec inside \
  wget --no-check-certificate -q -O /dev/null https://secure.home.example.org/

# What it really says, to renew the fixture from; never the hash of a password.
mkdir -p live-artifacts
curl --fail --silent --show-error -D - -o "$LIVE_DIR/answer" "$url/config/" | grep -i '^etag'
jq 'walk(if type == "object" and has("password") then .password = "(left out)" else . end)' \
  "$LIVE_DIR/answer" > live-artifacts/config.json

live_export URL "$url"
live_export SIGNED_URL http://127.0.0.1:12020
live_export TOKEN_FILE "$LIVE_DIR/password"

#!/usr/bin/env bash
# Sunshine without a graphics card, a screen or a paired client: it streams
# nothing, answers what it is doing, and has the web page that closes an
# application, with the certificate it made for itself.
. "$(dirname "$0")/../_lib/common.sh"

url=http://127.0.0.1:47989
password=$(live_secret password)

# The name and the password are set by its own command, before it starts.
docker run -d --name sunshine -p 127.0.0.1:47989:47989 -p 127.0.0.1:47990:47990 \
  -e PASSWORD="$password" --entrypoint sh \
  "$(live_image lizardbyte/sunshine v2026.914.233613-ubuntu-24.04@sha256:79a4584fdd1b5708f9d1cce3e111c523d07af6a1bc57130fe640322ed43e30f8 latest-ubuntu-24.04)" \
  -c 'sunshine --creds admin "$PASSWORD" && exec sunshine'
live_wait "$url/serverinfo" 120

certificate=$(docker exec sunshine sh -c 'find / -name cacert.pem -path "*credentials*" 2>/dev/null | head -n1')
[ -n "$certificate" ] || live_die "it made no certificate"
docker cp "sunshine:$certificate" "$LIVE_DIR/sunshine.pem"
openssl x509 -in "$LIVE_DIR/sunshine.pem" -noout -subject -ext subjectAltName || true

mkdir -p live-artifacts
curl --fail --silent --show-error "$url/serverinfo" > live-artifacts/serverinfo.xml

live_export URL "$url"
live_export TOKEN_FILE "$LIVE_DIR/password"
live_export CERTIFICATE_FILE "$LIVE_DIR/sunshine.pem"

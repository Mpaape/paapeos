# The signed iPhone profile (ADR 55), served by paaped to a device that is
# not signed in, for an RSA and an ECDSA certificate. Certificates and keys
# are made for the run.
# shellcheck shell=bash
#
# A system's script calls `profile_each <command>`: it runs the command with
# the signed profile, the plain one and the root the signer's chain ends in.

PROFILE_URL=http://127.0.0.1:18743

profile_end() {
  local status=$?
  if [ "$status" != 0 ]; then tail -n 40 "$LIVE_DIR/server.log"; fi
  # shellcheck disable=SC2046
  kill $(jobs -p) 2> /dev/null || true
  return "$status"
}

# profile_issue <name> <issuer> <subject> <extensions>: a certificate for
# <name>.key.
profile_issue() {
  printf '%s\n' "$4" > "$1.ext"
  openssl req -new -key "$1.key" -subj "/CN=$3" -out "$1.csr"
  openssl x509 -req -in "$1.csr" -CA "$2.pem" -CAkey "$2.key" -set_serial "$((RANDOM + 1))" \
    -days 2 -sha256 -extfile "$1.ext" -out "$1.pem"
}

profile_certificates() {
  local name ca='basicConstraints=critical,CA:true
keyUsage=critical,keyCertSign,cRLSign
subjectKeyIdentifier=hash'
  for name in house root middle rsa; do openssl genrsa -out "$name.key" 2048; done
  openssl ecparam -name prime256v1 -genkey -noout -out ecdsa.ec
  openssl pkcs8 -topk8 -nocrypt -in ecdsa.ec -out ecdsa.key
  for name in house root; do
    openssl req -new -x509 -key "$name.key" -subj "/CN=The $name authority" -days 2 -sha256 -out "$name.pem"
  done
  profile_issue middle root "An issuing authority" "$ca"
  for name in rsa ecdsa; do
    profile_issue "$name" middle "$name.home.example.org" 'basicConstraints=critical,CA:false
keyUsage=critical,digitalSignature
extendedKeyUsage=serverAuth,emailProtection
subjectAltName=DNS:home.example.org'
    cat "$name.pem" middle.pem root.pem > "$name-chain.pem"
  done
}

# profile_serve <name>: the profile paaped serves with that signer, in
# <name>.mobileconfig; `none` has no signer.
profile_serve() {
  local pid
  cat > "$1.toml" << EOF
[server]
listen = "${PROFILE_URL#http://}"
[[services]]
id = "house-ca"
adapter = "certificate-files"
[services.options]
authority_file = "$PWD/house.pem"
EOF
  if [ "$1" != none ]; then
    cat >> "$1.toml" << EOF
[exposure]
profile_certificate = "$PWD/$1-chain.pem"
profile_key = "$PWD/$1.key"
EOF
  fi
  "$PROFILE_SERVER" --config "$1.toml" > server.log 2>&1 &
  pid=$!
  live_wait "$PROFILE_URL/trust/house.mobileconfig"
  curl --fail --silent --show-error -o "$1.mobileconfig" "$PROFILE_URL/trust/house.mobileconfig"
  kill "$pid"
  wait "$pid" || true
}

profile_each() {
  local name
  cargo build --locked -p paaped
  PROFILE_SERVER=$PWD/target/debug/paaped
  trap profile_end EXIT
  cd "$LIVE_DIR"
  profile_certificates 2> openssl.log || { cat openssl.log; live_die "openssl made no certificates"; }
  profile_serve none
  grep -q com.apple.security.root none.mobileconfig || live_die "that is no profile"
  for name in rsa ecdsa; do
    profile_serve "$name"
    "$@" "$name.mobileconfig" none.mobileconfig root.pem
    echo "$name: signed, and read"
  done
}

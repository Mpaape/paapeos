#!/usr/bin/env bash
# The signed iPhone profile, as OpenSSL verifies it: the signature, the
# chain up to its root, and the profile inside.
# test: none
. "$(dirname "$0")/../_lib/common.sh"
. "$(dirname "$0")/_profile.sh"

verify() {
  openssl cms -verify -inform DER -in "$1" -CAfile "$3" -purpose any -out inside
  cmp inside "$2"
  # Without its root it is refused, so the check above says something.
  if openssl cms -verify -inform DER -in "$1" -CAfile house.pem -purpose any -out /dev/null 2> /dev/null; then
    live_die "verified without its authority"
  fi
  openssl cms -cmsout -print -noout -inform DER -in "$1" | grep -E "algorithm: (sha|rsa|ecdsa)|signingTime|subject:"
}

profile_each verify

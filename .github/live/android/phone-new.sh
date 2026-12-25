#!/usr/bin/env bash
# test: none
# cache: android-release
export PHONE_ANDROID=android-37.2
exec bash "$(dirname "$0")/phone.sh"

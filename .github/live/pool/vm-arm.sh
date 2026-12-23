#!/usr/bin/env bash
# The same on 64-bit ARM, where the hosted machine has no hardware support for
# virtual machines: the emulator does it all in software.
# runs-on: ubuntu-24.04-arm
# test: paaped pool_vm vm
. "$(dirname "$0")/vm.sh"

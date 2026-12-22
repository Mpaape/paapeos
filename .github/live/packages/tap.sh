#!/usr/bin/env bash
# The repository as a Homebrew tap: the formulas of Formula/, tapped from this
# checkout with the commands the install page gives, installed from the
# archives of the release they name, and tested.
# runs-on: macos-15-intel
# test: none
. "$(dirname "$0")/../_lib/common.sh"

export HOMEBREW_NO_INSTALL_CLEANUP=1
# The current Homebrew, which asks for a third-party tap to be trusted.
brew update --quiet
brew tap mpaape/paapeos "$PWD"
brew trust mpaape/paapeos
for file in Formula/*.rb; do
  formula=$(basename "$file" .rb)
  brew install "mpaape/paapeos/$formula"
  brew test "mpaape/paapeos/$formula"
done

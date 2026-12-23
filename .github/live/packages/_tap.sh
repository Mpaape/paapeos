# The repository as a Homebrew tap: the formulas of Formula/, tapped from this
# checkout with the commands the install page gives, installed from the
# archives of the release they name, and tested.
# shellcheck shell=bash

# A hosted Linux runner has Homebrew, off its PATH.
if [ -x /home/linuxbrew/.linuxbrew/bin/brew ]; then
  eval "$(/home/linuxbrew/.linuxbrew/bin/brew shellenv)"
fi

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

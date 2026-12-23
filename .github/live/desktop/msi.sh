#!/usr/bin/env bash
# The desktop client's Windows installer: built, installed, started from the
# Start menu and removed, by the scripts the release uses; and its winget
# manifests, as the release writes them, by winget's own check.
# runs-on: windows-latest
# test: none
. "$(dirname "$0")/../_lib/common.sh"

# As in release.yml, without the optimisations that only take time.
export CARGO_PROFILE_RELEASE_LTO=off CARGO_PROFILE_RELEASE_CODEGEN_UNITS=16
export CARGO_TARGET_X86_64_PC_WINDOWS_MSVC_RUSTFLAGS="-C target-feature=+crt-static"
target=x86_64-pc-windows-msvc
cargo build --release --locked --target "$target" -p paapeos-desktop --features window

version=$(sed -n 's/^version *= *"\(.*\)"/\1/p' Cargo.toml | head -n1)
msi=$(cygpath -m "$LIVE_DIR")/paapeos-desktop-$version-x86_64.msi
bash packaging/windows/build-desktop.sh "$version" "target/$target/release/paapeos-desktop.exe" "$msi"
pwsh -NoProfile -File packaging/windows/test-desktop.ps1 "$msi" "$version"

manifests=$(cygpath -m "$LIVE_DIR")/manifests
(cd "$LIVE_DIR" && sha256sum "$(basename "$msi")") > "$LIVE_DIR/files.sums"
cargo run --locked -q -p paapeos-release -- --release "$version" --repository "${GITHUB_REPOSITORY:-owner/paapeos}" \
  --sums "$(cygpath -m "$LIVE_DIR")/files.sums" --winget paapeOS.Desktop --out "$manifests"
pwsh -NoProfile -File .github/live/desktop/_winget.ps1 "$manifests"

# How to publish a release (maintainers)

A release is a tag `vX.Y.Z` on `main`. The release workflow builds and
publishes everything from it; nothing is published from branches.

1. **Make sure `main` is green**: the `ci` workflow passed on the commit you
   will tag (format, lint, tests, doc-tests, documentation, cargo-deny,
   minimum Rust, the builds on Linux, macOS and Windows). The release
   workflow runs the same checks again (it calls `ci.yml`) and builds
   nothing until they pass.

2. **Choose the version** by [semantic versioning](https://semver.org): a
   configuration file that worked keeps working within a major version, so
   a key that is removed or changes meaning needs a new major version (or,
   before 1.0, a new minor version and a `Deprecated` entry first).

3. **Update the files that name the version**, in one commit:
   - `version` in `Cargo.toml` (`[workspace.package]`), then `cargo check`
     to update `Cargo.lock`;
   - the image tag in `deploy/kubernetes/paapeos.yaml` and
     `deploy/compose/compose.yaml`;
   - the archive name in [Install without a registry](install-offline.md);
   - `CHANGELOG.md`: rename `[Unreleased]` to `[X.Y.Z] - YYYY-MM-DD`, add an
     empty `[Unreleased]` above it, and update the comparison links at the
     bottom. The release notes are this section, so write it for people;
     the release fails when the section is missing or empty.

   A test (`crates/paaped/tests/deploy_manifests.rs`) fails when a manifest
   or the offline guide names another version than the crate.

4. **Run the checks** locally:

   ```sh
   cargo fmt --all -- --check
   cargo clippy --workspace --all-targets --locked -- -D warnings
   cargo test --workspace --locked
   RUSTDOCFLAGS="-D warnings" cargo doc --workspace --no-deps --locked
   cargo deny --all-features --locked check      # cargo install cargo-deny --locked
   ```

5. **Tag and push**:

   ```sh
   git tag -a vX.Y.Z -m "paapeOS X.Y.Z"
   git push origin main vX.Y.Z
   ```

The release workflow (`.github/workflows/release.yml`) refuses a tag that
does not match the crate version or has no section in `CHANGELOG.md`, runs
the CI checks, then:

- builds static `paaped` binaries (`paaped-amd64`, `paaped-arm64`, musl);
- builds the `paapeos` command as `paapeos-X.Y.Z-<target>.tar.gz` for
  `x86_64`/`aarch64-unknown-linux-musl` and `x86_64`/`aarch64-apple-darwin`,
  and `paapeos-X.Y.Z-x86_64-pc-windows-msvc.zip`, and the machine agent the
  same way, as `paapeos-agent-X.Y.Z-<target>.tar.gz` and `.zip`, for
  `aarch64-linux-android` too;
- packs the same Linux binaries as Debian packages, `paapeos`,
  `paapeos-server` and `paapeos-agent` (`packaging/debian/build.sh`), and
  installs them on Debian and Ubuntu before publishing; packs them again as
  RPM packages (`packaging/rpm/build.sh`) and installs those on Fedora and
  Rocky Linux;
- builds the agent's MSI with the WiX Toolset 3.14
  (`packaging/windows/paapeos-agent.wxs`), installs it on Windows and removes
  it again;
- pushes the multi-architecture image `ghcr.io/<owner>/paapeos:X.Y.Z` (and
  `latest`) with an SBOM and build provenance (`mode=max`), and signs it with
  cosign, keyless;
- copies the pushed image into `paapeos-image-X.Y.Z-amd64.tar` and
  `-arm64.tar` for offline installs;
- writes the winget manifest of the MSI (`paapeOS.Agent*.yaml`) and the
  Homebrew formulas (`paapeos.rb`, `paapeos-agent.rb`) with `paapeos-release`,
  from the sums of the files they name, in a job of its own with read
  access only, no signing token and no cache;
- writes `SHA256SUMS` over every file and signs it in Rekor v1
  (`SHA256SUMS.sigstore.json`), in a job that only downloads, sums, signs
  and uploads: no cargo and no cache where the signing token can be asked
  for (`crates/paapeos-release/tests/workflow.rs` holds that rule);
- publishes the GitHub release with those files and `config.example.toml`,
  and the notes from the version's `CHANGELOG.md` section with the image
  digest.

Each job has only the permissions it needs: `packages: write` only where
the image is pushed, `id-token: write` only where something is signed,
`contents: write` only where the release is created. How users check all of this is in
[Verify a release](verify-a-release.md).

6. **Check the release**: follow [Verify a release](verify-a-release.md)
   once, for the image and for `SHA256SUMS`.

7. **Package managers, if you keep them**: the release's
   `paapeOS.Agent.yaml`, `paapeOS.Agent.installer.yaml` and
   `paapeOS.Agent.locale.en-US.yaml` go to a pull request on
   `microsoft/winget-pkgs` under `manifests/p/paapeOS/Agent/X.Y.Z/`;
   `paapeos.rb` and `paapeos-agent.rb` go to the `Formula/` directory of a
   tap. The workflow writes them and never publishes them.

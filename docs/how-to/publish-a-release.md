# How to publish a release (maintainers)

A release is a tag `vX.Y.Z` on `main`. The release workflow builds and
publishes everything from it; nothing is published from branches.

1. **Make sure `main` is green**: the `ci` workflow passed on the commit you
   will tag (format, lint, tests, documentation, MSRV, macOS and Windows).
   The release workflow runs the tests again but does not wait for CI.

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
     bottom.

   A test (`crates/paaped/tests/deploy_manifests.rs`) fails when a manifest
   or the offline guide names another version than the crate.

4. **Run the checks** locally:

   ```sh
   cargo fmt --all -- --check
   cargo clippy --workspace --all-targets --locked -- -D warnings
   cargo test --workspace --locked
   RUSTDOCFLAGS="-D warnings" cargo doc --workspace --no-deps --locked
   ```

5. **Tag and push**:

   ```sh
   git tag -a vX.Y.Z -m "paapeOS X.Y.Z"
   git push origin main vX.Y.Z
   ```

The release workflow (`.github/workflows/release.yml`) refuses a tag that
does not match the crate version, then tests, builds static `paaped`
binaries for amd64 and arm64, pushes the multi-architecture image
`ghcr.io/<owner>/paapeos:X.Y.Z` (and `latest`), exports the image archives
for offline installs, and publishes the GitHub release with the binaries,
the archives, `config.example.toml` and `SHA256SUMS`.

6. **Write the release notes** from the version's `CHANGELOG.md` section
   (the generated notes only list commits).

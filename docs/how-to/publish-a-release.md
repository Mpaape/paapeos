# How to publish a release (maintainers)

A release is a tag `vX.Y.Z` on `main`. The release workflow builds and
publishes everything from it; nothing is published from branches. A tag
`android-vX.Y.Z` releases [the Android client
alone](#the-android-client-alone).

## Once: where the keys that sign are kept

The workflow file of any pushed branch can read the secrets of the
repository. So the two keys below are secrets of an **environment**, which
only the tags of a release reach. Make both environments before you set a
secret:

```sh
for environment in android-signing repository-signing; do
  gh api -X PUT "repos/{owner}/{repo}/environments/$environment" \
    -F 'deployment_branch_policy[protected_branches]=false' \
    -F 'deployment_branch_policy[custom_branch_policies]=true'
  for tags in 'v*' 'android-v*'; do
    gh api -X POST "repos/{owner}/{repo}/environments/$environment/deployment-branch-policies" \
      -f name="$tags" -f type=tag
  done
done
```

Settings > Environments shows the two, each with "Selected branches and tags"
and those two rules for tags. Whoever may push such a tag still reaches the
keys: a ruleset for tags says who that is.

**If the repository has the secrets already**, move them in this order. GitHub
never shows a secret again, so what you set comes from the copy you kept:

1. Make the environments, as above.
2. Check that the kept file opens and is the right key: `keytool -list -v
   -keystore paapeos-android.p12 -alias paapeos` asks for the password and
   prints the SHA-256 that the notes of the releases name.
3. Set the secrets in the environment, with the commands of [the key of the
   Android packages](#the-key-of-the-android-packages).
4. `gh secret list --env android-signing` names the three. Only then delete
   the repository's: `gh secret delete ANDROID_KEYSTORE_BASE64`, and the same
   for `ANDROID_KEYSTORE_PASSWORD` and `ANDROID_KEY_ALIAS`.

A job with an environment reads the repository's secrets too, so a release
made before the last step still signs.

## Once: the key of the package repositories

The APT and DNF repositories ([install from
them](install-on-debian.md#from-the-package-repository)) are signed with an
OpenPGP key of the project, which only the owner makes. Without it a release
is published as usual, with no repositories.

1. On a computer of yours, make an RSA 4096 key that only signs, without a
   passphrase (the workflow signs with nobody there to type one), in a
   keyring of its own:

   ```sh
   export GNUPGHOME=$(mktemp -d)
   gpg --batch --pinentry-mode loopback --passphrase '' \
     --quick-generate-key 'paapeOS packages <packages@example.org>' rsa4096 sign never
   gpg --armor --export-secret-keys > paapeos-repository.key
   ```

2. **Keep a backup** of `paapeos-repository.key` offline, encrypted (a
   password manager, or a drive kept away). Every installed source trusts
   this key and no other: if it is lost, each of them stops receiving updates
   until its owner fetches the new public key by hand, and whoever takes it
   can sign packages those machines accept.

3. Give it to the release workflow, in [its
   environment](#once-where-the-keys-that-sign-are-kept), then delete the copy
   and the keyring:

   ```sh
   gh secret set PAAPEOS_REPO_SIGNING_KEY --env repository-signing < paapeos-repository.key
   rm -r paapeos-repository.key "$GNUPGHOME"; unset GNUPGHOME
   ```

The public key is exported from it by each release and served as
`paapeos.asc`; it is not committed.

## Each release

1. **Make sure `main` is green**: the `ci` workflow passed on the commit you
   will tag (format, lint, tests, doc-tests, documentation, cargo-deny,
   minimum Rust, the builds on Linux and Windows; macOS is tried once a week).
   A tag may follow the merge at once: the release waits for that very run, and
   signs and publishes nothing before it passed. When `main` has no run of the
   commit, or it was cancelled, the release runs the same checks itself.

   **No release goes out before its Android client was opened on an Android.**
   The job `Android client on a telephone` runs on the pull request of the
   release, and `main` does not run it again: merge that pull request only when
   it is green, and look at its pictures before you tag: the artifacts `telephone-android-36` and `telephone-android-37.2`. See
   [what is walked](#the-android-client-on-a-telephone).

2. **Choose the version** by [semantic versioning](https://semver.org): a
   configuration file that worked keeps working within a major version, so
   a key that is removed or changes meaning needs a new major version (or,
   before 1.0, a new minor version and a `Deprecated` entry first).

   A version with a `-`, such as `1.0.0-rc.1`, is a **pre-release**: all of it
   is built, signed and published, marked as one, and nothing takes it for the
   newest. Servers go on reading the index of the latest release, the image
   tag `latest` does not move, and the package repositories keep the newest
   full release. Leave it out of the Homebrew tap and of winget too.

3. **Update the files that name the version**, in one commit:
   - `version` in `Cargo.toml` (`[workspace.package]`), then `cargo check`
     to update `Cargo.lock`;
   - the image tag in `deploy/kubernetes/paapeos.yaml` and
     `deploy/compose/compose.yaml`;
   - the archive name in [Install without a registry](install-offline.md);
   - `packaging/android/version-codes.txt`: a line with the version and its
     Android version code, by the rule at the top of that file;
   - `CHANGELOG.md`: rename `[Unreleased]` to `[X.Y.Z] - YYYY-MM-DD`, add an
     empty `[Unreleased]` above it, and update the comparison links at the
     bottom. The release notes are this section, so write it for people;
     the release fails when the section is missing or empty.

   An example app (`examples/widgets`, `examples/apps`) whose
   `paapeos-app.toml` changed since the last release needs a higher
   `app.version`: see [the update index](#when-the-update-index-is-refused).

   A test (`crates/paaped/tests/deploy_manifests.rs`) fails when a manifest
   or the offline guide names another version than the crate, and one of
   `paapeos-cli` when the version has no Android version code.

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
does not match the crate version or has no section in `CHANGELOG.md`. While
the CI checks of the commit end, it builds; after they passed, it signs and
publishes:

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
- builds the desktop client as `paapeos-desktop-X.Y.Z-<target>.tar.gz` for
  `x86_64-unknown-linux-gnu` (on Ubuntu 22.04, for its older glibc) and
  `x86_64`/`aarch64-apple-darwin`, and
  `paapeos-desktop-X.Y.Z-x86_64-pc-windows-msvc.zip`; packs the Windows one
  as an MSI too (`packaging/windows/build-desktop.sh`), then installs it,
  starts it from the Start menu and removes it
  (`packaging/windows/test-desktop.ps1`). Nothing here is signed by Microsoft
  or Apple;
- builds the Android client as `paapeos-android-X.Y.Z-arm64-v8a.apk` and
  `-x86_64.apk` (`packaging/android/build.sh`), and signs them in another job
  that builds nothing (`packaging/android/sign.sh`), with
  [the project's key](#the-key-of-the-android-packages); without that key the
  release has no Android package, and its notes say so;
- builds the television's module once, as `paapeos-tv-module-X.Y.Z.zip`
  (`packaging/tv/build.sh`: the modules, the page, the pictures and the Android
  host; the same tree gives the same bytes), and from that file the Android TV
  application with no server in it (`packaging/android-tv/build.sh`), signed in
  the same job as the phone's, `paapeos-android-tv-X.Y.Z.apk`. The package of a
  Samsung television is made by its owner, from the module file;
- pushes the multi-architecture image `ghcr.io/<owner>/paapeos:X.Y.Z` (and
  `latest`, but for a pre-release) with an SBOM and build provenance (`mode=max`), and signs it with
  cosign, keyless;
- copies the pushed image into `paapeos-image-X.Y.Z-amd64.tar` and
  `-arm64.tar` for offline installs;
- with the secret `PAAPEOS_REPO_SIGNING_KEY`, indexes the Debian and RPM
  packages and signs the indexes (`packaging/repo/build.sh`), as
  `paapeos-repositories-X.Y.Z.tar.gz`, in a job with no cargo and no cache;
  without it, says so in a notice and goes on;
- writes the winget manifests of the two MSIs (`paapeOS.Agent*.yaml`,
  `paapeOS.Desktop*.yaml`) and the Homebrew formulas (`paapeos.rb`,
  `paapeos-agent.rb`, `paapeos-desktop.rb`) with `paapeos-release`,
  from the sums of the files they name, in a job of its own with read
  access only, no signing token and no cache;
- writes [the update index](../reference/update-index.md#the-projects-index),
  `index.json`, and `app-<id>-<version>.toml` for each app whose version is
  new, with `paapeos-index`, in the same job: it takes the index of the latest
  release, checked against that release's signed `SHA256SUMS`, so that no
  version goes down;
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

### macOS may be missing

The programs of macOS, the `x86_64`/`aarch64-apple-darwin` archives above, are
built by a workflow of their own (`.github/workflows/macos-programs.yml`),
called by the release as the job `macOS`. No job waits for it, and a failure
of it is not one of the release. The release takes the archives that are
ready when the job `winget and Homebrew files` gathers them; one that ends
later is left out, and cannot be added to a release already published: the
next release has it. Then:

- the release notes say that the version has no macOS programs, or only some
  of them;
- `index.json` lists no platform without a file;
- `paapeos.rb` and `paapeos-agent.rb` cover macOS only when the program has
  both of its archives, and `paapeos-desktop.rb`, for macOS alone, is written
  only then;
- the one-line installer says on a Mac that the release has no archive for it,
  and changes nothing.

To see why one is missing, open the job `macOS` in the run of the tag.

To try the desktop client's installer before a release:
`gh workflow run live.yml --ref <branch> -f only=desktop/msi`.

6. **Check the release**: follow [Verify a release](verify-a-release.md)
   once, for the image and for `SHA256SUMS`.

7. **Check the package repositories**, when the release has them. The
   release starts the `pages` workflow on `main` once it is published: it verifies
   `SHA256SUMS`, puts the packages of the newest release beside their signed
   indexes and deploys them with the site (`gh run list --workflow pages`).
   If it did not start, run it by hand: `gh workflow run pages.yml`. To try
   the repositories before a release, without the project's key:
   `gh workflow run live.yml --ref <branch> -f only=packages/repo`.

8. **Package managers, if you keep them**: the release's
   `paapeOS.Agent.yaml`, `paapeOS.Agent.installer.yaml` and
   `paapeOS.Agent.locale.en-US.yaml` go to a pull request on
   `microsoft/winget-pkgs` under `manifests/p/paapeOS/Agent/X.Y.Z/`, and the
   three `paapeOS.Desktop*` files to another under
   `manifests/p/paapeOS/Desktop/X.Y.Z/`. Put the three of each in a directory
   of their own and check it first, on Windows: `winget validate --manifest
   <directory>` (the script `desktop/msi` above does it for the desktop's).
   `paapeos.rb`, `paapeos-agent.rb` and `paapeos-desktop.rb` go to the
   `Formula/` directory of a tap. The workflow writes them and never publishes
   them.

## The Android client alone

A tag `android-vX.Y.Z` on `main` builds, signs and publishes only the
Android client. Its release still carries the whole `index.json`, with every
other entry as the release before had it, because servers read the index of
the latest release.

**A full release that can read it comes first.** A server older than that
refuses an index whose `release` is not `v<version>`. While a release of the
Android client is the latest, such a server says so to its operators, keeps
what it last read and is told of nothing newer, its own next version
included; it recovers with the next full release. So the workflow refuses the
tag until the newest full release has the code that reads it
(`Tag::Program` in `crates/paapeos-provenance/src/lib.rs`).

1. **Choose the version.** It must be above the one of the entry `android`
   in the latest `index.json`, and the next full release must be above it:
   with the same version, that release would publish other files under it and
   the index is [refused](#when-the-update-index-is-refused). The new client
   works with servers from `X.Y.0` on, so a new minor version is held back
   until the server has it too. It has no pre-releases: servers read it only
   as the latest release, so a tag with a `-` in its version is refused.

2. **Commit its line** in `packaging/android/version-codes.txt`, by the rule
   at the top of that file, and get it to `main`. Nothing signs a version
   without its line. `Cargo.toml` stays as it is. Write what changed under
   `[Unreleased]` in `CHANGELOG.md`: the notes of the release link to it.

3. **Tag and push**, when no other release is running (each one starts from
   the index of the one before):

   ```sh
   git tag -a android-vX.Y.Z -m "paapeOS for Android X.Y.Z"
   git push origin android-vX.Y.Z
   ```

The workflow runs the same checks as for any release, then publishes "paapeOS
for Android X.Y.Z" with the two packages, `index.json` and the signed
`SHA256SUMS`. Without [the key](#the-key-of-the-android-packages) it fails.
An app of `examples/` that changed waits for the next full release. The site's
package repositories stay those of the newest full release.

## The Android client on a telephone

The script [`android/phone`](https://github.com/Mpaape/paapeos/blob/main/.github/live/android/phone.sh)
opens the release package on an emulated telephone, in Portuguese, and does
what its owner does, by touch and keyboard: the first start, the server's
address, the certificate of the server's own authority by the steps of the
guide, a wrong password and the right one, the offer of two-step verification,
closing it and opening it again, going back, turning it on its side, the dark
theme, no network and the network again, turning the two steps on from the
settings, signing out, the link of the server's page, a newer version told
before signing in, a wrong code and the right one, the keyboard on the smallest
screen, and the update over the release before. The server is the one
of the same commit, over https. A step that does not come to what a person
expects fails, and says which.

It is a job of `ci.yml` on two Androids: 16, with the web view it came with
(133), and 17 (149), and takes about a quarter of an hour. It runs on the pull
request of a release, whose branch is called `join/<version>` or
`release/<version>`, and by hand; no other push or pull request asks for it.
A tag whose commit `main` did not check runs it too. By hand:

```sh
gh workflow run live.yml --ref <branch> -f only=android/phone
git push origin HEAD:live/android/phone/<task>
```

It leaves a picture of each step, what the client wrote to the log and the
server's own. Nothing is tried twice. When the emulator itself ends, the job
fails, says that it was not the client, and keeps where the emulator was in
`emulator-ended.log`. It signs with a key made up for the run, so what it cannot say is
that the release's own key is the one of the package people have: `sign.sh`
reads the certificate, and the notes name it. It is x86-64: the package for ARM
is built from the same code and is not opened. A telephone's maker may change
Android: what depends on that is seen on that telephone alone.

## When the update index is refused

The job `winget and Homebrew files` stops, before anything is published, when
the new index would break [the rules of the one before](../reference/update-index.md#a-newer-index):

- **`<manifest>: not the manifest published as <id> <version>: raise
  app.version`**: the manifest changed and its version did not. Raise
  `app.version` in that file.
- **`... is lower than <version>, which was already published`**: the
  release, or an app, has a version below the published one.
- **`... are not the ones published as <version>`**: other files under a
  published version, as when the tag of a release already published is built
  again. Release a new version.
- **`app.paapeos ... must be ">=a" or ">=a, <b"`**: the index cannot say
  any other requirement.
- **`... make a full release first`**: a release of the Android client alone
  has no index before it to carry over.

A refusal means a new commit and a new tag. A failure to download or verify
the previous index stops the release too (only "not found" counts as the
first index): run the job again.

## After each release: the Homebrew tap

The repository is its own tap ([install](../reference/install.md)), and
`Formula/` is what `brew` reads. `main` accepts only pull requests and Actions
may not open them here, so copy the release's formulas by hand:

```sh
git switch -c chore/formulas-X.Y.Z origin/main
gh release download vX.Y.Z --pattern '*.rb' --dir Formula --clobber
git add Formula
git commit -m "chore(release): Homebrew formulas of X.Y.Z"
git push -u origin HEAD
gh pr create --fill
```

When the release [lacks macOS programs](#macos-may-be-missing), a formula
without `on_macos` would take macOS out of the tap: leave that file of
`Formula/` as it is, on the version before (for Linux too), and the check
below passes.

The pull request is checked like any other. `gh workflow run live.yml --ref
chore/formulas-X.Y.Z -f only=packages/tap` installs the formulas on macOS
before you merge it.

## The key of the Android packages

Android installs a package over another only when the same key signed both. So
the project has one key, made once and kept for as long as the application
lives.

1. Make it, on a computer you trust, with a JDK. It asks for a password:

   ```sh
   keytool -genkeypair -storetype PKCS12 -keystore paapeos-android.p12 \
     -alias paapeos -keyalg RSA -keysize 4096 -validity 10000 -dname "CN=paapeOS"
   ```

2. Give it to the release workflow as three secrets of [its
   environment](#once-where-the-keys-that-sign-are-kept) (the last two
   commands ask for the value):

   ```sh
   base64 -w0 paapeos-android.p12 | gh secret set ANDROID_KEYSTORE_BASE64 --env android-signing
   gh secret set ANDROID_KEYSTORE_PASSWORD --env android-signing
   gh secret set ANDROID_KEY_ALIAS --env android-signing      # paapeos
   ```

   On macOS, `base64 -i paapeos-android.p12` takes the place of the first
   command.

3. **Keep a copy of the file and its password offline**, in two places.
   GitHub never shows a secret again. Without the key no package can be
   installed over the ones people have: everyone would have to remove the
   application, and sign in again, to install the next one.

4. Write down the SHA-256 of its certificate, and compare it with the one in
   the notes of the first release (the same digits, there in lower case and
   without the colons):

   ```sh
   keytool -list -v -keystore paapeos-android.p12 -alias paapeos | grep SHA256:
   ```

Pull requests run the same two scripts with a key made up for the run (the
job `release package for Android` of `ci.yml`), so they need no secret.
`gh workflow run live.yml --ref <branch> -f only=android/release` does it for
a branch. The Android TV package has the same: the job `television packages`,
and `only=tv/packages`.

# How to verify a release

Every release is built by the release workflow
(`.github/workflows/release.yml`) from a tag `vX.Y.Z`, after the same checks
as CI. A release of the Android client alone has a tag `android-vX.Y.Z` and
only the Android packages, `index.json` and `SHA256SUMS`. A release publishes
these things you can check before you run them:

| What | How it is protected |
|---|---|
| Release files (`paaped-*`, `paapeos-*.tar.gz`/`.zip` and `paapeos-agent-*.tar.gz`/`.zip`, `paapeos-desktop-*.tar.gz`/`.zip`, the `.deb` and `.rpm` packages, `paapeos-agent-*.msi` and `paapeos-desktop-*.msi`, `paapeos-android-*.apk`, `paapeos-image-*.tar`, the signed package indexes `paapeos-repositories-*.tar.gz`, the winget manifests `paapeOS.*.yaml`, the Homebrew formulas `*.rb`, the update index `index.json` and the app manifests `app-*.toml`, `config.example.toml`) | listed in `SHA256SUMS`, which is signed with [cosign](https://docs.sigstore.dev) (`SHA256SUMS.sigstore.json`) |
| Android packages (`paapeos-android-*.apk`) | listed in `SHA256SUMS`, and signed with the project's own key, which Android checks at every update |
| Container image `ghcr.io/<owner>/paapeos:X.Y.Z` (owner in lower case) | signed with cosign, with an SBOM (SPDX) and SLSA build provenance attached |
| Release notes | the version's section of `CHANGELOG.md` and the image digest |

A release may lack the programs of macOS (the `*-apple-darwin.tar.gz` files,
and with them the macOS parts of the formulas and `paapeos-desktop.rb`); its
notes say so.

But for the Android packages, the signatures are *keyless*: there is no key to download. Sigstore issues a
short-lived certificate to the release workflow through GitHub's OIDC
provider and records the signature in its public transparency log (Rekor).
Verifying checks that the file or image was signed by **that workflow, in
that repository, for that tag**, and nothing else.

You need [cosign](https://docs.sigstore.dev/cosign/system_config/installation/)
3 or newer for the signatures, and Docker with Buildx to read the SBOM and
the provenance. Set `REPO` to the repository that publishes paapeOS, as
GitHub spells it (`Owner/paapeos`), and `X.Y.Z` to the version.

Two names come from the repository, and they are spelt differently:

- The certificate identity keeps the repository name **exactly as GitHub
  spells it**, upper-case letters included, and `--certificate-identity`
  compares it byte for byte.
- The image name is **all lower-case**, because image references only allow
  lower-case letters: the release workflow pushes to
  `ghcr.io/<owner, lower-cased>/paapeos`.

```sh
REPO=Owner/paapeos      # exact spelling, used in the identity
VERSION=X.Y.Z
IMAGE="ghcr.io/$(printf '%s' "$REPO" | tr '[:upper:]' '[:lower:]')"
IDENTITY="https://github.com/$REPO/.github/workflows/release.yml@refs/tags/v$VERSION"
ISSUER="https://token.actions.githubusercontent.com"
```

For a release of the Android client alone, the identity ends in its own tag:

```sh
IDENTITY="https://github.com/$REPO/.github/workflows/release.yml@refs/tags/android-v$VERSION"
```

What was signed for one tag does not verify with the identity of the other,
even at the same version.

## Check downloaded files

1. Download `SHA256SUMS`, `SHA256SUMS.sigstore.json` and the files you want
   from the release page into one directory.

2. Check that `SHA256SUMS` was signed by the release workflow:

   ```sh
   cosign verify-blob SHA256SUMS \
     --bundle SHA256SUMS.sigstore.json \
     --certificate-identity "$IDENTITY" \
     --certificate-oidc-issuer "$ISSUER"
   ```

   It prints `Verified OK`. Anything else means the file was changed or was
   not signed by that workflow: do not use the release.

3. Check the files against it:

   ```sh
   sha256sum --check --ignore-missing SHA256SUMS      # Linux
   shasum -a 256 --check --ignore-missing SHA256SUMS  # macOS
   ```

   On Windows, compare `Get-FileHash paapeos-X.Y.Z-x86_64-pc-windows-msvc.zip`
   with its line in `SHA256SUMS`.

The programs and the `.msi` files carry no signature of Microsoft's or
Apple's kind: Windows says the publisher is unknown and macOS that it cannot
check the program. The signed `SHA256SUMS` above is what proves them.

A paapeOS server does steps 2 and 3 itself before it serves the one-line
installers (`/install`, `/install.ps1`): see
[installing on each system](../reference/install.md).

## Check the update index

[`index.json`](../reference/update-index.md#the-projects-index) says in
`release` which tag published it. Check it, with that release's
`SHA256SUMS`, as above: `sha256sum --check --ignore-missing SHA256SUMS`
must say `index.json: OK`. A paapeOS server accepts the project's index only
then. The addresses of its files point at the release that published each
one, which for an app or program that did not change is an earlier release,
with its own `SHA256SUMS`.

## Check an Android package

Check it with `SHA256SUMS` as above. To see which key signed it, with the
Android SDK's build tools:

```sh
apksigner verify --print-certs paapeos-android-X.Y.Z-arm64-v8a.apk
```

It prints the SHA-256 digest of the certificate, which is the one in the
release notes and the same in every release. Once the application is
installed, Android itself refuses an update signed with another key.

## Check the container image

1. Check the signature. Prefer the digest from the release notes (`@sha256:...`)
   to the tag, since a tag can be moved:

   ```sh
   cosign verify "$IMAGE:$VERSION" \
     --certificate-identity "$IDENTITY" \
     --certificate-oidc-issuer "$ISSUER"
   ```

   cosign prints the verified claims as JSON and exits with 0.

2. Read the SBOM, the list of everything in the image:

   ```sh
   docker buildx imagetools inspect "$IMAGE:$VERSION" \
     --format '{{ json (index .SBOM "linux/amd64").SPDX }}'
   ```

3. Read the provenance, how and from what the image was built (the
   repository, the commit, the workflow and its parameters):

   ```sh
   docker buildx imagetools inspect "$IMAGE:$VERSION" \
     --format '{{ json (index .Provenance "linux/amd64").SLSA }}'
   ```

## Check an offline image archive

`paapeos-image-X.Y.Z-<arch>.tar` is copied from the image that was pushed and
signed, not built again, so it holds the same configuration and layers as
the platform image in the registry. Check it with `SHA256SUMS` as above
before `docker load` or `ctr images import`.

## In a cluster

To refuse unsigned images in Kubernetes, use an admission policy that runs
the same check, such as the Sigstore
[policy-controller](https://docs.sigstore.dev/policy-controller/overview/)
or Kyverno's `verifyImages`, with the identity and issuer above (a regular
expression on the identity, such as
`^https://github\.com/Owner/paapeos/\.github/workflows/release\.yml@refs/tags/v`,
accepts every release). Write the owner in the identity with the same case
as `REPO`, and the image pattern (`ghcr.io/owner/paapeos*`) in lower case.

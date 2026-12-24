# How to publish an app from your own repository

An app lives in a repository of its own and releases itself there
([ADR 67](../adr/0067-apps-live-in-repositories-of-their-own.md)): a tag
builds it, writes its index and publishes both, and a paapeOS server that
has the index offers the app and tells when a newer version is out. No
paapeOS server takes part in the release.

This guide takes a repository made by `paapeos app new notes`
([write an app from zero](write-an-app-from-zero.md)) and hosted on GitHub,
which is what its workflows are written for. The test
`crates/paaped/tests/app_sdk_end_to_end.rs` follows it, from an empty
directory to the second version on a real server, with the steps of `ci.yml`
and of the release job run from their files and a local directory in the
place of GitHub. It does not build the container image, nor the programs for
both architectures.

## 1. Push the repository

```sh
cd notes
cargo test                 # writes Cargo.lock
git init -b main
git add .
git commit -m "feat: start the app"
git remote add origin https://github.com/OWNER/notes.git
git push -u origin main
```

`.github/workflows/ci.yml` now runs format, lints and tests, then downloads
the `paapeos` command of the release the app was made with, checks it
against that release's `SHA256SUMS`, and runs `paapeos app validate` and
`paapeos app check` against the started program. Its only token is the
host's own.

The command is named twice in the workflows (`PAAPEOS_VERSION`) and the SDK
once in `Cargo.toml` (`tag`): raise the three together.

## 2. Tag a version

1. Set the version in `paapeos-app.toml` and `Cargo.toml`.
2. In `CHANGELOG.md`, move what is under `[Unreleased]` into
   `## [0.1.0] - YYYY-MM-DD`: it becomes the notes of the release.
3. Run `cargo test` and commit, `Cargo.lock` included.
4. Tag and push:

```sh
git tag v0.1.0
git push origin v0.1.0
```

`.github/workflows/release.yml` refuses a tag that is not the manifest's
version or has no section in the changelog. Otherwise it:

- builds the program, static, for x86_64 and aarch64 Linux;
- writes the index with
  [`paapeos app index`](../reference/update-index.md#making-the-index-of-your-own-app),
  from the one of the release before: any other app listed there is kept, and
  a version that is not newer is refused;
- pushes the container image to `ghcr.io/OWNER/notes`, by the app's id
  whatever the repository is called;
- publishes the release with the programs, `index.json`,
  `app-notes-0.1.0.toml` and `SHA256SUMS`.

A package on `ghcr.io` starts private: make it public in its settings for a
server to pull it without signing in.

## 3. Run it

`deploy/compose.yaml` of the repository is an example: copy it to where the
app runs, set the owner in the image's name and the address there, and create the file of the
secret, empty for now. The app refuses every call until the secret is in it.

## 4. Add the index to the server

As an operator, with `[app_platform]` and `[updates]` on
([install apps from an index](install-apps-from-an-index.md)):

```sh
paapeos updates index add https://github.com/OWNER/notes/releases/latest/download/index.json
paapeos updates
```

The index's id is the app's.

## 5. Install it

Allow the app's address (`[app_platform] allowed_hosts`) and give it with
the installation:

```sh
paapeos updates install notes notes --endpoint http://192.0.2.40:8080
```

Write the secret it prints into the file the app reads. Nothing is granted
until you grant it. See what the app asks for, then grant what you choose;
the app that `paapeos app new` writes asks for two actions:

```sh
paapeos app show notes
paapeos app update notes --grant-action wave --grant-action unwave
```

## 6. Take a newer version

Release it as in step 2, with the version raised. The server offers it after
it next reads the index, and with `[updates] apply = true` one command takes
its manifest:

```sh
paapeos updates scan        # read it now; else within twelve hours
paapeos updates show app:apps/notes/notes
paapeos updates apply app:apps/notes/notes
```

What was granted and is still asked for stays granted. Updating the program
that runs is yours to do.

## A private repository

The workflows run in a private repository, but its release files can only be
downloaded with a credential, and **paapeOS sends none** when it reads an
index: `index add` fails. Until it can, publish the index somewhere a server
can read it (any static host over HTTPS, with `--base` changed to that
address in the workflow), or keep the repository public. The workflow itself
reads the previous `index.json` with its own token, so its check that the
version is newer holds in a private repository too.

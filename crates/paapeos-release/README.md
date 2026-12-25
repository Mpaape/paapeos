# paapeos-release

Writes the files a release publishes for package managers, from the
release's `SHA256SUMS` ([ADR 43](../../docs/adr/0043-installers.md)):

- the **winget** manifests of the agent's and the desktop program's MSI (version, installer and
  `en-US` locale files, schema 1.6), to submit to `winget-pkgs`;
- the **Homebrew** formulas `paapeos.rb` and `paapeos-agent.rb`, for macOS
  and Linux on Intel and ARM, and `paapeos-desktop.rb`, for macOS, to copy
  into a tap. A release without the macOS archives has the Linux parts alone
  and no desktop formula.

It is run by `.github/workflows/release.yml`, in the job `manifests`, which
has no signing token and no cache (its test `tests/workflow.rs` keeps cargo
out of every job that can sign), and never shipped:

```sh
cargo run -p paapeos-release -- --release 0.12.0 --repository Owner/paapeos --sums SHA256SUMS --out dist
```

Every URL and checksum comes from the arguments and the sums file; a file
the release lacks is never guessed: it is an error, but for the macOS
archives, which a release does not wait for.

## The update index

A second program, `paapeos-index`, writes the release's `index.json`
([ADR 59](../../docs/adr/0059-updates-of-apps-and-programs.md),
[format](../../docs/reference/update-index.md)): one entry per program of the
release and per app of the repository, and `app-<id>-<version>.toml` for each
app whose version is new. It sizes and sums the files itself, and refuses to
lower a version of the previous index or to publish other files under one.

```sh
cargo run -p paapeos-release --bin paapeos-index -- --release 0.14.0 --tag v0.14.0 \
  --repository Owner/paapeos --dist dist --apps examples/widgets --apps examples/apps \
  --previous previous/index.json --out manifests
```

`--previous` is the index of the release before, already checked against its
signed `SHA256SUMS`; it is left out only for the first index.

With `--tag android-v0.14.1` it writes the index of a release of the Android
client alone: `--previous` is then required, and every entry but `android` is
the previous one.

## The television's module file

A third program, `paapeos-tv-module`, writes `paapeos-tv-module-<version>.zip`,
which `paapeos tv pack` and `pack-android` make packages from: the page, the
host of Android TV and the licences of this repository, both modules as
`wasm-bindgen` wrote them, and the pictures, rendered from
`crates/paapeos-tv/art`. The same files give the same bytes.
`packaging/tv/build.sh` builds the modules and runs it.

## The application's icon

A fourth program, `paapeos-icons`, writes every file of the application's
icon from its one drawing, `crates/paapeos-web/assets/icon.svg`: the sizes
the web interface and the desktop program take, the one a launcher cuts its
own shape from, the two layers of Android's icon (the letter inside the
circle every launcher keeps, and the shape alone for a launcher of one
colour) and the site's. Run it after the drawing changes and commit what it
wrote; `tests/icon.rs` fails otherwise. The television's packages take the
same drawing when the module file is written.

```sh
cargo run -p paapeos-release --bin paapeos-icons
```

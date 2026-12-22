# paapeos-release

Writes the files a release publishes for package managers, from the
release's `SHA256SUMS` ([ADR 43](../../docs/adr/0043-installers.md)):

- the **winget** manifests of the agent's and the desktop program's MSI (version, installer and
  `en-US` locale files, schema 1.6), to submit to `winget-pkgs`;
- the **Homebrew** formulas `paapeos.rb` and `paapeos-agent.rb`, for macOS
  and Linux on Intel and ARM, and `paapeos-desktop.rb`, for macOS, to copy
  into a tap.

It is run by `.github/workflows/release.yml`, in the job `manifests`, which
has no signing token and no cache (its test `tests/workflow.rs` keeps cargo
out of every job that can sign), and never shipped:

```sh
cargo run -p paapeos-release -- --release 0.12.0 --repository Owner/paapeos --sums SHA256SUMS --out dist
```

Every URL and checksum comes from the arguments and the sums file; a file
the release lacks is an error, never a guess.

## What and why

<!-- What this changes, and the problem it solves. Link the issue: "Closes #123". -->

## How it was tested

<!-- Tests added or changed; what you ran by hand. -->

## Checklist

- [ ] `cargo fmt --all -- --check`
- [ ] `cargo clippy --workspace --all-targets --locked -- -D warnings`
- [ ] `cargo test --workspace --locked` (doc-tests included)
- [ ] `RUSTDOCFLAGS="-D warnings" cargo doc --workspace --no-deps --locked`
- [ ] Every new public item is documented (summary, details, `# Errors`, `# Panics`, an example for main items)
- [ ] Texts a person reads are in `locales/en.toml`, `es.toml` and `pt.toml`
- [ ] Docs updated where behaviour changed (`docs/`, the API, MCP or configuration reference)
- [ ] An entry under `[Unreleased]` in `CHANGELOG.md`
- [ ] Commit messages follow Conventional Commits
- [ ] No real names, addresses, domains or secrets in code, tests or examples

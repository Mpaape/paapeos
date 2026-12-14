# Contributing

```sh
cargo fmt --all
cargo clippy --workspace --all-targets -- -D warnings
cargo test --workspace
RUSTDOCFLAGS="-D warnings" cargo doc --workspace --no-deps
```

The oldest supported Rust is the `rust-version` in `Cargo.toml` (1.88, what the locked dependencies need); CI checks it.

- Read [docs/architecture.md](docs/architecture.md) first: it says where a change belongs.
- Parsing of provider responses lives in pure functions with tests. No test needs a network.
- `paapeos-core` is the public API every client builds on, and lints deny any undocumented public item in it. Give each item a one-line summary, then the details, `# Errors` for every function that returns `Result`, `# Panics` when it can panic, and an `# Examples` doc-test for the main types and every port. The other crates will follow (their `lib.rs` allows missing docs for now, marked `TODO(docs)`).
- Any text a person reads goes in `locales/en.toml`, `es.toml` and `pt.toml`. Tests fail when a key is missing in one of them.
- Examples and tests use made-up names (`example.internal`, `example.test`), never a real network.
- paapeOS shows what providers report. Do not add default or placeholder values to make a screen look complete.

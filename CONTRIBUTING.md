# Contributing

```sh
cargo fmt --all
cargo clippy --workspace --all-targets -- -D warnings
cargo test --workspace
```

- Read [docs/architecture.md](docs/architecture.md) first: it says where a change belongs.
- Parsing of provider responses lives in pure functions with tests. No test needs a network.
- Any text a person reads goes in `locales/en.toml`, `es.toml` and `pt.toml`. Tests fail when a key is missing in one of them.
- Examples and tests use made-up names (`example.internal`, `example.test`), never a real network.
- paapeOS shows what providers report. Do not add default or placeholder values to make a screen look complete.

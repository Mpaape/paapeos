# paapeos-docs

The pages of `docs/reference/` compiled into the paapeOS binaries, so a
program reads the reference of the very server it talks to: at
`GET /api/v1/docs/{slug}`, as MCP resources (`paapeos://docs/{slug}`) and
with `paapeos docs`, without a network. The list is made by `build.rs` from
the directory itself: a new page needs no code.

```rust
let page = paapeos_docs::page("compatibility").expect("the page is compiled in");
assert!(page.text.starts_with("# "));
```

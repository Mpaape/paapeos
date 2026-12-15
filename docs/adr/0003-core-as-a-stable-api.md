# 3. The core is the contract: domain and presentation, no edges

Date: 2026-12-14. Status: accepted.

## Context

`paapeos-core` is what every client builds on: the web interface, the JSON API, the MCP server, and the command-line, terminal and native clients that are planned. A review of version 0.8 found that it mixed three things:

- the domain (model, ports, the service registry, `Section`, the configuration schema);
- presentation (the screen blocks of `ui`, translations, number formatting), with translation keys stored on domain enums (`Health::text_key`, `Module::text_key`);
- edge concerns: page routes (`Module::path`), the `Accept-Language` parser, the `[server]` and `[http]` sections, and the legacy `[providers]` section, which names nine concrete products.

A client that only wants the model had to take all of it, and every new product or HTTP setting touched the kernel.

## Decision

1. **One crate, two halves, a one-way boundary.** The domain stays at the root of `paapeos-core` (`model`, `ports`, `service`, `section`, `config`). Presentation moves to `paapeos_core::presentation` (`ui`, `i18n`, `format`). Presentation may use the domain; the domain never uses presentation.
2. **Translation keys leave the domain enums.** They are attached by the `presentation::i18n::TextKey` trait, implemented for `Health` and `Module` next to the translations. The enums keep `slug()`, which is part of the JSON contract, not of the interface.
3. **Edge concerns leave the core.**
   - `Module::path` becomes `paapeos_web::routes::page_path`. A card that leads to another module carries `Card::module`, and each front end turns it into its own link.
   - The `Accept-Language` parser moves to `paapeos-web`.
   - `[server]` is read by `paapeos_web::ServerSettings`, `[http]` by `paapeos_providers::http::HttpSettings`.
   - `[providers]` is read by `paapeos_providers::legacy`, which turns each block into the generic `ServiceEntry`. The kernel only knows `[[services]]`.
4. **The file format does not change.** `paaped` splits the file: it takes `[server]`, `[http]` and `[providers]` out, hands the rest to `Config::from_table`, puts the migrated services first and validates again. Every key keeps its name and meaning, and unknown keys are still refused. A file that uses `[providers]` logs a deprecation warning; the bundled examples use `[[services]]`.

5. **Errors are typed.** `ProviderError` tells `Timeout`, `Unauthorized`, `NotFound`, `Unreachable`, `Invalid` and `Unsupported` apart, so a client can react to the kind (retry, ask for a token) instead of parsing text. The kind reaches clients: a failed `Section` carries a `Failure` with a `FailureKind` (the same words as `ProviderError::kind`) and the message, written as `{"state": "failed", "data": "<message>", "kind": "<kind>"}`, so `data` keeps the shape it had before 0.9 and a section without `kind` still reads (as `other`). Reading a service option fails with `OptionError`, loading translations with `I18nError`; no public function returns `Result<_, String>`.
6. **The types are the API.** Every model, registry and screen type derives `Serialize` and `Deserialize`; the JSON the server sends is exactly what a Rust client reads back into the same types. Quantities in bytes are `u64`. The aggregates each module of the API answers (`Overview`, `Attention`, `AttentionKind`, `Infra`, `Media`, `Snapshot`...) are core types too, in `paapeos_core::api`: they are as much a part of the contract as the model, so they follow the same rules, and `paapeos-app` only builds and re-exports them. (Until 0.9 they lived in `paapeos-app`, which made `paapeos-client` depend on the use cases and on tokio.)
7. **`#[non_exhaustive]` where adding a variant is an ordinary change.** Errors (`ProviderError`, `ConfigError`, `OptionError`, `I18nError`), screen pieces (`Block`, `Cell`, `CardStyle`, `Tone`), `Capability`, `AppSource` and `Lang`. A front end must draw something for a block it does not know, which is what a client built against an older core has to do anyway. `#[non_exhaustive]` only helps at compile time, so the wire needs its own rule: every such enum that a client reads (`Block`, `Cell`, `Command`, `CardStyle`, `Tone`, `Capability`, `TokenUse`, `AppSource`, `AuditOutcome`, `WorkloadKind`, `Role` and the API's `AttentionKind`) has a fallback variant, `Unknown` (`Other` for `AttentionKind`), that a value it does not know is read into instead of failing the whole answer. The kernel never builds one. Where a fallback could grant or do something, it is refused: `Role::Unknown` ranks below `viewer` and may not act, a token configured with a role paapeOS does not know is refused when the configuration loads, and the restart use case refuses `WorkloadKind::Unknown`, which is never parsed from text. `Lang` is not read from the API, so it has no fallback. `Module`, `Health`, `Section` and `DnsOutcome` stay exhaustive on purpose: a new module needs a use case and a page in every crate, and a fourth `Section` state would break the rule that keeps the data honest, so the compiler should flag every place that has to change. Structs are not marked: the other crates of the workspace build them with literals, and constructors for every type would cost more than they protect before 1.0.

8. **Write ports are declared before they are used.** `WorkloadControl`, `StateStore` and `AuditLog` are in `ports` with their contract documented and no implementation. They are not part of `Providers` yet; the release that adds sign-in wires them in, as ADR 1 requires. (Done in 0.9: see [ADR 4](0004-actions-with-tokens-and-audit.md).)

9. **Documented by rule.** `[workspace.lints]` denies missing docs and broken intra-doc links, and clippy denies missing `# Errors` and `# Panics` sections. The core is fully documented now; the other crates carry a temporary `#![allow(missing_docs)]` marked `TODO(docs)`. (Done in 0.9: every crate denies missing docs, and each has a README that is also its crate documentation.)

## Consequences

- A client that only reads the model or the screens depends on `paapeos-core` alone and learns nothing about HTTP, HTML or product names.
- Adding a product touches `paapeos-providers` only.
- Paths in `use` statements changed (`paapeos_core::ui` is now `paapeos_core::presentation::ui`). Inside the workspace this is one mechanical edit; the crate is not published yet.
- The JSON of a card that links to a module has `"module": "apps"` and no `url`. The built-in pages render the same link as before.
- `[providers]` will be removed in a later release; until then it costs one module in `paapeos-providers`.
- Matching on a `#[non_exhaustive]` enum outside the core needs a wildcard arm. The built-in renderers draw an unknown block as nothing, an unknown cell as a dash, an unknown tone as plain text and an unknown command as its label without a button. A test reads a screen with a `"type": "future_block"` and other kinds it does not know.

## Alternatives

- **A separate `paapeos-ui` crate for presentation.** It makes the boundary a compile-time fact instead of a convention, but adds a crate, a manifest and a release unit for about 600 lines, and `Lang` (needed by `[server]`) would have to live there too. The submodule keeps one dependency for clients; it can still be split later without changing the types.
- **Keep `text_key` on the enums.** Simpler call sites, but it ties the domain to the shape of `locales/` and to the existence of an interface at all. The trait costs one `use` line per caller.
- **Keep `[providers]` in the core with `#[deprecated]`.** It keeps product names in the kernel for as long as the section lives, which is what this decision removes.
- **Change the file format** (for example nest `[server]` under `[web]`). Cleaner on paper, but every installed configuration would break for no gain to the owner.

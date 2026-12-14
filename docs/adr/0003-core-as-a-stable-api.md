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

## Consequences

- A client that only reads the model or the screens depends on `paapeos-core` alone and learns nothing about HTTP, HTML or product names.
- Adding a product touches `paapeos-providers` only.
- Paths in `use` statements changed (`paapeos_core::ui` is now `paapeos_core::presentation::ui`). Inside the workspace this is one mechanical edit; the crate is not published yet.
- The JSON of a card that links to a module has `"module": "apps"` and no `url`. The built-in pages render the same link as before.
- `[providers]` will be removed in a later release; until then it costs one module in `paapeos-providers`.

## Alternatives

- **A separate `paapeos-ui` crate for presentation.** It makes the boundary a compile-time fact instead of a convention, but adds a crate, a manifest and a release unit for about 600 lines, and `Lang` (needed by `[server]`) would have to live there too. The submodule keeps one dependency for clients; it can still be split later without changing the types.
- **Keep `text_key` on the enums.** Simpler call sites, but it ties the domain to the shape of `locales/` and to the existence of an interface at all. The trait costs one `use` line per caller.
- **Keep `[providers]` in the core with `#[deprecated]`.** It keeps product names in the kernel for as long as the section lives, which is what this decision removes.
- **Change the file format** (for example nest `[server]` under `[web]`). Cleaner on paper, but every installed configuration would break for no gain to the owner.

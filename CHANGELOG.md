# Changelog

All notable changes to this project are documented in this file.

The format is based on [Keep a Changelog](https://keepachangelog.com/en/1.1.0/),
and this project adheres to [Semantic Versioning](https://semver.org/spec/v2.0.0.html).

## [Unreleased]

### Added

- `ProviderError` has the variants `Timeout`, `Unauthorized`, `NotFound` and `Unsupported`, besides `Unreachable` and `Invalid`, with `kind()`, `message()` and `is_transient()`. HTTP 401/403 become `Unauthorized`, 404 `NotFound`, timeouts `Timeout`.
- `OptionError` and `I18nError` replace `String` errors in `ServiceEntry::{string, boolean, strings}` and `I18n::load`.

### Changed

- `paapeos-core` is split into the domain (`model`, `ports`, `service`, `section`, `config`) and `presentation` (`ui`, `i18n`, `format`), with a one-way boundary ([ADR 3](docs/adr/0003-core-as-a-stable-api.md)). `paapeos_core::ui` is now `paapeos_core::presentation::ui`, and so on.
- Translation keys left the domain enums: `Health` and `Module` get theirs from the `presentation::i18n::TextKey` trait.
- Web and HTTP concerns left the core: page paths are in `paapeos_web::routes::page_path`, the `Accept-Language` parser is in `paapeos-web`, `[server]` is read by `paapeos_web::ServerSettings` and `[http]` by `paapeos_providers::http::HttpSettings`. The configuration file keeps the same keys.
- A card that leads to another module carries `Card::module` instead of a hard-coded path.
- Public enums that are expected to grow are `#[non_exhaustive]`: the error types, `Block`, `Cell`, `CardStyle`, `Tone`, `Capability`, `AppSource` and `Lang`.
- `config.example.toml` and `deploy/kubernetes/config.toml` declare every service as `[[services]]`.

### Deprecated

- The `[providers]` section of the configuration file. It still works: `paapeos_providers::legacy` turns each block into the equivalent `[[services]]` entry and `paaped` logs a warning.

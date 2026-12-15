# 7. A service registry instead of fixed provider blocks

Date: 2026-12-14. Status: accepted.

## Context

Until 0.5 the configuration had one fixed block per product
(`[providers.prometheus]`, `[providers.plex]`...), and the kernel knew each
product by name. Adding a product meant changing the configuration schema,
the kernel and the screens; a second server of the same kind (two model
servers, two code hosts) could not be declared; and nothing listed what runs
in the homelab as a whole.

## Decision

- **Every service is one `[[services]]` entry**: an `id`, an `adapter` (the
  kind of service), an optional `url`, `token_file`, `runs_on`, `category`,
  `health_path`, and `options` that only that adapter understands.
- **Every adapter is one row of one table**, `paapeos_providers::registry::ADAPTERS`:
  its name, summary, capabilities, accepted options, whether it reads a token
  (`TokenUse`) and the function that builds it.
- **The kernel knows capabilities, not products.** An adapter fills one or
  more capabilities (`machines`, `alerts`, `checks`, `cluster`, `volumes`,
  `models`, `vault`, `code`, `media`, `downloads`, `wanted`, `requests`);
  modules show capabilities, whoever provides them.
- **Fail at start, naming the service.** An unknown adapter or option, a
  missing `url` or `token_file`, a token an adapter would ignore, or a second
  service for a capability that takes one is an error.
- **The registry is visible**: the Services screen, `/api/v1/services`,
  `/api/v1/adapters`, `paaped --adapters`, the MCP tools `services` and
  `adapters`, and the context for agents.
- **The old blocks keep working** through `paapeos_providers::legacy`, which
  turns each into its `[[services]]` entry and logs a deprecation warning.

## Consequences

- Adding a product touches `paapeos-providers` only: a module and a row.
- Several services of one kind are possible where the capability allows it.
- Services without an adapter still appear on the map (`adapter = "web"`).
- `[providers]` has to be removed in a later release, with a note in the
  changelog.

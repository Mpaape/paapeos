# 25. A module is a personal capability shown by a declared section; sensitive ones are private by default

Date: 2026-12-17. Status: proposed.

## Context

The roadmap's last step of 0.10 is "modules as apps": finance, health,
library, news, and later study and games. Three earlier decisions bound how:

- [ADR 3](0003-core-as-a-stable-api.md) keeps `Module` exhaustive on
  purpose: a new module needs a use case and a page in every crate, and the
  compiler lists every place. Adding `Module::Finance`, `Module::Health`...
  for every part of someone's life would grow a list every front end must
  know, for data most homelabs never have.
- [ADR 16](0016-sections-as-data.md) makes the navigation data: an owner
  declares a section in `[[sections]]` with no code, and apps are placed in
  it.
- [ADR 13](0013-app-manifest.md) and [ADR 14](0014-app-protocol.md) let an
  app served over HTTP show screens it builds, as untrusted data, and let a
  `native` entry only place an adapter of the build.

Personal data is also different from the homelab's state. A balance, a
weight or a training log says something about a person; finance and health
must not be seen by every viewer the way a disk's free space is, must not
be handed to an AI agent because it asked for "the lab's context", and must
not end up in a log line or in the audit log. Money must be exact.

## Decision

1. **What a module is.** A module of this kind is a **personal capability**
   (`Capability::Finance` first; `Capability::PERSONAL` lists them): a kind
   of data with a product-neutral domain type in `paapeos_core::personal`, a
   read port in `paapeos_core::ports`, and adapters in `paapeos-providers`,
   one file per product, written from its official API documentation. It
   feeds **no** built-in module (`Capability::modules` is empty) and
   `Module` does not change.
2. **How it is delivered: a declared section with data.** The owner
   declares a section and names what it shows:

   ```toml
   [[sections]]
   id = "money"
   icon = "wallet"
   order = 35
   names = { en = "Money", es = "Dinero", pt = "Dinheiro" }
   shows = "finance"

   [sections.audience]
   people = ["alice"]
   ```

   The section's screen is built by the kernel from the generic blocks (ADR
   3, ADR 19): what it shows first, one main thing (a hero with the
   headline and its few numbers), the details after it, then the apps placed
   in the section. At most one section shows each capability; `shows` names
   a personal capability or the configuration is refused with the field.
   Every front end gets it with no change of its own: the page
   `/sections/{id}`, `GET /api/v1/sections/{id}/screen` (blocks) and
   `/data` (typed JSON, `paapeos_core::personal::SectionData`), the MCP
   tool `section_data`, `paapeos sections <id>` and a tab of the terminal
   interface. A module is therefore delivered without a release of any front
   end, and without a `Module` variant; it does need a release of paapeOS
   for its type, port and adapter, as every native adapter does.
3. **Who may see it is decided per section.** `[sections.audience]` names
   `people` (an API token's name, or the name a person signs in with),
   `roles` (`viewer` for every signed-in reader, `operator`) and whether
   `agents` may read it. When the table is there it replaces the default
   whole. The use case checks it (`Service::section_data`) before any
   service is asked; the routes, the page, MCP and the command line only pass
   on who is asking and whether it is an agent.
4. **Sensitive capabilities are private by default.** `Capability::sensitive`
   is true for `finance` and `fitness` (a health section). A section that
   shows one:
   - admits **nobody** until the owner names someone: the narrowest choice;
   - is **never** seen by a reader who did not sign in, even on a server in
     open mode and even if its audience says `viewer`;
   - is read by an agent only when `agents = true` **and** through a token
     of someone it admits; the context for agents (`/api/v1/context`,
     `/context.md`, `lab_context`) never carries any personal section;
   - is left out of the navigation and of `GET /api/v1/sections` for whom
     it does not admit; a reader who opens it anyway sees only that it is
     private (`403`), never what it holds;
   - never reaches a log line or the audit's text: reading is not audited
     (no read is), adapters log nothing, and an adapter's error names the
     product and what was wrong, never a value, a name or an answer's body;
   - is never read by an installed app, whatever it was granted.
   The other personal capabilities (reading, feeds) default to what every
   built-in module is: every signed-in reader, people and agents.
5. **Money is exact.** `paapeos_core::personal::money::Decimal` is an
   integer of units and a scale, read from and written as text
   (`"1234.56"`), never a floating-point number; a JSON number is refused.
   `Money` carries its currency and how many places it is written with;
   amounts of two currencies are never added or converted. A screen rounds
   only the text it shows.
6. **Read-only.** The ports of personal capabilities only read. Acting on a
   finance manager or a training log is not in this decision.

## Consequences

- A new personal module is a capability, a type, a port, an adapter, its
  blocks and its translations; no front end, route or `Module` changes.
- A section's audience is configuration: the owner reads in one place who
  sees their money. The names in it are never served (`/api/v1/sections`
  says only what a section `shows`).
- A personal section is not on the overview and raises no attention item:
  the overview is the homelab's state, seen by every viewer.
- `Capability::ALL` keeps listing the capabilities that feed a module;
  `Capability::PERSONAL` lists the others. A client that knows neither reads
  an unknown capability as `unknown` and unknown data as
  `SectionData::Unknown`.
- An open server (no sign-in) can show reading and news, never finance or
  health.

## Alternatives

- **New `Module` variants.** Rejected: ADR 3 keeps the list closed for the
  homelab's own state, and every front end would have to learn each part of
  a person's life.
- **Installed apps over HTTP (ADR 14).** Possible for anyone's own
  program, and still allowed. Rejected as the way paapeOS ships these
  modules: each would be a separate program to run and update, its screens
  would be untrusted data, and the privacy rule would depend on each app
  behaving.
- **Native apps in the manifest (ADR 13, entry `native`).** Version 1 only
  places an adapter as a tile; giving it screens and an audience would add
  keys to the manifest contract that an owner's own `[[sections]]` already
  expresses. A native app can still place a tile in a personal section.
- **Audience on the service instead of the section.** Rejected: the owner
  decides where things show and who sees that place; a service may later
  feed more than one capability.
- **Default audience: every operator.** Rejected: an operator runs the
  homelab, which is not a reason to see someone's bank balance.

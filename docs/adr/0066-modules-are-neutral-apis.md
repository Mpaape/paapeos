# 66. Modules are neutral APIs, and the open program behind one is data

Date: 2026-12-23. Status: proposed. Builds on
[ADR 7](0007-service-registry.md), [ADR 16](0016-sections-as-data.md),
[ADR 21](0021-public-contract-and-extension.md) and
[ADR 25](0025-personal-modules.md).

## Context

paapeOS has modules as an operating system has: names of the network,
firewall, monitoring, multimedia, files, virtual machines, a password vault,
a catalogue of models, agents, sites, money, health, a calendar, a clock and
more ([#132](https://github.com/Mpaape/paapeos/issues/132)). The list is
open. Which product does the work is the choice of each house.

Much of this is already true, in pieces. The core names no product. Services
are entries of a registry (ADR 7), sections are declared values (ADR 16),
extension is a separate process (ADR 21, point 6), a personal module is a
capability shown by a section (ADR 25), and an index lists apps and programs
([ADR 59](0059-updates-of-apps-and-programs.md)). What no record says is what
a module *is* for all of them, what may stand behind one, under which
licence, and how to know that its API does not merely repeat the first
product it was written for.

## Decision

1. **A module is a capability of the house in neutral words**: its data, its
   screens, its actions and its events, as ports of `paapeos-core`. Front
   ends, agents and other modules speak to the module, never to a product.

2. **Behind a module stands finished open-source software.** paapeOS either
   speaks with a program the house already runs, through an adapter, or
   brings one along: installs it, runs it, configures it, updates it, copies
   its data and removes it. That second way is the life of a service; its
   port is a later record.

3. **What paapeOS ships, or offers in a catalogue, is open source.** Its
   licence is approved by the [Open Source Initiative](https://opensource.org/licenses),
   and it runs as a program of its own beside ours (a process, a container).
   It is never linked into our binaries when its licence would bind ours.
   Programs under source-available licences (`Elastic-2.0`, `BUSL-1.1`,
   `SSPL-1.0`) and closed products are never shipped nor offered. An adapter
   may still speak with one that a house runs; every product an adapter
   speaks with is in [the adapters reference](../reference/adapters.md).

4. **Every module names two programs, as data**: the open program that fills
   it first, and a second one that proves the API neutral. A module that has
   only one says "one product so far". They are in
   [the map of the modules](../explanation/modules.md).

5. **We write only what no open program does.** A program of our own is an
   app in a repository of its own, and its README says which open programs
   were looked at and why none served.

6. **A module, and the software behind it, are added as data, without a
   release.** This is the aim, and today it holds in part:

   | What is added | Today |
   |---|---|
   | A service of a kind the build has an adapter for | From Settings, applied at once ([how](../how-to/change-settings-from-paapeos.md)), or in the file |
   | A section | Only in the file (`[[sections]]`), with a restart |
   | An app, by its manifest | With a command, at once, when `[app_platform]` is on. That, and the host of an app served over HTTP (`allowed_hosts`), are in the file, with a restart |
   | An index, and an app from it | From the updates screen or a command, at once, when `[app_platform]` and `[updates]` are on in the file. An app served over HTTP must run already, at an allowed host |

   **What is not yet true:**

   - paapeOS installs no other program by itself. Installing an app registers
     its manifest and starts nothing.
   - An installed app cannot fill a module's API. `permissions.provides` is
     refused for an app served over HTTP
     (`crates/paapeos-core/src/apps/manifest.rs`): such an app shows screens
     of its own. Only a `native` entry provides, and it places an adapter
     that is already in the build.
   - So a product nobody wrote an adapter for, and **a new kind of data,
     still need a release**, until later records change it.

## Consequences

- A new module is discussed as a question a person asks and as data in
  neutral words, before anybody chooses a product.
- The second program costs work: its documentation is read, and sooner or
  later its adapter is written. That is the price of knowing that the API is
  not the first product's own.
- Naming a program in the map is not support. Whether an adapter exists, and
  whether it was tried against the product, is said only by
  [the adapters reference](../reference/adapters.md#tried-against-live-products).
- Licences change. The map carries the date on which they were read, and
  they are read again before anything is shipped or offered.
- Some good products can never come with paapeOS. A house that runs one
  keeps it, and its adapter.
- The present sections and their names stay as they are.

## Alternatives

- **Ship anything that costs nothing.** Free of charge is not free to pass
  on, to change or to keep: a source-available licence can forbid what a
  house does with it, and its owner can close the next version.
- **Link the products' libraries into our programs.** One process is simpler
  to run, but a copyleft licence would then bind our binaries, and a crash or
  a hole in the library would be ours. A program beside ours has neither.
- **One blessed product per module.** Less to write and to test, but the API
  takes that product's shape, and the house that runs another, or outlives
  the product, is left out.
- **Rename the present sections after the modules.** The map and the
  navigation would read alike, but every address, habit and declared section
  would break for a change of words.

# 13. The app manifest is a versioned, closed contract

Date: 2026-12-15. Status: proposed, amended 2026-12-23 (actions for members);
amended by [ADR 87](0087-the-screen-language-of-an-app.md) (new optional keys).

## Context

Up to 0.9 an integration was a native adapter: Rust in `paapeos-providers`,
an entry in `registry::ADAPTERS`, a release. The 0.9 documentation drafted a
manifest (`docs/reference/widget-manifest.md`, `schema/widget-manifest.schema.json`)
for "apps as installed things", with several open questions. Phase 3 of 0.10
makes it real: an operator installs, updates, removes, enables and disables
apps; each app says where it shows, how the core reaches it, what it asks
for and what it offers. A manifest is written by someone other than the
owner, and an app served over HTTP serves its own manifest: it is untrusted
input.

## Decision

1. **One format, versioned.** `manifest_version = 1` is the contract. A
   release may add optional keys within it, never a required key, never a
   new default; a core refuses a version it does not read. The app's own
   version is Semantic Versioning 2.0; `app.paapeos` is a Cargo-style
   requirement (`>=0.10.0, <0.11`) checked at install and update.
2. **Closed and bounded.** Every table is closed for the core: a manifest,
   a configuration file or a request body with a key no type knows is
   refused, with the key's path (`permissions.admin`). The types themselves
   read leniently (an unknown key is ignored, an unknown value of a closed
   list reads as `Unknown`), so a client built for an older server keeps
   reading the API of a newer one; the core refuses every `Unknown` value
   in a manifest it is given. Every list has a maximum (16 widgets, 32
   actions, 32 events, 8 parameters...); every text a length and no control characters; every
   address is `http` or `https` with a host and no credentials; a manifest is
   at most 64 KiB. Ids are slugs. Parsing and validation are pure functions
   of `paapeos-core` (`Manifest::from_toml`, `from_json`, `validate`,
   `check_against`), and a refusal is a `ManifestError` with the **field**
   (`actions[1].params[0].choices`) and the **rule** it broke.
3. **Levels need their declaration, and declarations their level.** A level
   (`shortcut`, `health`, `overview`, `screen`, `actions`, `notifications`,
   `search`) without what it needs is refused, and so is a declaration
   without its level, so a manifest cannot carry what it does not announce.
4. **Three entries, narrowed.** `http` speaks the app protocol (ADR 14);
   `link` is a tile and a health check; `native` names an adapter of this
   build whose capabilities are exactly `permissions.provides`, and in
   version 1 only places it (`shortcut`): its data already shows in the
   built-in modules. Widgets, actions, events and search of native apps can
   come later as optional keys.
5. **Icons are names, not drawings.** `icon` names an icon of the front
   end's own set (as sections do, ADR 16). No markup an app writes reaches
   a front end; this replaces the draft's sanitised SVG files.
6. **Permissions are asked, grants are given.** The manifest asks (`reads`,
   actions, `notify`); the operator grants at install, nothing by default,
   never more than asked. An update keeps only the grants the new manifest
   still asks for, and grants nothing new unless the operator says so.
7. **The store keeps every revision.** An installed app has a revision
   counter; every write is a compare-and-swap on it, and every manifest it
   was installed or updated with is kept (`GET /api/v1/apps/installed/{id}`).
8. **The section must exist.** `app.section` names a section of the
   installation's catalog; a new section is declared in `[[sections]]`
   first (ADR 16).

9. **An action may be for the household** (amended 2026-12-23). Within version
   1, `[[actions]]` takes `role = "member"`, `undo` (the action that takes it
   back) and `personal` (about the caller's own data). `confirm` may be left
   out where `undo` is named, and never with `danger`. An absent `audience`
   follows the role; for `operator`, the only role until now, it is what it
   was. What these ask for is granted or not by the operator, and whether a
   question is asked is the core's to decide, never the app's. The parameter
   names the web's forms use (`command`, `csrf`, `dry_run`) are refused; an
   app already installed with one keeps working until its next update.
   A widget's `blocks` may list `form`, except for the overview
   ([ADR 65](0065-what-an-apps-screen-may-hold.md#forms)). An older paapeOS
   refuses such a manifest, naming the key.
   An update keeps the grant of an action only while every key of it, and the
   app's audience, are the same: a new label is a new promise to whoever
   presses it, so it is granted again.

The draft's `secrets` (files the owner names) is replaced by one secret per
app that the core makes at install and shows once (ADR 14).

## Consequences

- An app is installed without a release of paapeOS, and a manifest error
  says exactly where it is.
- The contract is stricter than the draft in places (icons, native entries,
  a declared section): every example in `examples/widgets/` was rewritten
  and is checked by a test.
- `schema/app-manifest.schema.json` describes the shape for other tools;
  the core's rules are the reference and the schema may say less.

## Alternatives

- **Open tables, ignoring unknown keys.** Rejected: a typo in a permission
  would silently grant or drop something.
- **SVG icons, sanitised.** Rejected for version 1: an SVG sanitiser is a
  large attack surface for little; a name from a fixed set is safe by
  construction.
- **Grants equal to what is asked.** Rejected: the owner must see and choose
  what an app may do, and an update must not widen it.

# 16. Sections are declared values

Date: 2026-12-15. Status: proposed.

## Context

The navigation was `Module::ALL`, a fixed enum: a new group of the
navigation needed code in the core, the web layer and every front end.
Installed apps (ADR 13) need a place, and an owner may want groups paapeOS
does not ship (finance, games, study).

## Decision

A section is a value: an id (a slug), its names in English, Spanish and
Portuguese, an icon name from the front end's own set, and an order. The
built-in sections are the modules, shipped as declarations
(`paapeos_core::sections::builtin`, orders 10, 20, 30...); the owner
declares more in `[[sections]]`, ordered between them. `SectionCatalog`
refuses a repeated id, a reserved one (`api`, `assets`, `login`...), a
declared `module`, and names that break a rule, naming the field.

`Module` stays: a built-in section **is** a module, with its use case and
screen. A declared section's screen lists the apps placed in it and the
widgets they place there (`/sections/{id}`, `GET /api/v1/sections/{id}/apps`).
The catalog is served at `GET /api/v1/sections`, and the web navigation is
drawn from it: with nothing declared it is exactly the 0.9 navigation.

## Consequences

- A new section needs one table in the configuration file, no code.
- Front ends read sections from the API, and draw an icon name they do not
  know as a neutral shape.
- Built-in names live both in `locales/` and in the declarations; a test
  checks they agree.

## Alternatives

- **An open string in `Screen.module`.** Rejected: it would break every
  client built against the closed enum.
- **Sections declared by apps.** Rejected: an app would add to the owner's
  navigation; the owner declares, apps are placed.

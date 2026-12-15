# Security policy

## Supported versions

paapeOS is released from `main` as `vX.Y.Z` tags. Security fixes go into the
next release; only the latest release is supported.

| Version | Supported |
|---|---|
| latest release | yes |
| anything older | no; update ([how](docs/how-to/update.md)) |

## Reporting a vulnerability

Please report it privately through **GitHub Security Advisories**: on the
repository, open the **Security** tab and choose **Report a vulnerability**
(private vulnerability reporting). Only the maintainers see the report, and
the fix and the advisory are prepared in the same private thread.

Please do not open a public issue, discussion or pull request for a
vulnerability. Include what you found, the version (`paaped --version` or
`GET /api/v1/version`), the configuration that matters (without secrets) and
how to reproduce it.

Once a fix is released, the advisory is published with it.

## Before you deploy

paapeOS is a control panel for one owner's homelab, meant to be reached from
a network the owner controls. **Do not expose it to the internet.** In the
default open mode anyone who reaches it reads everything it shows, including
the inventory and the notes for agents; turn on
[token sign-in](docs/how-to/enable-token-login.md) before anyone else can
reach it.

The threat model, what paapeOS reads, the headers it sends and what it does
not do yet are explained in [the security model](docs/explanation/security.md).

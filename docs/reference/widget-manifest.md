# Widget manifest (moved)

The draft that was on this page became the real contract in paapeOS 0.10:
[App manifest and app protocol](app-manifest.md), with its decisions in
[ADR 13](../adr/0013-app-manifest.md) and [ADR 14](../adr/0014-app-protocol.md).
The JSON Schema moved to
[`schema/app-manifest.schema.json`](../../schema/app-manifest.schema.json).

What changed from the draft: icons are names of the front end's set, not
SVG files; the core makes each app's secret at install instead of reading
secret files; a native entry only places its adapter in version 1; a
widget always names the screen the app serves; actions run from the API,
the command line and, since [ADR 65](../adr/0065-what-an-apps-screen-may-hold.md),
the app's own buttons on its screens; and the section
must exist (built-in or declared in `[[sections]]`).

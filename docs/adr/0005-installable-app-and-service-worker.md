# 5. An installable app, and the one script it needs

Date: 2026-12-14. Status: accepted, amended by [ADR 11](0011-copy-buttons.md). Amends [ADR 2](0002-server-rendered-interface.md).

## Context

ADR 2 renders every page on the server and ships no script. The owner operates the lab from a phone and wants paapeOS on the home screen as an app: it opens without browser chrome, has its own icon, and says clearly when the server cannot be reached instead of showing the browser's error page.

Browsers install a site as an app (a progressive web app) from a web app manifest. Showing a page of its own when offline needs a service worker, and a service worker can only be installed by a script running in the page. There is no way to register one from HTML or an HTTP header in current browsers.

## Decision

Allow exactly two small, hand-written scripts, served by paapeOS itself and embedded in the binary:

- `/assets/pwa.js`, loaded with `defer` by every page, which only calls `navigator.serviceWorker.register("/sw.js")`;
- `/sw.js`, the service worker. It keeps a copy of `/offline`, the stylesheet and the icons, answers a page that cannot be loaded with `/offline`, and serves those files from its copy. It never keeps a page or any data: pages and the JSON API are always fetched from the server, which marks them `no-store`. Its cache is named after the server's version, so a new release replaces it.

Everything else in ADR 2 stands: pages are complete HTML, nothing is built in the browser, and a page works the same with script turned off, in an old browser or over plain HTTP (where browsers refuse service workers).

The content security policy allows scripts and workers from this server only (`script-src 'self'; worker-src 'self'`). No inline script or inline style is allowed: the markup carries neither, so `'unsafe-inline'` is gone from `style-src` too.

Preferences that would usually need script are links that set a cookie and come back: the theme (`/theme/{auto|light|dark}`), the language and the automatic refresh (`/refresh/{on|off}`). The confirmation of an action and the "More" menu on phones are `<details>` elements.

The visual shell ([ADR 27](0027-visual-shell.md)) has its own script and
does not load `pwa.js`: that script registers the same `/sw.js`, in a
browser's session only. The worker keeps what it kept: `/shell` is never
cached, and a navigation to it that fails gets `/offline`. With the shell on,
the manifest starts at `/shell` and has no shortcuts, which are pages of the
operator and the manifest is one file for everybody.

## Consequences

- paapeOS installs on Android (and other platforms) as an app, with a maskable icon and shortcuts, and shows its own offline page.
- Two scripts to review, about a hundred lines together, with no dependency. A test checks that the service worker names the files it keeps.
- A compromised server could serve a harmful worker; it could serve harmful pages anyway, so this adds no new trust. The worker's scope is the site and it caches no data, so it cannot leak data between users of one browser.
- Any further script needs a new decision record.

## Amendment, 2026-12-31: the server restarting

The worker also shows its page when a proxy answers a navigation with 502, 503
or 504 in the server's place: every answer of the server carries `x-paapeos`,
and only one without it is replaced. The page says that paapeOS is restarting,
and `pwa.js` asks `/healthz` every few seconds and then loads the address that
was asked for. A browser that never loaded a page of this server has no worker
and sees what the proxy says.

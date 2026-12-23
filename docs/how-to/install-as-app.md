# How to install paapeOS on a phone as an app

The web interface installs as an app: its own icon on the home screen, a
window without the browser's bars, and an offline page when the server
cannot be reached. Nothing is downloaded from a store, and no data is kept
on the phone.

## Before you start

- paapeOS must be served over **HTTPS** (browsers only install apps from
  secure origins; `localhost` is the exception). Put it behind a reverse
  proxy that terminates TLS, with a certificate the phone trusts.
- In token mode, sign in once in the browser with a token
  ([token sign-in](enable-token-login.md)); the session cookie is shared by
  the installed app.

## Android (Chrome, Edge, Samsung Internet)

1. Open `https://paapeos.homelab.example` in the browser.
2. Open the browser menu (`⋮`) and choose **Install app** (or **Add to home
   screen**).
3. Confirm. The paapeOS icon appears on the home screen and in the app
   drawer; with the shell off, long-press it for shortcuts to modules.

## iPhone and iPad (Safari)

1. Open the address in Safari.
2. Tap **Share**, then **Add to Home Screen**, then **Add**.
3. Open paapeOS from its icon on the home screen.

There is no package for them: this is the application on an iPhone and an
iPad. The page `/get` of your server shows the same steps there.

On an iPhone or iPad this is the only paapeOS application there is.

## Desktop (Chrome, Edge)

Click the install icon at the right of the address bar, or **Install
paapeOS** in the browser menu.

## What is installed

With the [visual shell](../adr/0027-visual-shell.md) on (`[server] shell`),
the installed application opens on the shell, from any page you installed it
from, and has no shortcuts. With it off it opens on the overview, and a
long press offers the modules. Either way it is the same application: an
installation made before the shell was turned on starts at the shell the
next time the browser reads the manifest again.

## What the app keeps

The service worker (`/sw.js`) keeps only the offline page, the stylesheet
and the icons. Pages and data always come from the server, which marks them
`no-store`, so the app never shows an old number as if it were current. When
the server cannot be reached, the app shows the offline page. Why this is
the one script paapeOS serves is explained in
[ADR 5](../adr/0005-installable-app-and-service-worker.md).

## Removing it

Uninstall it like any app (long-press the icon, **Uninstall** or **Remove**).
The browser deletes the kept files with it.

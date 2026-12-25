# Cyberpunk visual reference

The screenshots in this directory preserve the visual direction introduced in
0.13.0 (PR 106) and the compact TV navigation (PR 107). Use them when reviewing
future work on the portal, desktop, mobile and television clients.

The portal captures use the existing shell lab. The TV home and details
captures use the actual WebAssembly client with an illustrative catalogue:
invented titles, with pictures drawn for them. They are made by the browser
test of `paapeos-tv` with `PAAPEOS_TV_SHOTS` set. Real installations show the
pictures of their own media servers.
These references contain no private service addresses or personal library data.

| Screen | Reference |
| --- | --- |
| Desktop home | [PNG](portal-desktop.png) |
| Desktop group | [PNG](portal-desktop-group.png) |
| Mobile home | [PNG](portal-mobile.png) |
| Mobile group | [PNG](portal-mobile-group.png) |
| Signing in, desktop | [PNG](sign-in-desktop.png) |
| Signing in, mobile | [PNG](sign-in-mobile.png) |
| A page of tables, desktop | [PNG](settings-desktop.png) |
| A page of tables, mobile | [PNG](settings-mobile.png) |
| The applications, desktop | [PNG](applications-desktop.png) |
| The applications, mobile | [PNG](applications-mobile.png) |
| TV home | [PNG](tv-home.png) |
| TV title details | [PNG](tv-details.png) |
| This television | [PNG](tv-this-tv.png) |
| TV games | [PNG](tv-games.png) |
| TV sign-in | [PNG](tv-sign-in.png) |

## Portal

![Desktop home](portal-desktop.png)

![Mobile home](portal-mobile.png)

Preserve the original night-city artwork, the cyan and magenta accents, the
italic wordmark, the dark translucent surfaces, readable labels, search,
named groups and the dock. The group layout accommodates new applications
and services. Every shortcut must lead to a working destination.

The pages outside the home are the same product
([ADR 86](../../adr/0086-signing-in-without-a-token.md)): before the sign-in
the city, the wordmark and one panel; the pages of tables and forms on the
theme's ground, with no picture behind them. All take their colours from the
theme, and `crates/paaped/tests/shell_browser.rs` walks them and compares
(`PAAPEOS_SHELL_SHOTS` keeps the pictures).

![Signing in, desktop](sign-in-desktop.png)

![Signing in, mobile](sign-in-mobile.png)

![A page of tables, mobile](settings-mobile.png)

## Television

![TV home](tv-home.png)

![Title details](tv-details.png)

![This television](tv-this-tv.png)

![TV games](tv-games.png)

![TV sign-in](tv-sign-in.png)

The owner replaced the television's look in December 2026
([#121](https://github.com/Mpaape/paapeos/issues/121)). What it fixes:

- One bar of places on top, in words: Home, the libraries by their own names,
  Games and Requests when the house has them, and Search. At its right end,
  beside the clock, a gear: this television, named while it has the focus. The
  place the person is in is underlined in coral.
- Only what is done on a television. Services, apps of the platform, activity,
  the system and the checks are in no place of the application.
- One thing has the focus, always the brightest: white, inside a white ring
  5 px wide, 6 px away. Everything else stays quiet.
- Type: Archivo (SIL OFL 1.1), packed with the application. Nothing under
  24 px at 1920 by 1080; margins of 96 px at the sides.
- Colours: ground `#060b14`, words `#f5f8fc` and `#bccadb`, coral `#ff3d63`
  (the point reached, the current place), aqua `#5af0de` (done), pink
  `#ff9db0` (needs somebody).
- The night city is the ground of the home, and dimmed elsewhere. A title's
  page has the title's own picture from the media server.
- Signing in is a place of its own: the city in full, the verification code
  between the moon's edge and the figure, and one panel at the left, 864 px
  wide, with the italic wordmark over it. The title and the button keep their
  places when a request ends. The phone's client draws its own pages with the
  server's stylesheet for signing in (`crates/paapeos-web/assets/gate.css`).
- The next row always shows at the bottom edge.
- Where to play is one row of tiles, the computers and then the consoles, each
  with its picture, its name and its state: aqua for what is ready or chosen,
  quiet for the rest.
- Pictures come from the server, never from the package. Focus returns to
  where it was on Return.

## Maintaining this reference

- Extend the existing design for new features, including Games and independent
  applications. Respect the chosen user theme and device size.
- Changes that replace the visual direction, navigation hierarchy or principal
  artwork require the owner's explicit direction. Routine fixes and responsive
  improvements should preserve the design.
- Compare before and after screenshots for affected clients during review.
  Update this reference only when the owner accepts a new visual direction.
- Keep private media, addresses, user data and credentials out of these captures.

The implementation lives in the shell assets under crates/paapeos-web/assets/shell
and the TV assets under crates/paapeos-tv/app, including night-city.png.

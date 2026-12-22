# Cyberpunk visual reference

The screenshots in this directory preserve the visual direction introduced in
0.13.0 (PR 106) and the compact TV navigation (PR 107). Use them when reviewing
future work on the portal, desktop, mobile and television clients.

The portal captures use the existing shell lab. The TV home and details
captures use the actual WebAssembly client with an illustrative catalogue and
the existing original wallpaper as placeholder artwork. The More capture is
from a browser walkthrough. Real installations use their own title covers.
These references contain no private service addresses or personal library data.

| Screen | Reference |
| --- | --- |
| Desktop home | [PNG](portal-desktop.png) |
| Desktop group | [PNG](portal-desktop-group.png) |
| Mobile home | [PNG](portal-mobile.png) |
| Mobile group | [PNG](portal-mobile-group.png) |
| TV home | [PNG](tv-home.png) |
| TV title details | [PNG](tv-details.png) |
| TV secondary menu | [PNG](tv-more.png) |

## Portal

![Desktop home](portal-desktop.png)

![Mobile home](portal-mobile.png)

Preserve the original night-city artwork, the cyan and magenta accents, the
italic wordmark, the dark translucent surfaces, readable labels, search,
named groups and the dock. The group layout accommodates new applications
and services. Every shortcut must lead to a working destination.

## Television

![TV home](tv-home.png)

![Title details](tv-details.png)

![More](tv-more.png)

Keep Library, Request a title and Apps in the main navigation, with Activity,
System and Diagnosis under More. Use landscape artwork for libraries and
portrait covers for titles. Show title details, synopsis and a prominent Play
action before playback. Preserve remote focus and restore the selection on
Return. Real artwork comes from configured sources or an approved local
artwork catalogue.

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

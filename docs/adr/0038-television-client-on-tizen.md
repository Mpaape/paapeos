# 38. The television client on Tizen: Rust to WebAssembly, drawn from the blocks, measured on the television

Date: 2026-12-17. Status: accepted.

## Context

The roadmap asks for one paapeOS application on Samsung televisions (Tizen),
installed once, from which the household opens everything it watches, and
says a prototype on a real television decides whether it is built. A Tizen
television runs third-party applications as web packages (`.wgt`), so "in
Rust" means Rust compiled to WebAssembly inside a page. The television at
hand is a 2023 model on Tizen 8, with a 3840x2160 panel.

This record is the study behind the prototype (`crates/paapeos-tv`,
`paapeos tv pack`). It decided how the prototype is built and left the
client to what a real television showed. That has now been measured
(section 9): **the client is built**. Sections 1 to 8 are the study as it
was written before the measurements; where they say "not confirmed",
section 9 says what was seen since.

### How to read the sources

The official sites (developer.samsung.com, docs.tizen.org, w3.org,
blog.rust-lang.org) could not be opened from where this was written. Each
fact below is therefore marked:

- **[source]**: read in the source of the official text, in its public
  repository, or in Samsung's own published code;
- **[measured]**: seen here, with the command in the text;
- **[excerpt]**: a search engine's excerpt of the official page, which was
  not opened. Treat it as a lead, **not confirmed**;
- **not confirmed**: nothing official was found.

Nothing was filled in from memory. The diagnosis page exists to replace
every "not confirmed" that matters with a photograph.

## Decision

The application is for what is done on a television, watching, asking for a
title and playing; everything else of paapeOS stays on its other clients
(decided on 2026-12-23).

### 1. The web engine: build for Chromium 94

- 2023 televisions (Tizen 7.0) have Chromium M94 and 2024 ones (Tizen 8.0)
  M108 **[excerpt]** ([web engine specifications](https://developer.samsung.com/smarttv/develop/specifications/web-engine-specifications.html)).
  Which engine a 2023 television has after its update to Tizen 8 is
  **not confirmed** officially (the press says 108). The prototype is built
  for 94 and prints the engine it runs on.
- Chrome shipped these WebAssembly features in: mutable globals 74,
  sign-extension 74, non-trapping float-to-int 75, bulk memory 75,
  multi-value 85, SIMD 91, **reference types 96**, exception handling 95,
  tail calls 112 **[source]**
  ([features.json of webassembly.org](https://github.com/WebAssembly/website/blob/main/features.json)).
  So Chromium 94 has everything Rust enables by default **except reference
  types**.

### 2. The standard Rust toolchain and wasm-bindgen, not Samsung's Emscripten

- Samsung documents WebAssembly on televisions from Tizen 5.5 (2020), and
  ships a modified Emscripten SDK with television extras (a low-level
  player, sockets) **[excerpt]**
  ([WebAssembly on Samsung TV](https://developer.samsung.com/smarttv/develop/extension-libraries/webassembly/webassembly.html)).
  No mention of Rust or `wasm-bindgen` was found there: **not confirmed**
  either way.
- That SDK is a C and C++ toolchain. paapeOS needs none of its extras: the
  player is reached from the page (point 4), and the server by `fetch`.
  `wasm32-unknown-unknown` with `wasm-bindgen` keeps one toolchain, the one
  `rust-toolchain.toml` pins, and adds no C.
- Rust enables `multivalue` and `reference-types` by default since 1.82,
  and `bulk-memory` and `nontrapping-fptoint` since 1.87 **[source]**
  ([rustc book, wasm32-unknown-unknown](https://github.com/rust-lang/rust/blob/master/src/doc/rustc/src/platform-support/wasm32-unknown-unknown.md),
  [Rust blog, 2024-09](https://github.com/rust-lang/blog.rust-lang.org/blob/master/content/webassembly-targets-change-in-default-target-features.md)).
  The official way to reach engines without them is `-Ctarget-cpu=mvp` and
  a rebuilt standard library on a nightly compiler **[source]** (same
  pages), which this repository does not use.
- What actually breaks on Chromium 94 was found by building **[measured]**:
  with the defaults, `wasm-bindgen` 0.2.130 keeps JavaScript values in an
  `externref` table (it enables this when the module says it was built with
  reference types **[source]**,
  [cli-support](https://github.com/wasm-bindgen/wasm-bindgen/blob/main/crates/cli-support/src/lib.rs)).
  With `-C target-feature=-reference-types` for this target
  (`.cargo/config.toml`) the glue has no `externref`, and the module passes
  `wasm-tools validate --features wasm1,mutable-global,sign-extension,saturating-float-to-int,bulk-memory,multi-value`,
  on stable Rust, with the standard library as shipped. CI runs that
  validation. Whether the engine of the television accepts it is the first
  thing the prototype shows: if the page draws, it did.
- The generated glue tests for `WebAssembly.instantiateStreaming` and
  `FinalizationRegistry` before using them **[source]**
  ([js/mod.rs](https://github.com/wasm-bindgen/wasm-bindgen/blob/main/crates/cli-support/src/js/mod.rs)).
  It is built with `--target no-modules`: one classic script, no ES module.
- How a packaged application's files are served (`file:` or another
  scheme), and whether `fetch` reads a packaged `.wasm`, are **not
  confirmed**. The page therefore reads the module with `XMLHttpRequest`
  and gives the bytes to the glue; that is the only script written by hand.
- Size **[measured]**: 536 KB of WebAssembly (opt-level `s`, fat LTO), 154 KB
  in the package, with `paapeos-core`'s types and `serde_json` inside.

### 3. Drawing: the DOM, from the blocks; read from three metres; a remote only

- The module turns a `Screen` of the server into rows (a set of cards is a
  row of tiles, a table a row of its lines, a notice a sentence) and writes
  HTML. A canvas would mean writing text layout, focus rings and scrolling
  again, for no gain a prototype can show; the DOM gives text, and the
  browser's compositor moves it. Only `transform` and one class change when
  focus moves, so a key costs no layout. The page measures frames per
  second while focus moves, so this choice is checked, not assumed.
- A web application on a UHD television is given a 1920x1080 page
  **[excerpt]**
  ([managing screen resolution](https://developer.samsung.com/smarttv/develop/guides/fundamentals/managing-screen-resolution.html));
  a way to get a 3840x2160 interface is **not confirmed**. Every size in
  the style sheet is a share of the page's width (one `rem` is 1/96 of it),
  so the layout is the same whatever the page turns out to be; no text is
  under 24 px of a 1920 page, and state is always a word next to its
  colour. The diagnosis page prints the page's and the screen's size.
- Arrows, Enter and Back reach the page with no registration; Back is key
  code 10009 **[excerpt]**
  ([remote control](https://developer.samsung.com/smarttv/develop/guides/user-interaction/remote-control.html)).
  Back at the first screen must ask before leaving, and
  `tizen.application.getCurrentApplication().exit()` closes the application
  **[excerpt]**
  ([terminating applications](https://developer.samsung.com/smarttv/develop/guides/fundamentals/terminating-applications.html)).
  The prototype goes back one place, and at the first one asks for the key
  a second time. The rules of focus and of going back are plain Rust,
  tested without a browser.

### 4. Playing: AVPlay, not `<video>`

- AVPlay (`webapis.avplay`, loaded with `$WEBAPIS/webapis/webapis.js`)
  lists a file's tracks with `getTotalTrackInfo` and changes them with
  `setSelectTrack`, valid only when ready, playing or paused **[excerpt]**
  ([using AVPlay](https://developer.samsung.com/smarttv/develop/guides/multimedia/media-playback/using-avplay.html),
  [AVPlay API](https://developer.samsung.com/smarttv/develop/api-references/samsung-product-api-references/avplay-api.html)).
  2023 televisions decode HEVC up to 3840x2160 at 120 frames **[excerpt]**
  ([2023 video specifications](https://developer.samsung.com/smarttv/develop/specifications/media-specifications/2023-tv-video-specifications.html)).
- What Samsung says of `<video>` for several audio tracks and subtitles,
  the privilege AVPlay needs, the exact fields of a track's `extra_info`,
  and which containers a 2023 television opens are **not confirmed**.
  Reports from other projects (not official) say track languages can come
  empty and a change of audio track can be refused or ignored on some
  versions.
- Decision: the client plays with AVPlay, because choosing audio and
  subtitles in large files is the requirement and only AVPlay documents it.
  The prototype's check opens the address it is given, prepares it, prints
  every audio and subtitle track as the player describes it, plays three
  seconds, reads the position, and asks for the second audio track and the
  first subtitle, printing each answer. Nothing is bound at build time: in
  a browser the check reads "not on this device".

### 5. Opening another application

- `tizen.application.launch` and `launchAppControl` need
  `http://tizen.org/privilege/application.launch`, a public privilege
  **[excerpt]**
  ([Application API](https://docs.tizen.org/application/web/api/6.5/device_api/tv/tizen/application.html)).
- Whether a third-party application may open a streaming service's
  application on a television, its id, and any way to open it on a given
  title are **not confirmed**; ids circulate only in other projects.
- Decision: the manifest asks for `application.launch` and
  `application.info`; the check says whether the id it is given is
  installed and, on the centre key, opens it and prints the television's
  answer. No id is written in this repository.

### 6. Privileges

- A package's distributor signature sets its privilege level, public,
  partner or platform; partner certificates are for developers registered
  as partners, and platform is for the vendor **[excerpt]**
  ([signing certificates](https://docs.tizen.org/application/web/tutorials/sign-certificate));
  "the distributor signature determines the API set that the application
  can use" **[source]**
  ([tizen-docs](https://github.com/Samsung/tizen-docs/blob/master/docs/application/web/guides/concepts/signing-certificates.md)).
- Decision: public privileges only (`internet`, `application.launch`,
  `application.info`, `tv.inputdevice`, `productinfo`). A list of the television interfaces that need
  partner level is **not confirmed**; anything that turns out to need it is
  left out, since a household cannot be asked to become a partner.

### 7. HTTPS with the house's own authority

- No documented way was found to make a television, or a packaged
  application, trust a private certificate authority: **not confirmed**. A
  forum thread (not official) reports calls to a server with such a
  certificate simply failing.
- A second obstacle was found here **[measured]**: the paapeOS server sends
  no `Access-Control-Allow-Origin`, so a page that does not come from the
  server is refused its answers by a browser. Whether a television relaxes
  that for a package whose manifest lists the origin (`<access>`) is **not
  confirmed**.
- Decision: the check asks the server's `/api/v1/version` and tells apart
  "answers over https", "answers, but over http", "there, but its answer is
  closed to this page" (the second obstacle) and "no answer" (unreachable,
  or the certificate is refused: a page is told no more). If the house's
  authority is refused, the ways out are a certificate from a public
  authority for the server's name (ADR 33 already separates trust from
  reach) or serving the application's page from the server itself; if the
  answers are closed, the server needs a setting that allows the
  television's origin. Both are decided after the photograph, not here.

### 8. Packaging and signing

- A `.wgt` is a Zip archive, entries deflated or stored, with exactly one
  `config.xml` at its root **[source]**
  ([W3C packaging, editor's draft](https://github.com/w3c/packaged-webapps/blob/gh-pages/packaging/index.html)).
  `paapeos tv pack` writes it in Rust, with no dates, so the same files
  give the same bytes **[measured]** (`unzip -t` accepts it).
- A Tizen package needs an author signature (`author-signature.xml`) and at
  least one distributor signature (`signature1.xml`), XML signatures with
  RSA-SHA256 over the SHA-256 of every file **[source]**
  ([tizen-docs](https://github.com/Samsung/tizen-docs/blob/master/docs/application/web/guides/concepts/signing-certificates.md),
  [W3C widget signatures, editor's draft](https://github.com/w3c/packaged-webapps/blob/gh-pages/digsig/index.html),
  and Samsung's own signer,
  [packageSigner.js](https://github.com/Samsung/webIDE-common-tizentv/blob/master/lib/packageSigner.js)).
- For a Samsung television the author and distributor certificates are
  issued by Samsung's service to a Samsung account, and the distributor
  certificate carries the privilege level and one entry per device id
  (DUID) **[source]**
  ([samsungCertificateManager.js](https://github.com/Samsung/webIDE-common-tizentv/blob/master/lib/samsungCertificateManager.js)).
  That televisions refuse the default Tizen distributor certificate is
  reported by other projects only; how long each certificate is valid, how
  many devices one distributor certificate may list, and how long an
  application installed in developer mode stays are **not confirmed**. The
  roadmap asks the prototype for the last one: note the date of
  installation.
- Decision: the prototype's package is **unsigned**, and is signed with
  Samsung's tool (`tizen package -t wgt -s <profile> -- <file>`, which
  re-signs a package **[source]**,
  [tizen-docs, command line](https://github.com/Samsung/tizen-docs/blob/master/docs/sdk-tools/baseline-sdk/common-tools/command-line-interface.md)).
  Signing in Rust is possible: the signer's template is public and small.
  It is left for the client itself, because the certificates come as
  PKCS#12 files whose reading needs a dependency to choose, and because a
  signature can only be proved right by a television accepting it. Keys
  and certificates are the owner's: they are named by path and never enter
  this repository.

### 9. What the television showed

One television, a Samsung QN90C, measured on 2026-12-20 and 2026-12-21
([#43](https://github.com/Mpaape/paapeos/issues/43),
[#44](https://github.com/Mpaape/paapeos/issues/44)). It says nothing about
other models or firmware.

| Question | Measured | Answer on that television |
|---|---|---|
| Engine | 2026-12-20 | Tizen 8.0, Chromium 108, a 1920x1080 page; WebAssembly reference types and SIMD accepted |
| Speed | 2026-12-20 | first screen in 709 ms, WebAssembly start in 558 ms, 56.5 frames per second |
| Signing and installing | 2026-12-20 | a signed package, made with a Samsung Partner certificate, installed and launched; a later signed update installed too (2026-12-21) |
| Player | 2026-12-20 | AVPlay played a 20-second HEVC MKV (1080p, two AAC audio tracks, two SRT subtitle tracks), accepted track changes, and first prepared it in 564 ms; it sent the cookie and byte-range requests |
| Another application | 2026-12-20 | Moonlight opened from paapeOS, and paapeOS came back afterwards |
| A private authority | 2026-12-20 | the web view refuses it (`ERR_CERT_AUTHORITY_INVALID`) |
| Way around it | 2026-12-21 | the Rust TLS worker of [ADR 47](0047-tizen-https.md), with the authority given at packaging, verified chain and name; device approval, the signed-in home screen and the session kept after reopening were confirmed |
| Playback from the server | 2026-12-21 | synthetic HEVC through the loopback relay, over verified HTTPS to a real `paaped` backed by a disposable Plex fixture: one video, two audio and two subtitle tracks, byte ranges and session revocation verified |

Measured again on 2026-12-22, with the installed application, a deployed
server and a household's own library:

| Question | Answer on that television |
|---|---|
| Where the picture goes | `setDisplayRect` counts in 1920x1080 whatever the panel; with `PLAYER_DISPLAY_MODE_LETTER_BOX` a test picture showed its four edges and a round circle. The black bars of a wide film are the film's |
| Subtitles | `onsubtitlechange` gives how long a line stays as text, not as a number, and the words with `<br>`, carriage returns and a closing NUL |
| While it seeks | AVPlay blocks the page: a name to resolve or a new connection waited 30 seconds, so the relay keeps one connection open. A jump then takes about half a second |
| A 1080p H.264 episode | plays in real time, with its sound |
| A 3840x2160 HEVC film of about 90 Mbit/s | does **not** play in real time over the wire: 84 to 87 of every 100 seconds. The television's wired port is 100 Mbit/s, whatever the cable |

Still not known:

- How long an installation made in developer mode stays. It needs that
  television and elapsed time; the first signed installation was reported on
  2026-12-20. Stopped working on: not yet seen.
- Whether public privileges alone would have been enough: the measured
  package was signed at partner level.

### 10. Its language and its name

The application speaks English, Spanish or Portuguese, from one table of
sentences built into the module. Which one is chosen once, when it starts:
the package's setting `lang` when it has one, else the television's own
(`navigator.language`), else English. The server is told it with
`Accept-Language`, so that what the server draws comes in the same language.
The name a television asks to be approved under is the package's setting
`name`, such as the room it is in, else "Television" and the model the
platform says (the product information of Tizen, which needs the public
privilege `productinfo`; on Android TV the host of the page hands it over).
Neither is asked of the server: both are needed before anybody signed in.

## Consequences

- One toolchain. The module is checked by a CI job of its own (lint for the
  target, the minimum Rust, the feature validation, a real Chrome, the
  package), and the rest of the workspace compiles none of the browser
  code: on other targets the crate is its rules and their tests.
- `.cargo/config.toml` now sets a flag for `wasm32-unknown-unknown`. It
  applies to anything built for that target from this repository.
- The television draws the media, the requests and the games, each from the
  server's own answers, and no other screen of the server: until 2026-12-23
  it drew whatever screen the server sent.
- The words of the checks are English only: only who develops the
  application sees them.
- The TV module signs in by device approval (ADR 12): the home screen
  asks for a code, shows it for a person to approve, collects the
  credential and keeps it in the page's storage, and sends it as a
  bearer token on the requests.
- What section 9 does not answer stays open.

## Alternatives

- **Samsung's Emscripten SDK** (C or C++, or Rust through
  `wasm32-unknown-emscripten`): a second, vendor-pinned toolchain for
  extras paapeOS does not need. Kept in mind only if the standard target
  proved unable to load.
- **A canvas, or WebGL**: full control of every pixel, and all of text,
  focus and accessibility to write again. Reconsidered only if the frame
  counter shows the DOM cannot keep up.
- **`<video>`** for playback: simpler and the same on every browser, but
  nothing confirmed says it can choose audio and subtitle tracks in the
  files a household keeps.
- **A hosted application** (the package only redirects to a page the
  paapeOS server serves): no cross-origin question and no reinstall to
  update, but the television's interfaces may not be given to a remote
  page (**not confirmed**), and the server would carry a front end. It is
  the fallback named in point 7.
- **JavaScript or TypeScript**, as television applications are usually
  written: against the first premise of the project.

# Put paapeOS on a television

`crates/paapeos-tv` is paapeOS on a television: one WebAssembly module in Rust
with what is done there, which is watching, asking for a title and playing.
The same module goes on a Samsung television (Tizen,
[ADR 38](../adr/0038-television-client-on-tizen.md)) and on one with Android TV
([ADR 46](../adr/0046-television-client-on-android-tv.md)).

This page puts it on each from the files of a
[release](https://github.com/Mpaape/paapeos/releases), says what is there, and
then how to [build it yourself](#build-the-module). It is still a prototype:
[what one television showed](#what-one-television-showed) says what was seen on
a real one.

## On a television with Android TV

The release has the application ready and signed, `paapeos-android-tv-X.Y.Z.apk`.
It is for every processor, and has no server in it: it asks for the address
[at the first start](#the-first-start). A house whose server keeps it
([offer programs to your devices](offer-programs-to-devices.md)) has it on the
page **Get the applications** too.

1. Download it, and check it as [verify a release](verify-a-release.md) says.
2. On the television, turn on the developer options (in Settings, About, press
   the build number seven times) and allow debugging over the network.
3. From a computer with Android's `adb`:

   ```sh
   adb connect 192.0.2.20
   adb install paapeos-android-tv-X.Y.Z.apk
   ```

A later version is installed over it in the same way (`adb install -r`), and
keeps the address and the sign-in. It is an application apart from the phone's.

To have the address already in it, [pack your own](#pack-and-install-for-android-tv).

## On a Samsung television

A Samsung television installs only what is signed for that very television, so
no release can carry the package ready: you make it, with the `paapeos` command
and one file of the release, and sign it with your own certificate. Nothing is
compiled.

```sh
paapeos tv pack --server https://paapeos.example.org --out paapeos-tv.wgt
```

Without `--module` the command asks, then downloads `paapeos-tv-module-X.Y.Z.zip`
of its own version, and uses it only when the release's signed `SHA256SUMS`
lists it. `--yes` does it without asking. With no network, download the file
elsewhere and give it: `--module paapeos-tv-module-X.Y.Z.zip`.

Then [sign and install it](#sign-and-install). `--server` is worth giving: the
television has nothing to write, and it is the only way for a house that signs
its own certificates, with `--ca-certificate` naming the public certificate of
its authority ([HTTPS on a Tizen television](#https-on-a-tizen-television)).

## The first start

A package with no server in it asks for the **Server address**. Write the address
you open paapeOS at with the letters on the screen, or choose the field to use
the television's own keyboard; `https://` is already there. **Connect** asks
the server whether it is there and is paapeOS, and goes on to
[the sign-in](#signing-in). Nothing is kept until a paapeOS answered. The
address is then kept on the television, and
[**This television**](#this-television) changes it.

On a Samsung television an address written there works over `https` with a
public certificate only: the package can hold no other authority once it is
signed ([ADR 47](../adr/0047-tizen-https.md)). For any other house, pack with
`--server`. An Android television also reaches a server at `http://`, and
trusts the authorities its system does.

## Build the module

From here on the page is for who builds paapeOS. `packaging/tv/build.sh X.Y.Z .`
writes the module file of a release from this tree (on Linux, with Clang), and
the same tree gives the same bytes. By hand, you need the WebAssembly target and the `wasm-bindgen` tool, in the version
of the library in `Cargo.lock`:

```sh
rustup target add wasm32-unknown-unknown
cargo install wasm-bindgen-cli --locked --version \
    "$(sed -n '/^name = "wasm-bindgen"$/{n;s/^version = "\(.*\)"/\1/p;}' Cargo.lock)"

cargo build -p paapeos-tv --target wasm32-unknown-unknown --profile tv --locked
wasm-bindgen --target no-modules --no-typescript --out-dir dist \
    target/wasm32-unknown-unknown/tv/paapeos_tv.wasm
```

`.cargo/config.toml` builds this target without WebAssembly reference
types, which the oldest engine (Chromium 94) lacks. To check the result
against that engine's features:

```sh
cargo install wasm-tools --locked
wasm-tools validate \
    --features wasm1,mutable-global,sign-extension,saturating-float-int,multi-value \
    dist/paapeos_tv_bg.wasm
```

## HTTPS on a Tizen television

For an installed application on a television with Tizen WebAssembly worker
sockets, build the TLS worker alongside the module above. The build needs
Clang and LLVM with WebAssembly support. The same package command accepts
any HTTPS origin. Use the public roots by default, or supply the public
PEM certificate of the issuing CA for an internal service.

```sh
cargo build -p paapeos-tv-tls --target wasm32-unknown-unknown --profile tv --locked
wasm-bindgen --target no-modules --no-typescript --out-dir dist \
    target/wasm32-unknown-unknown/tv/paapeos_tv_tls.wasm
paapeos tv pack --module dist --server https://tv.example.org --out public.wgt
paapeos tv pack --module dist --server https://lab.example.org \
    --ca-certificate root-ca.pem --out private.wgt
```

The worker checks the server name and chain with the selected roots. Supply
one CA certificate per package. Keep the signing key with the issuer.
Repack and sign again when rotating the CA or changing the server address.
Without the worker files the original browser transport remains available.

On first launch, approve the television from a phone: see
[signing in](#signing-in). Reopening the application resumes a pending
approval until the code expires.
If the server takes no more requests for now, the television waits a minute
before trying again. Return there leaves the application, on
the second press; opened from [this television](#this-television), it goes
back to it.

For playback, choose a library in the bar and a title, as
[watching a title](#watch-a-title) says. The player inside paapeOS needs a
configured Plex source and the media catalogue API in ADR 48. The TV then
decodes the original file, and Return stops playback and closes the local
relay.

## Open it in a browser

A browser has none of a television's interfaces; the application says so
and keeps working. Copy the page next to the module and serve the
directory with any static file server:

```sh
cp crates/paapeos-tv/app/* dist/
```

Then open `index.html` from that server. Values in the address stand in
for what a package carries:

| In the address | What it sets |
|---|---|
| `?server=https://paapeos.example.org` | the paapeOS server |
| `&media=https://media.example.org/film.mkv` | what the player check opens |
| `&app=org.example.player` | the application the last check opens |
| `&start=diagnosis` | open on the diagnosis page |

The arrows move, Enter opens, Escape or Backspace is the return key. The
server sends no `Access-Control-Allow-Origin`, so pages at another
origin cannot read its answers. To use sign-in on Tizen without cross-origin
access, serve the built page from the server itself. Set `PAAPEOS_TV_ASSETS`
to the `dist` directory before starting paaped; the server then serves only
the known TV files at `/tv/` and `/tv/<asset>`. Open
`https://paapeos.example.org/tv/` in the television browser. The page uses
its own origin as the server address, so API requests including device
approval stay same-origin. With the variable unset, the routes return 404.
No CORS permission is added. The test that CI runs does the same in a headless Chrome:

```sh
PAAPEOS_TV_DIST="$PWD/dist" PAAPEOS_TV_CHROMIUM="$(command -v google-chrome)" \
    cargo test -p paapeos-tv --test browser
```

It walks through a house of invented titles with the remote's keys. Set
`PAAPEOS_TV_SHOTS` to a directory to keep a picture of each screen, to compare
with the [visual reference](../design/reference/README.md).

## When something fails

A place that cannot be had shows one screen in the application's language,
with the bar of places still on top: what happened, what to do, and a code
such as `T-NET-000` (the television, the kind, the status of the answer).
Stop the server to see it: after 5, then 10, then every 30 seconds the place
is asked again, and it comes back without a key. **Details** shows what the
machine said. **Report** shows every line that would be sent to your server,
and sends nothing until you press **Send**; one that does not arrive is kept
and offered at the next start. A server that does not take reports says so.

## Pack

```sh
cargo run -p paapeos-cli -- tv pack --module dist --out paapeos-tv.wgt \
    --server https://paapeos.example.org \
    --probe-media https://media.example.org/film.mkv \
    --probe-app org.example.player
```

`--module` is the directory `wasm-bindgen` wrote, or the module file of a
release. The server's address and the probes are written into the package's
copy of the page, and its manifest may reach those origins only. They are
yours: the package is not for sharing. Every option can be left out: without
`--server` the television asks for the address, and the diagnosis page reads
"not asked" for a check with nothing to try. A package made from the directory
has no picture of its own; one made from the module file does.

Two more settings are written into the page the same way, and `pack-android`
takes them too:

- `--lang pt` (`en`, `es` or `pt`): the language the application speaks.
  `PAAPEOS_LANG` counts too. Without either the application speaks the television's own language when it is
  one of the three, else English. In a browser, `?lang=es` does the same.
- `--name "Living room"`: what the television is called. It asks to be
  approved under that name and is listed by it under Devices. Without it the
  name is "Television" and the model the television says it is.

Both are public, as everything in the page is.

## Signing in

A television that needs a user asks for access by itself when it opens. Over
the moon it shows the verification code: two digits on the local network, six
from anywhere else. The panel at the left says what to do: read the QR code
with a phone that is signed in, and give the code. An administrator can open
the address of the server instead, where the request is listed; anybody else
needs the QR code. The television goes on by itself once somebody approves it.

**New code** has the focus, and asks for another at any time. A request that
nobody answers in five minutes is asked again by itself, twelve times, which
is an hour; then the television waits for its remote, because the
administrators are told of each request. After a refusal, or a code that did
not match, it asks again only when somebody presses the button.

Up from the button reaches the bar of places. To leave, press Return twice: it
never goes back to a place that would only ask for the sign-in again. A server
older than the verification code is signed in to by the short code of eight
letters, on its `/device` page.

## The home, the bar of places and a title's page

The home shows one title large, the one to go on with or the newest, with
what to do with it, and under it the shelves the server answers: Continue
watching, Recently added, then one for each library. Every picture comes from
the server with the device's credential, in groups; the package holds none.
A title without a picture shows its name in its place.

The bar on top names the places in the order of the person's menu
(`GET /api/v1/menu`), and a module they turned off is not there: Home, the
first four libraries by their own names, Games, Requests (when the server
follows them) and Search. With more libraries than fit beside the other
places, two to four are named and **Library** comes after them and shows them
all. A server from before the menu keeps the same bar in its old order. Up
from the first row reaches the bar, down goes back to where focus was. The
place you are in is underlined. A place your account may not open is not
there.

The gear at the right end is [this television](#this-television). Services,
apps of the platform, activity and the system are not on the television: they
are in the shell, the portal, the Android client and the terminal.

A series is one page: what to watch next first, its seasons, and under them
the episodes of the one chosen, each with its length, the point reached and a
mark when it was watched. It opens at the season of the next episode; the
centre key on another season shows it. A film or an episode is watched at
once; **Details** on the home shows its page, and so does **Subtitles** on a
series, for the episode to watch next.

A server without these answers (`GET /api/v1/media/home` is not there) has
the same home made of its catalogue: a shelf for each library, without
pictures, and the first title presented large. A house without a media
server, or with none this person may open, says so in a sentence, with who
can change it.

## This television

The gear shows who is signed in and their role, under which name the
television was approved, the address of the server (elsewhere only the page to
approve the television on is named, beside its code), the language in use and
the version. Where that address was written on the television,
**Change the server address** is beside it; one that came in the package
stays as it is.
**Sign out of this television** asks first, and starts at **Stay**. Signing
out forgets the credential on the television at once and ends its session on
the server. When the server does not end it, the television says so: remove it
under Devices, in the shell or the portal. Then the television shows a new
code, for whoever signs in next, and nothing of what was searched for before.
With nobody signed in, the gear says so and offers **Sign in**.

## Watch a title

Choose a film or an episode. In the flat list of an older server, its title,
synopsis and duration come first: choose Play there. On a television, the media server's own
application plays it (ADR 62): paapeOS asks the server, opens the
application and, when you come back to paapeOS, says what happened. The
server waits for the application to appear as a player and tells it to start
the title, from where it was left.

**It is playing** is said only when the media server shows the title on this
television. Some versions of the application accept the command and play
nothing: then the screen says that the film **did not start**, with what to
choose in the application and **Open** to go back to it; the phone or the
assistant that asked for it says so too. When the player refuses at once, the
application is not opened and the screen says so, with **Back to the title**
and, where it can, **Watch in paapeOS**.

You may have to do this once, in the media server's application:

- sign in to the same media server as the one paapeOS uses;
- allow the television to be controlled by other devices, if the application
  has such a setting (often called remote control, or advertise as player).

When the server finds no player in time, the application stays open and you
choose the title there. When the application was already open, or several
could be this television, paapeOS asks which one it is, even when it knows
only one: it could be in another room. **None of these** is an answer too, and
leaves the choice to you in the application. The answer is remembered on this
television once a title played there, and forgotten when one does not, so the
question may come back. The screen of a title that plays names the player: when
it is another room's, choose **It is not this television**, and paapeOS asks
again.
The server keeps this for ten minutes: back after a whole film, paapeOS is on
the page the film was chosen from.

The player inside paapeOS is used when there is no application for this
kind of television (a browser, for instance), when it is not installed, or
when the television refuses to open it; the screen says which once the film
plays. **Watch in paapeOS** chooses it at any time, and a title begun before
goes on at the point reached. It needs the house at an HTTPS
address and a player of the television's own or a browser's, so an Android
television does not offer it, and it does not play a Jellyfin's files, so for
those titles nothing offers it. Where a film plays in neither, one sentence
says what to do, as installing the application.

Seen on a real Samsung television (Tizen 8.0, December 2026): the application
opens by the identifier the server gives and appears as a player about six
seconds later. Told to play, it accepted and played nothing, which is what
**Open** and choosing the title there are for. Not yet seen: a version that starts on the
title and at the point reached.

## Browse and request a title

Over a film played here, the centre key pauses and shows
the controls: the time, back and forward, and the sound and subtitles by
name; left and right jump, and the remote's play, pause, back and forward
keys work as well. Return hides the controls, then stops playback, and
restores the selected title. Queues are in the shell and the portal.
The server reads the original file in ranges. Decoding happens on the
device, with no server transcoding. On Tizen the native player handles
tracks. In a browser, use the TV page on the same HTTPS origin as the
server. A secure, HTTP-only cookie is restricted to the stream path.
Playback requires an approved device session and a compatible file.

Direct play never starts a conversion, including after an unsupported-codec
error. To make a compatible version explicitly, use the optional
[Studio video presets](set-up-the-studio.md) and choose a pool profile
restricted to a worker that may encode video. This is a separate FFmpeg
job. Keep the NAS out of the profile. Add the resulting file to the
library for direct playback. Leave the presets unconfigured to offer only
the original files.

With a request service configured, choose Search in the bar. Focus starts on
the first letter; the answers come at the right as you write, the best one
large and the others under it, each saying whether it is in the library, on its
way or can be asked for. One that is in the library opens on its own page.
Right from the letters reaches them, left goes back.
To write with the television's own keyboard, choose the field over the
letters. Choosing **Request** shows the title once more with Cancel first:
confirming a series requests every season. The server checks availability
again before submission and audits the action. The phone and desktop use
the visual shell, which keeps groups, search and pinned apps separate.

A person whom a [rule of access](../reference/configuration.md#access) grants
`operate` on the request service asks from their own television, a member
too, with nothing else to set. A member's television shows only what a rule
grants them.

The older way still works: an operator may grant only this write to a viewer
device. Set
`PAAPEOS_MEDIA_REQUEST_SESSIONS` on the server to a comma-separated list of
approved device session IDs, then restart the server. Identify the device
in the sessions list. Never enter access tokens here. The default grants
no viewer writes. Revoking a session also revokes its ability to request.
Remove retired IDs from this setting when devices are replaced.

## Games

With games or gaming computers on the server
([ADR 50](../adr/0050-playing-games.md)), the bar has **Games** and the home
ends with a row of the games of your computers, those the library can play,
and the computers. A
server without them, or that shows this account none, has neither.

The place presents what was played last large (else a favourite, else what
was added lately), then the row **Continue playing**, the games of your
gaming computers, where to play, the
favourites and the library, with the covers the server holds. The home has
**Continue playing** beside **Continue watching**. The library asks for more as you near the end of the row, up to 180
games; its last tile then leads to **Search**, which finds a game of the
library by its name, whether or not it is in the row.

**A game of your computers** goes on at once when one computer has it and can
be used: it is woken when it sleeps, and the streaming application opens. When
several have it, or it cannot be played now, a page says where it would be
played and why, with **Play**, **Change computer** and, when you left it
running, **Give back**
([how to](play-games.md#play-a-game-on-whichever-computer-is-free)).

**The consoles** ([ADR 61](../adr/0061-consoles-through-a-converter.md)) are
tiles after the computers, each with the input it is seen on, whether it is
the one chosen now and whether its video converter answers. Enter loads its
profile in the converter, which takes a few seconds, and then names the input
to choose with the television's remote: paapeOS does not switch it. Going back
meanwhile does not stop the change. Only an operator chooses a console: on a
television signed in with another role the tile says whom to ask, and nothing
is sent.

**A game sent from a telephone**
([how to](play-games.md#send-a-game-to-the-television)) is asked about over
what is on the screen: who sent it, what it is, **Not now** and **Play**. The
television looks for one every five seconds while it is signed in and nothing
plays, opens or is being typed; a film is never interrupted. Return is "not
now".

Name the application that plays a computer's stream when you pack
(`pack` and `pack-android` alike), by the television's own id for it:

```sh
paapeos tv pack --module dist --out paapeos-tv.wgt \
    --server https://paapeos.example.org --stream-app MoonLightS.MoonlightWasm
```

`MoonLightS.MoonlightWasm` is [Moonlight for Tizen](https://github.com/brightcraft/moonlight-tizen);
on Android TV give the application's package name. Pair it with the
computer there, once: paapeOS does not pair and does not stream.

Choosing a computer says each step:

- one that answers: the streaming application is opened;
- one that is off, where this television may wake it: the wake-up is asked
  with the television's own credential and followed until the computer
  answers, then the application is opened;
- one that is off, where it may not: it says so. An operator may wake it, or
  a person `[access]` lets `operate` on it, signed in on their own
  television;
- no `--stream-app`, or one that is not installed: it says so;
- one that was opened a minute ago and still streams nothing: it says what to
  do when the application asks for a PIN.

A Samsung television also gives the application the computer's id, which
Moonlight for Tizen reads to show that computer's applications (read in its
source, not seen on a television). Elsewhere, choose the computer there.

A game of a library opens its page on Android TV, in the application the
television has for an address, such as a browser. On a Samsung television it
says that it does not open there. For links and videos, see
[open videos in an application](open-videos-in-an-application.md#what-happens-on-each-device).

Not yet confirmed on a real television: a controller, waking a sleeping
computer from it, the streaming application opening on a computer, and a
console chosen on a real converter.

## Sign and install

A television installs a package only when it is signed by an author
certificate and a distributor certificate that names that television.
`paapeos tv pack` creates an unsigned package. `paapeos tv sign` and
`paapeos tv install` invoke the installed Tizen Studio CLI (see [Samsung's
command-line guide](https://developer.samsung.com/smarttv/develop/getting-started/using-sdk/command-line-interface.html)).

1. Install Tizen Studio with the TV extension, and in its Certificate
   Manager make a **Samsung** certificate profile for a television: it
   signs you in to a Samsung account and asks for the television's device
   id (DUID). The files are yours: keep them out of any repository.
2. On the television, open Apps, type `12345`, turn Developer mode on and
   enter the address of the computer that will install; restart the
   television.
3. Sign the package with the profile, connect and install. In Device
   Manager, allow installing applications on the connected television:

   ```sh
   paapeos tv sign --profile <profile> paapeos-tv.wgt
   sdb connect 192.0.2.20
   sdb devices                      # the television's serial is the first column
   paapeos tv install --serial <serial> paapeos-tv.wgt
   ```

   Both commands accept `--tizen <file>` if the CLI is not on PATH.
   Signing modifies the package in place. A profile
   made elsewhere is registered with
   `tizen security-profiles add -n <profile> -a author.p12 -p <password> -d distributor.p12 -dp <password>`.

The application appears among the television's apps as paapeOS.

Owners who already use [Apps2Samsung](https://github.com/Apps2Samsung/Apps2Samsung)
can use its configured signing and connection instead of Tizen Studio.
The following command requires its CLI and an existing certificate setup:

```sh
paapeos tv deploy --tv 192.0.2.20 paapeos-tv.wgt
```

Use `--apps2samsung <file>` when the CLI is outside PATH. The tool signs
and installs the package for the television at the address given.
Use `--partner --samsung-cert` if your configured profile uses a Samsung
partner distributor certificate, and `--launch` to open the application
after installing. The command uses the existing certificate setup without
opening a browser for sign-in.

## Pack and install for Android TV

The same module, page and diagnosis page are packaged for Android TV
([ADR 46](../adr/0046-television-client-on-android-tv.md)): an installed
application whose host is a WebView and a small bridge to the system
(leaving, opening another application or address, and the player). You
need the Android SDK (build tools, a platform) and a JDK; the packer
finds the SDK in `--sdk` or `ANDROID_HOME`:

```sh
cargo run -p paapeos-cli -- tv pack-android --module dist \
    --out paapeos-tv.apk --server https://paapeos.example.org \
    --probe-media https://media.example.org/film.mkv \
    --probe-app org.example.player
adb install paapeos-tv.apk
```

Without `--module`, the module file of the release is downloaded, as
[above](#on-a-samsung-television); `--unsigned` leaves the signing to a key
kept elsewhere. With no `--keystore` the application is signed with a debug keystore
made for the occasion, which is enough to install and try it; with
`--keystore` and `--key-alias`, its password comes from
`PAAPEOS_ANDROID_KEYSTORE_PASSWORD`. The application appears among the
television's apps as paapeOS, with a leanback launcher entry. On the
diagnosis page, the player check plays through the host's player and
the last check opens the other application by intent.

## Follow a request and ask for subtitles

**Requests** in the bar, and the row **Requests on their way** on the home,
show what was asked for: asked, approved, searching, downloading with its
percentage and the time left, or why it does not move. The place asks again
every 20 seconds while it is open. Choosing a card that is stuck shows the
why, and what can be done; one that arrived opens the title. When something
arrives the television says so once, and remembers that it did. A server
without this route shows neither the entry nor the row.

The page of a film or an episode shows, beside its words, which subtitles it
has, and **Ask for** each language it misses, yours first. The page then
follows the search for up to two minutes. Without a subtitle manager, or
when the manager does not know the title, nothing is shown.

Not yet confirmed on a real television: that its keyboard opens over the
field, and how the two pages read from the sofa.

## What to photograph

No key opens the diagnosis page: a package made for it starts there. Copy
`crates/paapeos-tv/app`, add this line to the head of the copy's
`index.html`, and pack with `--app` naming the copy:

```html
<meta name="paapeos-start" content="diagnosis">
```

In a browser, `?start=diagnosis` does the same. Move up and down a few times
first, so the frame counter has something to count. Each line is a check:

| Check | What it answers |
|---|---|
| Engine | the Chromium and Tizen versions, the page's size, which WebAssembly kinds the engine accepts, whether `tizen` and `webapis` are there |
| Load time | milliseconds from the start of the page to the first screen |
| Frames while navigating | frames per second, the longest frame and how many were slow, measured for 0.7 s after every key |
| Server | whether the server answers over https, and if not, which of the reasons a page can tell apart |
| Player | whether the television's player (AVPlay on Tizen, the host's player on Android TV) opens the media address, every audio and subtitle track it finds, whether it plays and changes track |
| Open another app | whether the application is installed; the centre key on this line opens it |

The centre key on a line runs that check again (on Frames, it starts the
count again). Note the date of installation too, and the date it stops
working.

## What one television showed

A Samsung QN90C with Tizen 8.0 (Chromium 108, a 1920x1080 page), on
2026-12-20 unless another date is given. The whole list is in section 9 of
[ADR 38](../adr/0038-television-client-on-tizen.md).

| Check | Result |
|---|---|
| Engine | WebAssembly reference types and SIMD accepted |
| Load time | first screen in 709 ms, WebAssembly start in 558 ms |
| Frames while navigating | 56.5 per second |
| Server | the web view refuses a private authority; the package's own TLS worker reached the server over verified HTTPS (2026-12-21) |
| Player | a 20-second HEVC file at 1080p with two audio and two subtitle tracks played and changed track; first prepared in 564 ms |
| Open another app | it opened, and paapeOS came back afterwards |

Still open: how long an application installed in developer mode stays (the
first signed installation was reported on 2026-12-20), and the installed
application against a deployed server with a real library.

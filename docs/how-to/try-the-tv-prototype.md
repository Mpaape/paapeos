# Try the television prototype

`crates/paapeos-tv` is a prototype of paapeOS on a Samsung television
(Tizen): one WebAssembly module in Rust, a home screen of rows drawn from
the server's blocks, and a diagnosis page. It exists to answer, on a real
television, what [ADR 38](../adr/0038-television-client-on-tizen.md) could
not confirm. This page builds it, opens it in a browser, packs it, and says
how the package is signed and installed with Samsung's tools.

## Build the module

You need the WebAssembly target and the `wasm-bindgen` tool, in the version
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
    --features wasm1,mutable-global,sign-extension,saturating-float-to-int,bulk-memory,multi-value \
    dist/paapeos_tv_bg.wasm
```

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
No CORS permission is added.

The test that CI runs uses a headless Chrome:

```sh
PAAPEOS_TV_DIST="$PWD/dist" PAAPEOS_TV_CHROMIUM="$(command -v google-chrome)" \
    cargo test -p paapeos-tv --test browser
```

## Pack

```sh
cargo run -p paapeos-cli -- tv pack --module dist --out paapeos-tv.wgt \
    --server https://paapeos.example.org \
    --probe-media https://media.example.org/film.mkv \
    --probe-app org.example.player
```

The server's address and the probes are written into the package's copy of
the page, and its manifest may reach those origins only. They are yours:
the package is not for sharing. Every option but `--module` can be left
out; the diagnosis page then reads "not asked" for that check.

## Sign and install

A television installs a package only when it is signed by an author
certificate and a distributor certificate that names that television.
`paapeos tv pack` does not sign yet (ADR 38, point 8); Samsung's tools do.
The steps below are from Tizen's command-line reference; what is specific
to televisions was not confirmed from Samsung's pages, which could not be
opened when this was written.

1. Install Tizen Studio with the TV extension, and in its Certificate
   Manager make a **Samsung** certificate profile for a television: it
   signs you in to a Samsung account and asks for the television's device
   id (DUID). The files are yours: keep them out of any repository.
2. On the television, open Apps, type `12345`, turn Developer mode on and
   enter the address of the computer that will install; restart the
   television.
3. Sign the package with the profile, connect and install:

   ```sh
   tizen package -t wgt -s <profile> -- paapeos-tv.wgt
   sdb connect 192.0.2.20
   sdb devices                      # the television's name is the last column
   tizen install -n paapeos-tv.wgt -t <television's name>
   ```

   `tizeThe server sends no `Access-Control-Allow-Origin`, so pages at another
origin cannot read its answers. To use sign-in on Tizen without cross-origin
access, serve the built page from the server itself. Set `PAAPEOS_TV_ASSETS`
to the `dist` directory before starting paaped; the server then serves only
the known TV files at `/tv/` and `/tv/<asset>`. Open
`https://paapeos.example.org/tv/` in the television browser. The page uses
its own origin as the server address, so API requests including device
approval stay same-origin. With the variable unset, the routes return 404.
No CORS permission is added.

The test that CI runs uses a headless Chrome:
```sh
PAAPEOS_TV_DIST="$PWD/dist" PAAPEOS_TV_CHROMIUM="$(command -v google-chrome)" \
    cargo test -p paapeos-tv --test browser
```

## Pack

```sh
cargo run -p paapeos-cli -- tv pack --module dist --out paapeos-tv.wgt \
    --server https://paapeos.example.org \
    --probe-media https://media.example.org/film.mkv \
    --probe-app org.example.player
```

The server's address and the probes are written into the package's copy of
the page, and its manifest may reach those origins only. They are yours:
the package is not for sharing. Every option but `--module` can be left
out; the diagnosis page then reads "not asked" for that check.

## Sign and install

A television installs a package only when it is signed by an author
certificate and a distributor certificate that names that television.
`paapeos tv pack` does not sign yet (ADR 38, point 8); Samsung's tools do.
The steps below are from Tizen's command-line reference; what is specific
to televisions was not confirmed from Samsung's pages, which could not be
opened when this was written.

1. Install Tizen Studio with the TV extension, and in its Certificate
   Manager make a **Samsung** certificate profile for a television: it
   signs you in to a Samsung account and asks for the television's device
   id (DUID). The files are yours: keep them out of any repository.
2. On the television, open Apps, type `12345`, turn Developer mode on and
   enter the address of the computer that will install; restart the
   television.
3. Sign the package with the profile, connect and install:

   ```sh
   tizen package -t wgt -s <profile> -- paapeos-tv.wgt
   sdb connect 192.0.2.20
   sdb devices                      # the television's name is the last column
   tizen install -n paapeos-tv.wgt -t <television's name>
   ```

   `tizen package` signs a package again when it is given one. A profile
   made elsewhere is registered with
   `tizen security-profiles add -n <profile> -a author.p12 -p <password> -d distributor.p12 -dp <password>`.

The application appears among the television's apps as paapeOS.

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

With no `--keystore` the application is signed with a debug keystore
made for the occasion, which is enough to install and try it; with
`--keystore` and `--key-alias`, its password comes from
`PAAPEOS_ANDROID_KEYSTORE_PASSWORD`. The application appears among the
television's apps as paapeOS, with a leanback launcher entry. On the
diagnosis page, the player check plays through the host's player and
the last check opens the other application by intent.

## What to photograph

Open **Diagnosis** from the home screen and move up and down a few times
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
count again). Note the date of installation too: how long an application
installed in developer mode stays is one of the open questions.

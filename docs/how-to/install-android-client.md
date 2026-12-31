# Install the Android client

The Android client opens the paapeOS shell in the phone's system WebView.
You sign in with your name and your password, as in the browser. The app
requires Android 9 (API 28) or later and a 64-bit ARM or x86-64 processor.

The server must serve that shell, which is off by default: set `shell = true`
in `[server]`.

## Install from a release

1. On the phone, open the project's
   [releases](https://github.com/Mpaape/paapeos/releases) and find the newest
   one with Android packages: the client is also released alone, as "paapeOS
   for Android X.Y.Z", between the releases of everything. Download the
   package for the phone's processor:

   | File | For |
   |---|---|
   | `paapeos-android-X.Y.Z-arm64-v8a.apk` | phones and tablets: almost every one |
   | `paapeos-android-X.Y.Z-x86_64.apk` | an emulator, a Chromebook or another device with an Intel or AMD processor |

   A release without these files says why in its notes.

2. Open the file. The first time, Android asks to let the browser (or the
   file manager) install applications: allow it in the screen it leads to,
   and go back. You may take the permission away afterwards.

3. Install the package of a later release in the same way: it goes over the
   one you have, and the sign-in stays. Android refuses a package signed with
   another key, or older than the one installed.

**If you have a debug build, remove it first.** It is signed with another
key, so Android refuses to install the release over it. Removing it forgets
the sign-in: you sign in once more.

To check a package before installing it, see
[Verify a release](verify-a-release.md#check-an-android-package).

A server can also [keep the client for its
devices](offer-programs-to-devices.md): the phone then downloads it from the
server, and is offered newer versions by it. It is at
`https://<your server>/get`, before anybody signs in.

## Install a debug build

Open a successful run of the `client for Android` check on the repository's
Actions page. Download the `paapeos-android-debug` artifact, extract it, and
install `paapeos-android-debug.apk` on the phone. The APK contains native
libraries for both architectures. It is a debug build signed with the build
machine's debug key. It is intended for testing, not a production release.

For a phone or emulator you own, you can also install using Android's SDK:

```sh
adb shell getprop ro.product.cpu.abi
adb install -r paapeos-android-debug.apk
```

When multiple devices are connected, use `adb -s <serial>` for each command.

## Sign in and open a service

1. Open paapeOS on the phone and give the app the HTTPS address of your
   server.
2. Type your name and your password, and press **Sign in**. No other device is
   needed. The page says which server they go to.

The shell opens. The eye in the field shows the password you typed. The app
keeps the name for the next time, and never the password: the phone's password
manager can keep both and fill them in.

A wrong name or password is said on the page, without which of the two. After
ten wrong attempts in ten minutes the page says how long to wait.

With [two-step
verification](sign-in-on-a-new-device.md#with-a-code-of-an-authenticator-app-too)
on, the app asks for the code of your authenticator app next. It may be on this same
telephone: read the code there and come back within five minutes, also when Android
ended the app meanwhile. The app needs version 0.19.0: an older one says that the
password is wrong. Off, the app offers it once after you sign in.

The app asks for a password once some user of the server has one. If you have
none yet, or forgot it, come in one of the ways below and [choose
one](sign-in-on-a-new-device.md#with-your-name-and-your-password).

### With another device

1. Type your name and press **Sign in with another device**. Where no user has
   a password, the page asks for the name alone.
2. The application shows a verification code: two digits on the local network,
   six from anywhere else. Give it to the administrator, who approves the
   request on a device that is already signed in
   ([sign in on a new device](sign-in-on-a-new-device.md)).
3. If you can sign in with this phone's browser, press **Continue in the
   browser** instead: it opens this very request, and you answer it there.
   **Back to the application**, on the page after the approval, returns to the
   application.

The application goes on by itself once the request is approved. A request
lasts five minutes and takes one answer: refused, expired or answered with
another code, the page says which, and **Request again** makes a new one.

You may leave the application while the request waits. It asks the server as
soon as you come back, and goes on with the same request if Android ended it
meanwhile. Come back within the five minutes: an approval that nobody collects
expires with its request.

### With an invitation

Make an invitation from an already signed-in device and scan its QR code with
the phone's camera or QR reader. The link opens in the phone's browser: press
**Open in the application** there. The app shows the invitation; confirm the
sign-in in it. Nothing is used up until you do. There is no API token to type.

The page of the invitation offers the app only on Android and at an HTTPS
address, the only kind the app accepts. The browser cannot tell the page whether the app is
installed: without it, the phone may open its app store, so go back and
press **Get the application** to download it from the server, when it keeps
it, or **Sign in with the browser** instead. The page keeps
the invitation in that tab, also when it is reloaded, for the ten minutes it
lasts. Sharing the
link to paapeOS, or pasting it into the app, works too, as long as it is
the whole link: the page takes the secret off the browser's address bar.

### The server's address

A link of the server's own page can open the application with its address
(`paapeos://<server>/`). Any page can hold such a link, so the application
treats the address as one a stranger typed: it shows it, and asks for your
password, or sends your name, only after you press the button.

The application remembers the address of the server you sign in to: the next
time it goes straight there. When the server does not
answer, the application says so with a short code, asks again by itself and
opens the shell when the server is back; **Change the server** leads to the
form. When something else fails, or after the application ended by itself, it
offers a [report](read-reports.md#from-the-other-applications) for your own
server.

The application's own pages are in the system's language (English, Spanish
or Portuguese; English otherwise).

If the app says that the visual shell is off, the sign-in worked, and the
server does not serve the pages the app shows. Set `shell = true` in
`[server]`, restart the server and press **Try again**.

## Use another server, or sign out

Both are in the shell, in Settings, About. **Use another server** is also in the
menu under the paapeOS mark, and **Sign out** in the control centre:

- **Use another server** asks for its address. The phone stays signed in to
  the present one: type its address again to go back to it. While the app
  connects, **Change the server** does the same.
- **Sign out of this device** asks once, ends the phone's session on the
  server and forgets the credential. If the server cannot be told, the app
  says so, and you end the device from the server's device list.

Sharing an invitation to paapeOS from another app shows the form with it,
whatever the app was showing. Sharing a server's address fills the form only
while the form is open. Anything else you share gets a short message, and
the shell stays where it was.

## Films and downloads

A film or a song in Files plays in the app, however large it is: the app
reads it a piece of 8 MiB at a time. Any other file larger than 64 MiB cannot
be shown in the app, which then says to download it.

**Download**, on a file, shows how far it got and can be cancelled. Once the
file is here, the phone opens it with the application it has for that kind of
file. paapeOS keeps its own copy only until it starts again: to keep the
file, save it from the application that opened it, or go back to paapeOS and
press **Send or save**. A download needs 64 MiB more of free space than the
file's size. The other application is given the file alone, never its address
or your credential.

Keep paapeOS open while a large file downloads: Android may stop it once you go
to another application, since paapeOS runs nothing in the background. If it
stopped, press **Try again**.

## A server with an authority of your own

If your server's certificate comes from an authority of your own ([trust the
house](trust-the-house.md)), install that authority on the phone. Until you
do, the app says that the phone does not know who signed the certificate, and
leads through these steps:

1. Open `http://<your server>` in the phone's browser, with `http`: the page
   there comes [before the browser's
   warning](trust-the-house.md#4-trust-it-on-each-device). **Open the page in
   the browser** in the app leads to the same steps over `https`, where the
   browser warns first.
2. Download the certificate.
3. Open Settings, search for "CA certificate" and tap Install, and choose the
   downloaded file. The names vary from phone to phone.
4. Before anything else, check what was installed. In the same settings open
   Trusted credentials, User, touch the new authority, and compare its
   SHA-256 fingerprint with the one on a device that is already signed in
   (Settings, Certificates, or `paapeos trust status`). If they differ,
   remove the authority and do not press **Try again**: someone between the
   phone and the server may have changed the certificate.
5. Go back to the app and press **Try again**. It needs no restart.

The fingerprint the page in the browser shows is not enough: the page and the
file come over a connection the phone cannot check yet, and someone in the
middle could pass on the true page with another file. To avoid that
connection, or if the browser does not let you go on, bring the certificate
from a device that is already signed in, and start at step 3.

The services the app opens in their own screens are trusted in the same way.
Android then says that the network may be monitored, as it does for any
authority a person installs.

If the app says instead that the certificate expired or is for another name,
installing the authority does not help: repair the certificate on the server.
If it says `BadSignature`, the server's certificate does not match the
authority on the phone, or the server does not hold its key. Only if you made
your authority again, remove the old one from the phone and install the new
one with the steps above; otherwise install nothing, and find out what
answers at that address.

## Links

Links follow the [desktop client's rules](run-the-desktop-client.md):

- A page under a service or web app the server declares (same scheme, host
  and port, under its path) opens in an Android activity of its own.
- A page of the server opens in the shell.
- A video link opens in the application for videos when the server says so: see
  [open videos in an application](open-videos-in-an-application.md).
- **Play**, on a gaming computer, opens Moonlight: see
  [below](#play-a-gaming-computer).
- Any other web or mail address goes to the phone's browser or mail program,
  as does **Continue in the browser** on the page of the verification code.
- The key of [two-step verification](sign-in-on-a-new-device.md#with-a-code-of-an-authenticator-app-too)
  goes to the phone's authenticator app. The recovery codes go to the system's
  share sheet, and **Paste** takes the code that you copied: six digits, and nothing
  else that is in the clipboard.
- Anything else, such as an address with a user name in it or another kind of
  address, is not opened.

The list of services is read from the server and used for half a minute, and
no more than five screens or browser tabs open in ten seconds. A service's
activity stays on the service's own address: a link there that leads
elsewhere does nothing, because the web view does not tell the app whether a
person tapped it. For the same reason a page of your own server could open the
browser or a service without a tap, within that limit. When the list cannot be read, the service is not declared
or nothing on the phone opens a link, a short message says so.

A service's screen has a native bar of paapeOS above the web view, 44 dp
high, with **Back to paapeOS** and **Close**; it stands in a vertical layout
with the page under it, takes its own room, never covers the page's header and
cannot be removed by the page. Android's Back goes back through the service's
own pages and, at the first one, returns to paapeOS.

## Play a gaming computer

The Games section lists the computers that stream games
([`sunshine`](../reference/adapters.md#sunshine)). To play one on the phone:

1. Install [Moonlight](https://moonlight-stream.org) (`com.limelight`) on the
   phone and pair it with the computer there, once. paapeOS does not pair, and
   cannot tell whether the phone is paired.
2. In paapeOS, choose a game under **On your gaming computers** and press
   **Play**: the best computer is chosen and woken when it sleeps. Then press
   **Open Moonlight**, which opens on that computer and starts the game. Or
   press **Play** and the app's name beside a computer that is on.

The app only starts Moonlight: from there on, Moonlight shows its own
messages, for example when the computer is not paired or has no app of that
name. When Moonlight is not installed, or the computer does not answer, paapeOS
says so in a short message; wake the computer from the same section and press
again. When the computer answers without what Moonlight needs to find it,
paapeOS says that too: open Moonlight and choose the computer there. This uses an entry Moonlight keeps for its own shortcuts, read in
version 12.2: a later version may change it.

## The credential

The server credential stays in the app's
Android Keystore-backed storage and is used only for the paapeOS server.
Restarting the app or phone restores the sign-in while the device remains
admitted. End the device from the server's device list to revoke it: at its
next request the app confirms this with the server, forgets the credential
and asks to sign in again. A network failure does not erase it. You can also
[sign out on the phone](#use-another-server-or-sign-out).

## Updates

When the shell opens, at most once every twelve hours, the app asks the
server it is signed in to whether it offers a newer version of the Android
client. It asks no other server, and downloads nothing before you say so. A
server that keeps no Android client, or is too old to offer one, changes
nothing in the app.

When there is a newer version, a page says which one and how large it is:

- **Update** downloads it and opens Android's installer. The download can be
  cancelled, and tried again when it fails. You stay signed in.
- **Later** opens the shell. The app offers it again at a later look.
- **Do not remind me of this version** silences that version. The one after
  it is offered again.

The first time, Android asks you to allow paapeOS to install applications:
allow it in the screen it leads to and go back. If nothing is installed,
press **Update** again. You may take the permission away afterwards.

Before you sign in, the page of the server and the page of signing in say it
above the form: **Version 0.19.0 available**, with **Update**. That opens the
server's own page in the browser, which starts the download and shows the
steps, as on a phone without the application. Installed over the old version,
the new one keeps the server's address and, if you were signed in, your
session. It is said of a server you gave yourself, never of one that a link
brought.

To look by hand, press **Look for an update** on the page that asks for
the server's address, which **Change the server** shows. It asks the server
the app last signed in to, and also offers a version you silenced.

Before it opens the installer, the app checks that the file:

- has the size and the SHA-256 the server said;
- is the paapeOS application, in the version offered, and newer than the one
  installed;
- is signed with the same key as the one installed.

A file that fails a check is removed, and the page says which one failed,
with a link to the release's page when there is one. From there you can
[install the package yourself](#install-from-a-release). Android checks the
key again when it installs. A debug build is signed with another key, so it
cannot update to a release: remove it first.

## Build the APK from source

What follows makes the debug build. The packages of a release are made by
`packaging/android/build.sh <version> <directory>`, unsigned, and signed by
`packaging/android/sign.sh`, both on Linux.

Install the repository's pinned Rust toolchain, the two Android Rust
compilation targets, JDK 17 or 21, Gradle 8.13, and the Android SDK. Install
SDK platform 36, Build Tools 36.0.0 and NDK r28c (`28.2.13676358`). Set
`ANDROID_HOME` to the SDK directory and `JAVA_HOME` to your JDK.

```sh
rustup target add aarch64-linux-android x86_64-linux-android
sdkmanager --install 'platforms;android-36' 'build-tools;36.0.0' 'ndk;28.2.13676358'
```

Run the following from the repository root on Linux. The debug profile uses
no debug symbols to keep the APK small during development.

```sh
ndk="$ANDROID_HOME/ndk/28.2.13676358"
bin="$ndk/toolchains/llvm/prebuilt/linux-x86_64/bin"
staging="$PWD/target/android-inputs"
mkdir -p "$staging/wry" "$staging/jniLibs/arm64-v8a" "$staging/jniLibs/x86_64"
export WRY_ANDROID_PACKAGE=org.paapeos.android
export WRY_ANDROID_LIBRARY=paapeos_android
export WRY_ANDROID_KOTLIN_FILES_OUT_DIR="$staging/wry"
export CC_aarch64_linux_android="$bin/aarch64-linux-android28-clang"
export CC_x86_64_linux_android="$bin/x86_64-linux-android28-clang"
export AR_aarch64_linux_android="$bin/llvm-ar"
export AR_x86_64_linux_android="$bin/llvm-ar"
export CARGO_TARGET_AARCH64_LINUX_ANDROID_LINKER="$CC_aarch64_linux_android"
export CARGO_TARGET_X86_64_LINUX_ANDROID_LINKER="$CC_x86_64_linux_android"
export CARGO_PROFILE_DEV_DEBUG=0
export CARGO_INCREMENTAL=0
cargo build --locked -p paapeos-android --target aarch64-linux-android
cargo build --locked -p paapeos-android --target x86_64-linux-android
target="${CARGO_TARGET_DIR:-target}"
cp "$target/aarch64-linux-android/debug/libpaapeos_android.so" "$staging/jniLibs/arm64-v8a/"
cp "$target/x86_64-linux-android/debug/libpaapeos_android.so" "$staging/jniLibs/x86_64/"
gradle -p packaging/android -PpaapeosAndroidInputs="$staging" verifyDebugApk
```

On Windows, use PowerShell and the Windows NDK compiler wrappers:

```powershell
$ndk = Join-Path $env:ANDROID_HOME 'ndk/28.2.13676358'
$bin = Join-Path $ndk 'toolchains/llvm/prebuilt/windows-x86_64/bin'
$staging = Join-Path (Get-Location).Path 'target/android-inputs'
New-Item -ItemType Directory -Force "$staging/wry", "$staging/jniLibs/arm64-v8a", "$staging/jniLibs/x86_64" | Out-Null
$env:WRY_ANDROID_PACKAGE = 'org.paapeos.android'
$env:WRY_ANDROID_LIBRARY = 'paapeos_android'
$env:WRY_ANDROID_KOTLIN_FILES_OUT_DIR = "$staging/wry"
$env:CC_aarch64_linux_android = "$bin/aarch64-linux-android28-clang.cmd"
$env:CC_x86_64_linux_android = "$bin/x86_64-linux-android28-clang.cmd"
$env:AR_aarch64_linux_android = "$bin/llvm-ar.exe"
$env:AR_x86_64_linux_android = "$bin/llvm-ar.exe"
$env:CARGO_TARGET_AARCH64_LINUX_ANDROID_LINKER = $env:CC_aarch64_linux_android
$env:CARGO_TARGET_X86_64_LINUX_ANDROID_LINKER = $env:CC_x86_64_linux_android
$env:CARGO_PROFILE_DEV_DEBUG = '0'
$env:CARGO_INCREMENTAL = '0'
cargo build --locked -p paapeos-android --target aarch64-linux-android
cargo build --locked -p paapeos-android --target x86_64-linux-android
$target = if ($env:CARGO_TARGET_DIR) { $env:CARGO_TARGET_DIR } else { 'target' }
Copy-Item "$target/aarch64-linux-android/debug/libpaapeos_android.so" "$staging/jniLibs/arm64-v8a/"
Copy-Item "$target/x86_64-linux-android/debug/libpaapeos_android.so" "$staging/jniLibs/x86_64/"
gradle -p packaging/android "-PpaapeosAndroidInputs=$staging" verifyDebugApk
```

If the NDK is outside the SDK, also pass `-PpaapeosAndroidNdk=<path>` to
Gradle. The `verifyDebugApk` task checks both native ELF architectures and
creates `packaging/android/build/outputs/apk/debug/paapeos-android-debug.apk`.
The CI check also verifies its signature, alignment, package, launcher and
SDK metadata with Android Build Tools.

During Cargo's build, Wry generates its Kotlin Android binding files in the
staging directory. The Gradle packaging step makes the generated launcher
activity concrete; the activity for service windows is in
`packaging/android/src/main/kotlin`, with the native bar above its web view.
No generated source is checked into the repository. Application behavior is
implemented in Rust, but for what Android tells an activity alone, in
`packaging/android/src/main/kotlin`: where the system's bars and the keyboard
are, the native bar of a service's screen, and that somebody went back. The
manifest permits the local HTTP
loopback used by the native shell and web services on HTTP; the app requires
HTTPS for the remote paapeOS server and its device credential. Backup of the
app's data is disabled.

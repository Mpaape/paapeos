# paapeos-tv

The paapeOS television prototype: one WebAssembly module, in Rust, that a
Samsung television (Tizen) loads from a small web package. It draws a home
screen of rows from the blocks the paapeOS server sends, is driven by the
remote control alone, and has a diagnosis page that measures, on the real
television, what [ADR 38](../../docs/adr/0038-television-client-on-tizen.md)
could not confirm from documentation.

It began as a prototype, to decide whether the television client is built
this way. A Samsung QN90C with Tizen 8.0, measured on 2026-12-20 and
2026-12-21, said yes; the figures, and what is still open, are in section 9
of that record. The same module is packaged for Android TV as an installed
application (`paapeos tv pack-android`, [ADR 46](../../docs/adr/0046-television-client-on-android-tv.md)):
the page in a WebView host, with a leanback launcher entry and the host's
player. See [how to try it](../../docs/how-to/try-the-tv-prototype.md).

## Playing household media

Choose Library on the television's home screen. After signing in, choose a
source, library and film. On a television the media server's own application
plays it (`src/watch.rs`, ADR 62): the server is asked first, the
application is then opened by the identifier the server gives, and what
happened is asked when paapeOS comes back to the front. The player inside
paapeOS is the fallback, for where there is no such application, and the
screen says why. That player is a direct-play slice on Samsung AVPlay;
the server must offer the media catalogue and an HTTPS stream. The TV passes
the stream's short-lived cookie to AVPlay rather than sending the device
credential to the player. Use the arrows and centre key to pause/resume or
select native audio and subtitle tracks. Return stops the film and goes back
to the title. The Android TV host does not yet support catalogue playback.

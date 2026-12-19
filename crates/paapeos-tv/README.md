# paapeos-tv

The paapeOS television prototype: one WebAssembly module, in Rust, that a
Samsung television (Tizen) loads from a small web package. It draws a home
screen of rows from the blocks the paapeOS server sends, is driven by the
remote control alone, and has a diagnosis page that measures, on the real
television, what [ADR 38](../../docs/adr/0038-television-client-on-tizen.md)
could not confirm from documentation.

It is a prototype: it decides whether the television client is built this
way. The same module is packaged for Android TV as an installed
application (`paapeos tv pack-android`, [ADR 45](../../docs/adr/0045-television-client-on-android-tv.md)):
the page in a WebView host, with a leanback launcher entry and the host's
player. See [how to try it](../../docs/how-to/try-the-tv-prototype.md).

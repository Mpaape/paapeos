//! The `rss-reader` adapter of the guide
//! [Build a native widget](../../../docs/how-to/build-a-native-widget.md),
//! compiled and tested by `cargo test` so the guide cannot fall behind the
//! code.
//!
//! `src/rss_reader.rs` is step 5 of the guide, word for word, and
//! `tests/fixtures/rss-reader/` is step 6. The kernel it builds against
//! (`paapeos_core`) is `kernel/`: the real core with steps 2 and 4 added.
//! The edits to the kernel's own lists (steps 3, 7 to 12) are not here: they
//! only exist in a build that carries the new capability.

mod http;
pub mod rss_reader;

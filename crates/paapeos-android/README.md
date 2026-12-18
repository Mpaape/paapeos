# paapeos-android

The paapeOS client for Android, in Rust. It is the first slice of the native
Android application ([ADR 41](../../docs/adr/0041-android-client-in-rust.md)): a
crate of its own that builds on `paapeos-client` and `paapeos-core`, draws the
screens the server sends as blocks, and holds no rule of its own.

This slice is the skeleton: a window drawn with egui/eframe that `cargo apk`
packages as a debug APK. Signing in by device approval, keeping the credential
in the Android key store, showing the visual shell and opening a service are
not done yet; whether the shell is opened in the system's web view instead of
being redrawn with egui is under review (see the ADR).

- `client` holds the client's rules, shared by every front end of the crate,
  and their tests. It compiles on every target.
- The eframe application and its `android_main` entry point compile for Android
  only, so the workspace's checks on other targets build none of it.

Build the debug APK with `cargo apk build -p paapeos-android`.

#![doc = include_str!("../README.md")]

pub mod client;

#[cfg(target_os = "android")]
mod app;

/// The entry point Android calls when it loads the shared library, on a
/// dedicated activity thread.
///
/// `NativeActivity` looks the function up by this exact name, so it is the
/// one item of the crate that may use an unsafe attribute; nothing else in it
/// is unsafe.
#[cfg(target_os = "android")]
#[allow(unsafe_code)]
#[unsafe(no_mangle)]
fn android_main(android_app: android_activity::AndroidApp) {
    let mut options = eframe::NativeOptions {
        renderer: eframe::Renderer::Glow,
        ..Default::default()
    };
    options.android_app = Some(android_app);
    if let Err(error) = eframe::run_native(
        "paapeOS",
        options,
        Box::new(|cc| Ok(Box::new(app::App::new(cc)))),
    ) {
        eprintln!("{error}");
    }
}

//! The Android application: a window drawn with egui. It compiles for Android
//! only; on every other target the crate is [`client`](crate::client), its
//! rules and their tests.

use eframe::egui;

/// The paapeOS client window.
pub(crate) struct App;

impl App {
    /// Builds the app from the creation context, which the later slices use
    /// for the theme and fonts.
    pub(crate) fn new(_cc: &eframe::CreationContext<'_>) -> Self {
        Self
    }
}

impl eframe::App for App {
    fn update(&mut self, ctx: &egui::Context, _frame: &mut eframe::Frame) {
        egui::CentralPanel::default().show(ctx, |ui| {
            ui.heading("paapeOS");
            ui.label("Approve this device from one already signed in.");
        });
    }
}

//! No picture: on Android, whose terminal (Termux) takes none, and where the
//! crate that makes them does not compile.

use super::Made;
use ratatui::layout::Rect;
use ratatui::Frame;

/// What would draw pictures: there is none.
#[derive(Debug, Clone, Copy)]
pub enum Picker {}

/// The bytes of a picture: there are none.
pub(super) type Drawing = Picker;

/// What draws pictures in this terminal: nothing does.
#[must_use]
pub fn picker() -> Option<Picker> {
    None
}

pub(super) fn drawing(picker: &Picker, _made: &Made) -> Option<Drawing> {
    match *picker {}
}

pub(super) fn show(drawing: &Drawing, _frame: &mut Frame, _place: Rect) {
    match *drawing {}
}

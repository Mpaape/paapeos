//! The picture of the overview: the approved night city, with one arc for
//! each area round its moon. Only for a terminal that takes pixels (kitty's
//! protocol or sixel); never in half blocks, and on no other screen.

#[cfg_attr(target_os = "android", path = "picture/none.rs")]
mod pixels;

pub use pixels::{picker, Picker};

use super::figures::cells::Sign;
use ratatui::layout::{Rect, Size};
use ratatui::Frame;

/// What a picture was made of: made again only when it changes.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Made {
    /// How each area is, in order.
    pub areas: Vec<Sign>,
    /// Its size in cells.
    pub size: Size,
}

/// A picture ready to be drawn.
pub struct Picture {
    /// What it was made of.
    pub made: Made,
    drawing: pixels::Drawing,
}

impl Picture {
    /// Makes the picture for a place. It takes some tens of milliseconds, so
    /// never on the thread that draws. `None` when it cannot be made.
    #[must_use]
    pub fn make(picker: &Picker, made: Made) -> Option<Picture> {
        let drawing = pixels::drawing(picker, &made)?;
        Some(Picture { made, drawing })
    }

    /// Draws it at `place`.
    pub fn draw(&self, frame: &mut Frame, place: Rect) {
        pixels::show(&self.drawing, frame, place);
    }

    /// Whether it is the one for this place.
    #[must_use]
    pub fn fits(&self, place: Rect) -> bool {
        self.made.size == Size::new(place.width, place.height)
    }

    /// Whether it is the one asked for last. Several are made at once while
    /// the areas arrive, and one asked for earlier may be ready later: it
    /// says how things were, and is not shown.
    #[must_use]
    pub fn answers(&self, asked: Option<&Made>) -> bool {
        asked == Some(&self.made)
    }
}

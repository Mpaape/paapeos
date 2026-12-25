//! The painters of a screen's figure (ADR 88): data in, SVG out. One painter
//! a kind, each in its own file; until it is written, its arm of [`paint`]
//! draws the empty place of the figure.

mod day;
mod decks;
mod gauges;
mod links;
mod load;
mod phase;
mod playing;
mod queue;
mod reach;
mod store;
mod tasks;
mod trace;
mod workers;

use paapeos_core::presentation::figure::Figure;

/// The box a figure is drawn in.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Frame {
    /// 390 by 476 units: the telephone, the classic pages, and the middle
    /// column of a computer.
    Phone,
    /// 824 by 680 units: a computer, for the kinds with a wide form.
    Wide,
    /// 40 by 40 units: the small one of an app's icon.
    Mini,
}

/// `figure` as an SVG document. The same data gives the same text.
pub(crate) fn paint(figure: &Figure, frame: Frame) -> String {
    match figure {
        Figure::Gauges { .. } => blank(frame),
        Figure::Load { .. } => blank(frame),
        Figure::Links { .. } => blank(frame),
        Figure::Store { .. } => blank(frame),
        Figure::Day { .. } => blank(frame),
        Figure::Reach { .. } => blank(frame),
        Figure::Playing { .. } => blank(frame),
        Figure::Phase { .. } => blank(frame),
        Figure::Tasks { .. } => blank(frame),
        Figure::Trace { .. } => blank(frame),
        Figure::Workers { .. } => blank(frame),
        Figure::Queue { .. } => blank(frame),
        Figure::Decks { .. } => blank(frame),
        // A kind of a newer core: its place, empty.
        _ => blank(frame),
    }
}

/// Nothing yet: the hollow, dashed place of the figure.
fn blank(frame: Frame) -> String {
    let (width, height, x, y, r) = match frame {
        Frame::Phone => (390, 476, 195, 234, 140),
        Frame::Wide => (824, 680, 412, 340, 200),
        Frame::Mini => (40, 40, 20, 20, 17),
    };
    format!(
        r##"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 {width} {height}"><circle cx="{x}" cy="{y}" r="{r}" fill="none" stroke="#b4bfe6" stroke-width="1.5" stroke-dasharray="6 6"/></svg>"##
    )
}

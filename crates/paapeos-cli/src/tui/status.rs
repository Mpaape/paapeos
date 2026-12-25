//! `paapeos status` on a terminal: the overview of the interface, drawn
//! once and left there. A pipe never gets a drawing.

use super::app::{App, Effect, Msg, Tab};
use super::figures::cells::Pen;
use super::figures::Look;
use super::theme::Theme;
use super::view::overview::{self, WIDE_WIDTH};
use super::{fetch, Turns};
use crate::render::Paint;
use crate::themes::Depth;
use crate::{CliError, Texts};
use paapeos_client::Client;
use paapeos_core::model::Module;
use paapeos_core::presentation::palette::Palette;
use ratatui::backend::IntoCrossterm;
use ratatui::buffer::Buffer;
use ratatui::crossterm::style::{Attribute, ContentStyle, PrintStyledContent, SetAttribute};
use ratatui::crossterm::QueueableCommand;
use ratatui::layout::Rect;
use std::io::Write;
use tokio::task::JoinSet;

/// The most rows a drawing takes before it is cut to its own.
const ROWS: u16 = 60;
/// The widest it grows.
const COLUMNS: u16 = 132;

/// Everything the overview shows, read once.
///
/// # Errors
///
/// [`CliError::Client`] when the overview itself cannot be read; what else
/// cannot be is only not there.
pub async fn read(client: &Client, texts: &Texts) -> Result<App, CliError> {
    let first = Tab::Module(Module::Overview);
    let mut app = App::new(texts.clone(), client.base().to_string(), first);
    app.motion = false;
    app.zone = jiff::tz::TimeZone::system();
    let (screen, sections) = tokio::join!(
        client.screen(Module::Overview),
        super::sections(client, texts.lang())
    );
    app.update(Msg::Sections(sections));
    let turns = Turns::default();
    let mut tasks = JoinSet::new();
    for effect in app.update(Msg::Screen(Module::Overview, Ok(screen?))) {
        if let Effect::Glance(view) = effect {
            let (client, turns) = (client.clone(), turns.clone());
            let section = app.section_id(view);
            tasks.spawn(async move { turns.wait(fetch(&client, view, section, None)).await });
        }
    }
    while let Some(message) = tasks.join_next().await {
        if let Ok(message) = message {
            app.update(message);
        }
    }
    Ok(app)
}

/// The overview as the bytes a terminal `columns` wide reads; `None` when
/// no screen has a figure, and there is nothing to draw but its words.
#[must_use]
pub fn drawing(app: &App, theme: &Theme, columns: u16) -> Option<String> {
    let columns = columns.min(COLUMNS);
    if app.areas().is_empty() || columns < super::view::MIN_WIDTH {
        return None;
    }
    let area = Rect::new(0, 0, columns, ROWS);
    let mut buffer = Buffer::empty(area);
    buffer.set_style(area, theme.base());
    let look = Look {
        texts: &app.texts,
        zone: &app.zone,
        now: app.now,
        wide: columns >= WIDE_WIDTH,
        chosen: None,
    };
    let mut pen = Pen {
        buf: &mut buffer,
        theme,
        area: Rect::new(2, 1, columns - 3, ROWS - 1),
    };
    let data = super::view::read_overview(app);
    let (rows, _) = overview::draw(&mut pen, &data, area, None, true, look);
    Some(bytes(&buffer, rows + 1))
}

/// The first `rows` of a buffer as text with its colours.
pub(super) fn bytes(buffer: &Buffer, rows: u16) -> String {
    let mut out = Vec::new();
    for y in 0..rows.min(buffer.area.height) {
        let row: Vec<_> = (0..buffer.area.width).map(|x| &buffer[(x, y)]).collect();
        for same in row.chunk_by(|a, b| a.style() == b.style()) {
            let text: String = same.iter().map(|cell| cell.symbol()).collect();
            let style: ContentStyle = same[0].style().into_crossterm();
            // A write to memory does not fail.
            let _ = out.queue(PrintStyledContent(style.apply(text)));
            let _ = out.queue(SetAttribute(Attribute::Reset));
        }
        let _ = out.write_all(b"\n");
    }
    String::from_utf8_lossy(&out).into_owned()
}

/// The whole command: the drawing, or the lines of the screen when nothing
/// in it can be drawn.
///
/// # Errors
///
/// As [`read`].
pub async fn status(
    client: &Client,
    texts: &Texts,
    palette: Option<&Palette>,
    paint: Paint,
) -> Result<String, CliError> {
    let app = read(client, texts).await?;
    let depth = Depth::detect();
    let theme = match (paint.color, palette) {
        (false, _) => Theme::new(false).on(depth),
        (true, Some(palette)) => Theme::of(Some(palette), depth),
        // Without a theme the ground is the terminal's, light or dark: only
        // its own sixteen colours are read on it for sure.
        (true, None) if depth == Depth::Console => Theme::of(None, depth),
        (true, None) => Theme::of(None, Depth::Basic),
    };
    let columns = ratatui::crossterm::terminal::size().map_or(80, |(columns, _)| columns);
    if let Some(drawing) = drawing(&app, &theme, columns) {
        return Ok(drawing);
    }
    let screen = client.screen(Module::Overview).await?;
    Ok(paint.lines(&crate::render::screen_said(&screen, texts)))
}

//! `paapeos status` on a terminal: the overview of the interface, drawn
//! once and left there. A pipe never gets a drawing.

use super::app::{App, Effect, Msg, Tab};
use super::figures::cells::Pen;
use super::figures::Look;
use super::theme::Theme;
use super::view::overview::{self, WIDE_WIDTH};
use super::{fetch, Turns};
use crate::config::Settings;
use crate::render::Paint;
use crate::themes::Depth;
use crate::{CliError, Texts};
use paapeos_client::Client;
use paapeos_core::model::Module;
use paapeos_core::presentation::palette::Palette;
use paapeos_core::presentation::ui::Screen;
use ratatui::backend::IntoCrossterm;
use ratatui::buffer::Buffer;
use ratatui::crossterm::style::{Attribute, ContentStyle, PrintStyledContent, SetAttribute};
use ratatui::crossterm::QueueableCommand;
use ratatui::layout::Rect;
use std::io::Write;
use tokio::task::JoinSet;

/// The rows it is drawn for: those of the terminal, within these.
const ROWS: (u16, u16) = (24, 60);
/// The widest it grows.
const COLUMNS: u16 = 132;

/// Whether the overview is drawn: only on a terminal, and not as JSON.
#[must_use]
pub fn is_drawn(settings: &Settings) -> bool {
    settings.terminal && !settings.json
}

/// Everything the overview shows, read once, and the overview's own screen
/// as the server sent it.
///
/// # Errors
///
/// [`CliError::Client`] when the overview itself cannot be read; what else
/// cannot be is only not there.
pub async fn read(client: &Client, texts: &Texts) -> Result<(App, Screen), CliError> {
    let first = Tab::Module(Module::Overview);
    let mut app = App::new(texts.clone(), client.base().to_string(), first);
    app.motion = false;
    app.zone = jiff::tz::TimeZone::system();
    let (screen, sections, menu, version) = tokio::join!(
        client.screen(Module::Overview),
        super::sections(client, texts.lang()),
        client.menu(),
        client.version()
    );
    let screen = screen?;
    app.update(Msg::Sections(sections));
    // The person's menu orders what is told; a server from before it does not.
    if let Ok(menu) = menu {
        app.update(Msg::Menu(menu));
    }
    if let Ok(version) = version {
        app.update(Msg::Version(Ok(version)));
    }
    let turns = Turns::default();
    let mut tasks = JoinSet::new();
    for effect in app.update(Msg::Screen(Module::Overview, Ok(screen.clone()))) {
        if let Effect::Glance(view) = effect {
            let (client, turns) = (client.clone(), turns.clone());
            let section = app.section_id(view);
            tasks.spawn(async move { turns.wait(fetch(&client, view, section, None, None)).await });
        }
    }
    while let Some(message) = tasks.join_next().await {
        if let Ok(message) = message {
            app.update(message);
        }
    }
    Ok((app, screen))
}

/// The overview as the bytes a terminal of so many columns and rows reads;
/// `None` when no screen has a figure, and there is nothing to draw but its
/// words.
#[must_use]
pub fn drawing(app: &App, theme: &Theme, (columns, rows): (u16, u16)) -> Option<String> {
    // The line the shell writes next is on the screen too.
    let rows = rows.saturating_sub(1).clamp(ROWS.0, ROWS.1);
    let columns = columns.min(COLUMNS);
    if app.areas().is_empty() || columns < super::view::MIN_WIDTH {
        return None;
    }
    let area = Rect::new(0, 0, columns, rows);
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
        area: Rect::new(2, 1, columns - 3, rows - 3),
    };
    let data = super::view::read_overview(app);
    let (rows, _) = overview::draw(&mut pen, &data, area, None, true, look);
    let mut out = bytes(&buffer, rows + 1);
    if let Some(notice) = &app.outdated {
        out.push_str(notice);
        out.push('\n');
    }
    Some(out)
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

/// What the command prints: the drawing, or the lines of the overview's own
/// screen, already read, when nothing can be drawn.
fn printed(app: &App, screen: &Screen, theme: &Theme, size: (u16, u16), paint: Paint) -> String {
    drawing(app, theme, size).unwrap_or_else(|| {
        let mut out = paint.lines(&crate::render::screen_said(screen, &app.texts));
        if let Some(notice) = &app.outdated {
            if !out.ends_with('\n') {
                out.push('\n');
            }
            out.push_str(notice);
            out.push('\n');
        }
        out
    })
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
    let (app, screen) = read(client, texts).await?;
    let depth = Depth::detect();
    let theme = match (paint.color, palette) {
        (false, _) => Theme::new(false).on(depth),
        (true, Some(palette)) => Theme::of(Some(palette), depth),
        // Without a theme the ground is the terminal's, light or dark: only
        // its own sixteen colours are read on it for sure.
        (true, None) if depth == Depth::Console => Theme::of(None, depth),
        (true, None) => Theme::of(None, Depth::Basic),
    };
    let size = ratatui::crossterm::terminal::size().unwrap_or((80, 24));
    Ok(printed(&app, &screen, &theme, size, paint))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::args::Cli;
    use crate::config::{Environment, UserConfig};
    use crate::tui::fixtures;
    use clap::Parser;

    fn settings(arguments: &[&str], terminal: bool, dumb: bool) -> Settings {
        let cli = Cli::try_parse_from([&["paapeos"], arguments].concat()).unwrap();
        let environment = Environment {
            stdout_is_terminal: terminal,
            dumb_terminal: dumb,
            ..Environment::default()
        };
        let file = UserConfig::default();
        Settings::combine(&cli.global, file, "config.toml".into(), &environment)
    }

    #[test]
    fn a_pipe_gets_no_drawing() {
        assert!(is_drawn(&settings(&["status"], true, false)));
        assert!(!is_drawn(&settings(&["status"], false, false)), "a pipe");
        assert!(!is_drawn(&settings(&["status"], true, true)), "TERM=dumb");
        assert!(!is_drawn(&settings(&["status", "--json"], true, false)));
        // Colour turned off is still a terminal.
        assert!(is_drawn(&settings(&["status", "--no-color"], true, false)));
    }

    #[test]
    fn the_status_is_the_overview_once() {
        let app = fixtures::app(Tab::Module(Module::Overview), false);
        let plain = Theme::new(false);
        let text = drawing(&app, &plain, (80, 24)).unwrap();
        // Without colour the only codes are those of weight.
        assert!(!text.contains("\x1b[38"), "{text:?}");
        let bare = |text: &str| {
            let mut out = String::new();
            let mut code = false;
            for c in text.chars() {
                match c {
                    '\x1b' => code = true,
                    'm' if code => code = false,
                    c if !code => out.push(c),
                    _ => {}
                }
            }
            out
        };
        let lines: Vec<String> = bare(&text)
            .lines()
            .map(|line| line.trim_end().to_string())
            .collect();
        assert!(lines[2].contains("Fotos não responde"), "{lines:#?}");
        let last = lines.iter().rev().find(|line| !line.is_empty()).unwrap();
        assert!(last.starts_with("  0 Saúde"), "{lines:#?}");
        assert!(lines.len() < 24, "{}", lines.len());
        // With nothing to draw it is the words of the screen.
        let first = Tab::Module(Module::Overview);
        let empty = App::new(Texts::new(app.texts.lang()), String::new(), first);
        assert_eq!(drawing(&empty, &plain, (80, 24)), None);
        assert_eq!(drawing(&app, &plain, (40, 24)), None, "too narrow");
        // Those of the screen that was read, as a pipe gets them.
        let screen = fixtures::machines(false);
        let paint = Paint { color: false };
        let said = printed(&empty, &screen, &plain, (80, 24), paint);
        assert!(said.starts_with("Máquinas\n"), "{said}");
        assert_eq!(
            said,
            paint.lines(&crate::render::screen_said(&screen, &app.texts))
        );
        assert_eq!(printed(&app, &screen, &plain, (80, 24), paint), text);
    }
}

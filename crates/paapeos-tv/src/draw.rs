//! What is on screen, as bands from top to bottom, and its HTML.
//!
//! A band is the application's menu, a part of a server's screen, one check
//! of the diagnosis page or a sentence of the application's own. The HTML is
//! built as text here, so what a television will draw is tested without one;
//! the WebAssembly half only puts it in the page and moves focus.

use crate::diagnosis::Check;
use crate::focus::Position;
use crate::page::{Item, Part, Row, Shape};
use paapeos_core::model::Health;
use paapeos_core::presentation::ui::Tone;
use std::fmt::Write as _;

/// One band of the screen.
#[derive(Debug, Clone, PartialEq)]
pub enum Band {
    /// The application's own menu: the names of the places it leads to.
    Menu(Vec<String>),
    /// A part of a screen the server sent.
    Part(Part),
    /// One check of the diagnosis page.
    Check(Check),
    /// A sentence of the application's own: waiting, no server, a failure.
    Message {
        /// What it is about.
        title: String,
        /// The sentence.
        text: String,
        /// More, in a smaller face.
        detail: Option<String>,
        /// Whether it reports something wrong.
        wrong: bool,
    },
}

impl Band {
    /// How many things in the band take focus.
    #[must_use]
    pub fn length(&self) -> usize {
        match self {
            Band::Menu(names) => names.len(),
            Band::Part(Part::Row(row)) => row.items.len(),
            Band::Check(_) => 1,
            Band::Part(_) | Band::Message { .. } => 0,
        }
    }
}

/// The length of every band, for [`crate::focus::Focus`].
#[must_use]
pub fn lengths(bands: &[Band]) -> Vec<usize> {
    bands.iter().map(Band::length).collect()
}

/// The id of the element of a band.
#[must_use]
pub fn band_id(row: usize) -> String {
    format!("band-{row}")
}

/// The id of the element that slides sideways inside a band.
#[must_use]
pub fn track_id(row: usize) -> String {
    format!("track-{row}")
}

/// The id of the element of a thing that takes focus.
#[must_use]
pub fn item_id(at: Position) -> String {
    format!("item-{}-{}", at.row, at.column)
}

/// Text made safe to put between tags or inside an attribute.
///
/// # Examples
///
/// ```
/// assert_eq!(paapeos_tv::draw::escaped("<a href=\"x\">&</a>"), "&lt;a href=&quot;x&quot;&gt;&amp;&lt;/a&gt;");
/// ```
#[must_use]
pub fn escaped(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    for c in text.chars() {
        match c {
            '&' => out.push_str("&amp;"),
            '<' => out.push_str("&lt;"),
            '>' => out.push_str("&gt;"),
            '"' => out.push_str("&quot;"),
            '\'' => out.push_str("&#39;"),
            c => out.push(c),
        }
    }
    out
}

/// The HTML of every band. Every text is escaped: a title a service sent is
/// never markup.
#[must_use]
pub fn html(bands: &[Band]) -> String {
    let mut out = String::new();
    for (row, band) in bands.iter().enumerate() {
        let id = band_id(row);
        match band {
            Band::Menu(names) => {
                let _ = write!(
                    out,
                    r#"<nav class="band menu" id="{id}"><div class="track" id="{}">"#,
                    track_id(row)
                );
                for (column, name) in names.iter().enumerate() {
                    let _ = write!(
                        out,
                        r#"<div class="item tab" id="{}">{}</div>"#,
                        item_id(Position { row, column }),
                        escaped(name)
                    );
                }
                out.push_str("</div></nav>");
            }
            Band::Part(Part::Headline {
                eyebrow,
                text,
                health,
                facts,
            }) => {
                let _ = write!(
                    out,
                    r#"<header class="band headline {}" id="{id}">"#,
                    health_class(*health)
                );
                tag(&mut out, "p", "eyebrow", eyebrow);
                tag(&mut out, "h1", "", text);
                if !facts.is_empty() {
                    out.push_str(r#"<div class="facts">"#);
                    for (value, label) in facts {
                        let _ = write!(
                            out,
                            r#"<div class="fact"><b>{}</b> {}</div>"#,
                            escaped(value),
                            escaped(label)
                        );
                    }
                    out.push_str("</div>");
                }
                out.push_str("</header>");
            }
            Band::Part(Part::Row(part)) => row_html(&mut out, row, part),
            Band::Part(Part::Notice {
                title,
                tone,
                text,
                detail,
                code,
            }) => {
                let _ = write!(
                    out,
                    r#"<section class="band notice {}" id="{id}">"#,
                    tone_class(*tone)
                );
                tag(&mut out, "h2", "", title);
                tag(&mut out, "p", "text", text);
                tag(&mut out, "p", "detail", detail.as_deref().unwrap_or(""));
                tag(&mut out, "pre", "", code.as_deref().unwrap_or(""));
                out.push_str("</section>");
            }
            Band::Check(check) => {
                let _ = write!(
                    out,
                    r#"<section class="band check" id="{id}"><div class="item result {}" id="{}">"#,
                    check.state.class(),
                    item_id(Position { row, column: 0 })
                );
                tag(&mut out, "span", "name", check.probe.name());
                tag(&mut out, "span", "state", check.state.word());
                tag(&mut out, "span", "value", &check.value);
                for line in &check.details {
                    tag(&mut out, "span", "more", line);
                }
                out.push_str("</div></section>");
            }
            Band::Message {
                title,
                text,
                detail,
                wrong,
            } => {
                let class = if *wrong { "failed" } else { "empty" };
                let _ = write!(out, r#"<section class="band notice {class}" id="{id}">"#);
                tag(&mut out, "h2", "", title);
                tag(&mut out, "p", "text", text);
                tag(&mut out, "p", "detail", detail.as_deref().unwrap_or(""));
                out.push_str("</section>");
            }
        }
    }
    out
}

fn row_html(out: &mut String, row: usize, part: &Row) {
    let shape = match part.shape {
        Shape::Poster => "poster",
        Shape::Panel => "panel",
        Shape::Alert => "alert",
        Shape::Line => "line",
        Shape::Control => "control",
        Shape::Track => "choice",
    };
    let band = match part.shape {
        Shape::Control => "band row controls",
        Shape::Track => "band row choices",
        _ => "band row",
    };
    let _ = write!(out, r#"<section class="{band}" id="{}">"#, band_id(row));
    tag(out, "h2", "", &part.title);
    tag(out, "p", "note", part.note.as_deref().unwrap_or(""));
    let _ = write!(out, r#"<div class="track" id="{}">"#, track_id(row));
    for (column, item) in part.items.iter().enumerate() {
        let _ = write!(
            out,
            r#"<article class="item {shape}{}" id="{}">"#,
            picture(&item.leads),
            item_id(Position { row, column })
        );
        if matches!(
            item.leads,
            crate::page::Leads::Media(crate::media::Target::Film { .. })
        ) || matches!(item.leads, crate::page::Leads::Nowhere)
            && part.shape == Shape::Poster
            && item.subtitle.is_none()
            && item.eyebrow.is_none()
            && !item.lines.is_empty()
        {
            tag(out, "h3", "", &item.title);
        } else {
            item_html(out, item);
        }
        out.push_str("</article>");
    }
    out.push_str("</div></section>");
}

/// The class that gives a control over a film its picture.
fn picture(leads: &crate::page::Leads) -> &'static str {
    use crate::media::Control;
    match leads {
        crate::page::Leads::Playback(control) => match control {
            Control::Toggle | Control::Pause | Control::Resume => " toggle",
            Control::Jump(by) if *by < 0 => " back",
            Control::Jump(_) => " on",
            Control::Choose => " choose",
            Control::Audio(_) | Control::Subtitle(_) | Control::NoSubtitles => "",
        },
        _ => "",
    }
}

fn item_html(out: &mut String, item: &Item) {
    tag(out, "p", "eyebrow", item.eyebrow.as_deref().unwrap_or(""));
    tag(out, "h3", "", &item.title);
    tag(out, "p", "subtitle", item.subtitle.as_deref().unwrap_or(""));
    if let Some((health, label)) = &item.status {
        // The state is a word next to its colour, never the colour alone.
        tag(
            out,
            "p",
            &format!("status {}", health_class(*health)),
            label,
        );
    }
    for line in &item.lines {
        tag(out, "p", "more", line);
    }
    tag(out, "p", "footer", item.footer.as_deref().unwrap_or(""));
}

/// An element with escaped text; nothing at all when the text is empty.
fn tag(out: &mut String, name: &str, class: &str, text: &str) {
    if text.is_empty() {
        return;
    }
    let _ = if class.is_empty() {
        write!(out, "<{name}>{}</{name}>", escaped(text))
    } else {
        write!(out, r#"<{name} class="{class}">{}</{name}>"#, escaped(text))
    };
}

fn health_class(health: Health) -> &'static str {
    match health {
        Health::Up => "up",
        Health::Degraded => "degraded",
        Health::Down => "down",
        Health::Unknown => "unknown",
    }
}

fn tone_class(tone: Tone) -> &'static str {
    match tone {
        Tone::Good => "good",
        Tone::NotConfigured => "not-configured",
        Tone::Failed => "failed",
        _ => "empty",
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::diagnosis::{Probe, State};

    fn item(title: &str) -> Item {
        Item {
            title: title.into(),
            ..Item::default()
        }
    }

    #[test]
    fn every_thing_that_takes_focus_has_its_element() {
        let bands = vec![
            Band::Menu(vec!["Home".into(), "Diagnosis".into()]),
            Band::Message {
                title: "Server".into(),
                text: "No server.".into(),
                detail: None,
                wrong: true,
            },
            Band::Part(Part::Row(Row {
                title: "Libraries".into(),
                note: None,
                shape: Shape::Poster,
                items: vec![item("Films"), item("Series"), item("Music")],
            })),
            Band::Check(Check::waiting(Probe::Server)),
        ];
        assert_eq!(lengths(&bands), [2, 0, 3, 1]);
        let html = html(&bands);
        for (row, length) in lengths(&bands).into_iter().enumerate() {
            assert!(html.contains(&format!(r#"id="{}""#, band_id(row))));
            for column in 0..length {
                let id = format!(r#"id="{}""#, item_id(Position { row, column }));
                assert_eq!(html.matches(&id).count(), 1, "{id}");
            }
            let beyond = item_id(Position {
                row,
                column: length,
            });
            assert!(!html.contains(&format!(r#"id="{beyond}""#)));
        }
        assert!(html
            .contains(r#"<article class="item poster" id="item-2-1"><h3>Series</h3></article>"#));
        assert!(html.contains(r#"<span class="state">WAITING</span>"#));
    }

    #[test]
    fn what_a_service_sent_is_never_markup() {
        let hostile = "<img src=x onerror=alert(1)>\"'&";
        let bands = vec![
            Band::Menu(vec![hostile.into()]),
            Band::Part(Part::Headline {
                eyebrow: hostile.into(),
                text: hostile.into(),
                health: Health::Down,
                facts: vec![(hostile.into(), hostile.into())],
            }),
            Band::Part(Part::Row(Row {
                title: hostile.into(),
                note: Some(hostile.into()),
                shape: Shape::Line,
                items: vec![Item {
                    title: hostile.into(),
                    eyebrow: Some(hostile.into()),
                    subtitle: Some(hostile.into()),
                    lines: vec![hostile.into()],
                    status: Some((Health::Up, hostile.into())),
                    footer: Some(hostile.into()),
                    ..Item::default()
                }],
            })),
            Band::Part(Part::Notice {
                title: hostile.into(),
                tone: Tone::Failed,
                text: hostile.into(),
                detail: Some(hostile.into()),
                code: Some(hostile.into()),
            }),
            Band::Check(Check {
                probe: Probe::Player,
                state: State::Failed,
                value: hostile.into(),
                details: vec![hostile.into()],
            }),
            Band::Message {
                title: hostile.into(),
                text: hostile.into(),
                detail: Some(hostile.into()),
                wrong: false,
            },
        ];
        let html = html(&bands);
        assert!(!html.contains("<img"));
        assert!(!html.contains("onerror=alert(1)>"));
        assert_eq!(
            html.matches("&lt;img src=x onerror=alert(1)&gt;&quot;&#39;&amp;")
                .count(),
            22
        );
    }

    #[test]
    fn empty_texts_leave_no_empty_elements() {
        let bands = vec![Band::Part(Part::Row(Row {
            title: String::new(),
            note: None,
            shape: Shape::Panel,
            items: vec![Item::default()],
        }))];
        assert_eq!(
            html(&bands),
            r#"<section class="band row" id="band-0"><div class="track" id="track-0"><article class="item panel" id="item-0-0"></article></div></section>"#
        );
    }

    #[test]
    fn the_controls_of_a_film_have_pictures_and_no_frame() {
        use crate::media::Control;
        let control = |title: &str, control| Item {
            title: title.to_owned(),
            leads: crate::page::Leads::Playback(control),
            ..Item::default()
        };
        let row = |shape, items| {
            Band::Part(Part::Row(Row {
                title: String::new(),
                note: None,
                shape,
                items,
            }))
        };
        let html = html(&[
            row(
                Shape::Control,
                vec![
                    control("Back 10 s", Control::Jump(-10_000)),
                    control("Pause / resume", Control::Toggle),
                    control("On 30 s", Control::Jump(30_000)),
                    control("Sound and subtitles", Control::Choose),
                ],
            ),
            row(
                Shape::Track,
                vec![control("English 5.1", Control::Audio(1))],
            ),
        ]);
        for class in [
            "band row controls",
            "item control back",
            "item control toggle",
            "item control on",
            "item control choose",
            "band row choices",
            "item choice\"",
        ] {
            assert!(html.contains(class), "{class}: {html}");
        }
        // Each is still named, for who does not see the picture.
        assert!(html.contains("<h3>Back 10 s</h3>"), "{html}");
        // Every picture the page asks for is in its style.
        let style = include_str!("../app/tv.css");
        for picture in ["back", "toggle", "on", "choose"] {
            assert!(style.contains(&format!(".control.{picture}")), "{picture}");
        }
    }
}

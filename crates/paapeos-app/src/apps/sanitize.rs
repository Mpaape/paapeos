//! Reading what an app sends as untrusted data (ADR 14).
//!
//! An app's answer is parsed here, never trusted: each block is read on
//! its own (one broken block becomes a notice, not a broken screen), only
//! the block types the widget declares are kept, every list and text is
//! cut to its limit, control characters are removed, any address that is
//! not `http` or `https` becomes plain text, and every module link and
//! internal target an app sends is dropped, but the ones of its own screens
//! (ADR 87).
//!
//! A button is kept only when it asks for one of the app's own declared
//! actions, for a reader who may run it (ADR 65), whether it is a cell of a
//! table or a card's command. What it says and what it asks are then the
//! core's to write, from what the operator saw at install, and the table or
//! card block that holds it carries the app's name: an app never puts a
//! button of the core on a screen, nor one that passes for it. The fields of
//! a form are the core's too, from the parameters the action declares.
//!
//! Whose screen it is, the app never says: the frame of a place is the
//! core's, and one an app sends is dropped. Under that frame its tables and
//! forms keep the titles it gave them. A screen may give its own title,
//! cleaned as other texts and cut to the length of a widget's manifest title;
//! without one, the manifest's stands. Nor does it say which figure its
//! screen has: the core reads one from the pieces (ADR 88), and a figure an
//! app sends is dropped too.

use super::files::picture_path;
use super::{asks, forms, Question};
use crate::screens::Texts;
use paapeos_core::apps::{is_web_url, ActionDeclaration, BlockKind, Given, InstalledApp};
pub use paapeos_core::apps::{BLOCKS_MAX, BUTTONS_MAX, COLUMNS_MAX, FORMS_MAX, ROWS_MAX};
use paapeos_core::model::time;
use paapeos_core::presentation::chart::{Chart, Words};
use paapeos_core::presentation::days::Days;
pub use paapeos_core::presentation::format::clean_to;
use paapeos_core::presentation::format::shortened;
use paapeos_core::presentation::icons::{icon_name, ROW_VALUE_MAX};
use paapeos_core::presentation::ui::{
    Action, Block, Card, CardCommand, CardStyle, Cell, ChartStyle, Column, Command, DaySeries,
    Fact, Mark, Meter, Named, Picture, ReadingPiece, ReadingSentence, Series, SeriesKind, Status,
    Target, Tone, COUNTDOWN_SECONDS_MAX, COUNTDOWN_SECONDS_MIN, READING_PIECES_MAX,
    READING_SENSE_MAX, READING_SENTENCES_MAX, READING_TEXT_MAX,
};
use serde_json::{Map, Value};

/// The most bytes of a screen read from an app.
pub const SCREEN_MAX_BYTES: usize = 256 * 1024;
/// The most cards a block keeps.
pub const CARDS_MAX: usize = 64;
/// The most bytes of one text.
pub const TEXT_MAX_BYTES: usize = 2048;
/// The most characters of a screen's own title, the limit of a widget's
/// title in the manifest.
pub const TITLE_MAX: usize = 120;
/// The most facts of a hero, lines or meters of a card, tags of a cell.
pub const SMALL_LIST_MAX: usize = 16;
/// The most points of a trend.
pub const POINTS_MAX: usize = 64;
/// The most pictures a screen keeps.
pub const PICTURES_MAX: usize = 12;
/// The most bytes of what a picture shows, in words.
const ALT_MAX: usize = 120;
/// The most bytes of one value in a button's question.
const ASKED_VALUE_MAX: usize = 100;
/// The percents a meter may have as its limit (ADR 88).
const LIMITS: std::ops::RangeInclusive<f64> = 1.0..=999.0;

/// Whose screen is read, and for whom.
pub struct Reader<'a> {
    /// The app that sent it.
    pub app: &'a InstalledApp,
    /// The reader's language and texts.
    pub tx: &'a Texts<'a>,
    /// Whether the reader may run an action of the app: the check it runs
    /// with ([`Apps::may_run`](super::Apps::may_run)).
    pub may_run: &'a dyn Fn(&ActionDeclaration) -> bool,
    /// Whether it is a screen of the app's own, under its name (ADR 87), and
    /// not one among the core's.
    pub own_screen: bool,
}

impl Reader<'_> {
    /// The app's name, in the reader's language.
    pub(super) fn name(&self) -> &str {
        let info = &self.app.manifest.app;
        info.names.pick(&info.name, self.tx.lang.code())
    }
}

/// `text` without control characters (each becomes a space) or invisible
/// direction marks (dropped), and cut at
/// [`TEXT_MAX_BYTES`] on a character boundary, with `…` when cut.
///
/// # Examples
///
/// ```
/// use paapeos_app::apps::clean;
///
/// assert_eq!(clean("a\u{1b}[31mb"), "a [31mb");
/// assert!(clean(&"x".repeat(5000)).len() <= 2048);
/// ```
#[must_use]
pub fn clean(text: &str) -> String {
    clean_to(text, TEXT_MAX_BYTES)
}

/// The address when it is `http` or `https`.
fn web(url: &str) -> Option<String> {
    is_web_url(url).then(|| url.to_string())
}

fn clamp_percent(percent: f64) -> f64 {
    if percent.is_finite() {
        percent.clamp(0.0, 100.0)
    } else {
        0.0
    }
}

/// The limit of a meter; absent when it is not one of [`LIMITS`].
fn limit_of(limit: Option<f64>) -> Option<f64> {
    limit.filter(|limit| LIMITS.contains(limit))
}

/// Where a meter usually is, the lower first.
fn usual_of(usual: Option<[f64; 2]>) -> Option<[f64; 2]> {
    usual
        .filter(|ends| ends.iter().all(|end| end.is_finite()))
        .map(|[a, b]| [a.min(b), a.max(b)].map(clamp_percent))
}

fn kind_of(block: &Block) -> Option<BlockKind> {
    match block {
        Block::Hero { .. } => Some(BlockKind::Hero),
        Block::Table { .. } => Some(BlockKind::Table),
        Block::Cards { .. } => Some(BlockKind::Cards),
        Block::Notice { .. } => Some(BlockKind::Notice),
        Block::Chart { .. } => Some(BlockKind::Chart),
        Block::Form { .. } => Some(BlockKind::Form),
        Block::Days { .. } => Some(BlockKind::Days),
        Block::Countdown { .. } => Some(BlockKind::Countdown),
        Block::Reading { .. } => Some(BlockKind::Reading),
        _ => None,
    }
}

/// `target` when it is a screen of the app itself, the one place an app may
/// name (ADR 87).
fn own_place(target: &Target, reader: &Reader<'_>) -> Option<Target> {
    let (_, place) = reader.app.manifest.own_place(target).ok()?;
    Some(place)
}

/// What became of a call of one of an app's own actions on its screen.
pub(super) enum OwnCall<'a> {
    /// The reader may run it, and the core's call is kept.
    Ready(&'a ActionDeclaration, Command),
    /// The manifest declares the action, but the app was not granted it.
    NeedsGrant(&'a ActionDeclaration),
    /// Undeclared, malformed, or not this reader's to run.
    Dropped,
}

/// `command` as the core sends it, when the app may name it on this screen:
/// a call of one of its own declared actions, that this reader may run, with
/// arguments that match their declaration. With it, that declaration, for the
/// words around it. The question is the core's, and whether it is a
/// danger the declaration's; where to go afterwards is kept when it is a
/// screen of the app. A question that names what a form still asks for is
/// the one made of the label: the values are in the form, above it.
pub(super) fn own_call_state<'a>(
    command: &Command,
    which: Given,
    reader: &Reader<'a>,
) -> OwnCall<'a> {
    let Ok((declared, arguments)) = reader.app.manifest.own_call(command, which) else {
        return OwnCall::Dropped;
    };
    if !reader.app.grants.may_run(declared.id.as_str()) {
        return OwnCall::NeedsGrant(declared);
    }
    if !(reader.may_run)(declared) {
        return OwnCall::Dropped;
    }
    let confirm = asks(declared, &reader.app.grants).map(|question| {
        let mut text = question.text(reader.tx);
        if which == Given::Fixed && names_unknown(&text, declared, &arguments) {
            text = Question::of_label(declared).text(reader.tx);
        }
        let question = filled(&text, declared, &arguments);
        format!("{}: {question}", reader.name())
    });
    let Command::Call { action, then, .. } = command else {
        return OwnCall::Dropped;
    };
    let call = Command::Call {
        action: action.clone(),
        arguments,
        confirm,
        danger: declared.danger,
        then: then
            .as_deref()
            .and_then(|target| own_place(target, reader))
            .map(Box::new),
    };
    OwnCall::Ready(declared, call)
}

/// The same, when it is ready to send.
pub(super) fn own_call<'a>(
    command: &Command,
    which: Given,
    reader: &Reader<'a>,
) -> Option<(&'a ActionDeclaration, Command)> {
    match own_call_state(command, which, reader) {
        OwnCall::Ready(declared, call) => Some((declared, call)),
        OwnCall::NeedsGrant(_) | OwnCall::Dropped => None,
    }
}

/// Whether `question` names a parameter of `declared` that is not `given`.
fn names_unknown(question: &str, declared: &ActionDeclaration, given: &Map<String, Value>) -> bool {
    declared.params.iter().any(|param| {
        let name = param.name.as_str();
        !given.contains_key(name) && question.contains(&format!("{{{name}}}"))
    })
}

/// `question` with each `{param}` of `declared` replaced by its value, once:
/// a value is never read as a placeholder.
fn filled(question: &str, declared: &ActionDeclaration, given: &Map<String, Value>) -> String {
    let mut out = String::with_capacity(question.len());
    let mut rest = question;
    while let Some((before, after)) = rest.split_once('{') {
        out.push_str(before);
        let named = after.split_once('}').filter(|(name, _)| {
            declared
                .params
                .iter()
                .any(|param| param.name.as_str() == *name)
        });
        match named {
            Some((name, after)) => {
                match given.get(name) {
                    Some(Value::String(text)) => out.push_str(&clean_to(text, ASKED_VALUE_MAX)),
                    Some(value) => out.push_str(&value.to_string()),
                    None => {}
                }
                rest = after;
            }
            None => {
                out.push('{');
                rest = after;
            }
        }
    }
    out.push_str(rest);
    out
}

/// `title`, a block's own, after the name of the app that sent the block; the
/// name alone when it says nothing else. For a block that asks for an action.
/// On a screen of the app's own, which says whose it is, the title alone.
pub(super) fn marked(title: &str, reader: &Reader<'_>) -> String {
    let (name, title) = (reader.name(), title.trim());
    if reader.own_screen {
        return title.to_string();
    }
    if title.is_empty() || title == name {
        name.to_string()
    } else {
        format!("{name}: {title}")
    }
}

/// The label of `declared` in the reader's language.
pub(super) fn label_of(declared: &ActionDeclaration, reader: &Reader<'_>) -> String {
    let lang = reader.tx.lang.code();
    declared.labels.pick(&declared.label, lang).to_string()
}

/// The sentence shown where a form or button of `declared` was dropped for
/// want of a grant.
pub(super) fn waits_for_grant(declared: &ActionDeclaration, reader: &Reader<'_>) -> String {
    let action = clean(&label_of(declared, reader));
    reader
        .tx
        .t("apps.action_waits")
        .replace("{action}", &action)
}

/// The notice in place of a form dropped for want of a grant.
fn waiting_notice(declared: &ActionDeclaration, reader: &Reader<'_>) -> Block {
    Block::Notice {
        title: String::new(),
        tone: Tone::NotConfigured,
        text: waits_for_grant(declared, reader),
        detail: None,
        code: None,
    }
}

/// What became of a button of the app.
enum Buttoned {
    /// Kept with the label its manifest declares.
    Ready(CardCommand),
    /// Dropped because the app was not granted its action.
    NeedsGrant(String),
    /// Dropped for another reason.
    Dropped,
}

/// A button of the app, with the label its manifest declares. `buttons`
/// counts the ones the screen kept, for tables and cards alike.
fn button(command: &Command, reader: &Reader<'_>, buttons: &mut usize) -> Buttoned {
    if *buttons >= BUTTONS_MAX {
        return Buttoned::Dropped;
    }
    match own_call_state(command, Given::All, reader) {
        OwnCall::Ready(declared, command) => {
            *buttons += 1;
            Buttoned::Ready(CardCommand {
                label: label_of(declared, reader),
                command,
            })
        }
        OwnCall::NeedsGrant(declared) => Buttoned::NeedsGrant(waits_for_grant(declared, reader)),
        OwnCall::Dropped => Buttoned::Dropped,
    }
}

fn cell(cell: Cell, reader: &Reader<'_>, buttons: &mut usize) -> Cell {
    match cell {
        Cell::Command { command, .. } => match button(&command, reader, buttons) {
            Buttoned::Ready(CardCommand { label, command }) => Cell::Command { label, command },
            Buttoned::NeedsGrant(text) => Cell::Warning { text },
            Buttoned::Dropped => Cell::Empty,
        },
        Cell::Text { text } => Cell::Text { text: clean(&text) },
        Cell::Code { text } => Cell::Code { text: clean(&text) },
        Cell::Link { text, url } => match web(&url) {
            Some(url) => Cell::Link {
                text: clean(&text),
                url,
            },
            None => Cell::Text { text: clean(&text) },
        },
        Cell::Status { health, label } => Cell::Status {
            health,
            label: clean(&label),
        },
        Cell::Meter {
            percent,
            label,
            limit,
            usual,
        } => Cell::Meter {
            percent: clamp_percent(percent),
            label: clean(&label),
            limit: limit_of(limit),
            usual: usual_of(usual),
        },
        Cell::Tags { tags } => Cell::Tags {
            tags: tags
                .iter()
                .take(SMALL_LIST_MAX)
                .map(|tag| clean_to(tag, 128))
                .collect(),
        },
        Cell::Warning { text } => Cell::Warning { text: clean(&text) },
        // An app leads to its own screens and never to a page of the core:
        // what it showed as such is read as its text.
        Cell::Open { text, target } => match own_place(&target, reader) {
            Some(target) => Cell::Open {
                text: clean(&text),
                target,
            },
            None => Cell::Text { text: clean(&text) },
        },
        Cell::Trend { points, label } => Cell::Trend {
            points: points
                .into_iter()
                .take(POINTS_MAX)
                .map(|point| point.filter(|p| p.is_finite()).map(|p| p.clamp(0.0, 1.0)))
                .collect(),
            label: clean(&label),
        },
        _ => Cell::Empty,
    }
}

/// The value of a row, whole when it fits.
fn row_value(value: &str) -> String {
    let room = if value.len() > ROW_VALUE_MAX {
        ROW_VALUE_MAX
    } else {
        ROW_VALUE_MAX + '…'.len_utf8()
    };
    clean_to(value, room)
}

/// The picture of a card, at the address the core serves it from; `None` for
/// one without a good id, or past what a screen keeps.
fn picture(sent: Option<&Picture>, reader: &Reader<'_>, pictures: &mut usize) -> Option<Picture> {
    let sent = sent?;
    let path = picture_path(reader.app.id().as_str(), sent.id.as_deref()?)?;
    if *pictures >= PICTURES_MAX {
        return None;
    }
    *pictures += 1;
    Some(Picture {
        id: None,
        path: Some(path),
        alt: clean_to(&sent.alt, ALT_MAX),
        private: sent.private,
    })
}

fn card(card: Card, reader: &Reader<'_>, pictures: &mut usize, buttons: &mut usize) -> Card {
    let picture = picture(card.picture.as_ref(), reader, pictures);
    let mut waiting = Vec::new();
    let command =
        card.command
            .as_ref()
            .and_then(|asked| match button(&asked.command, reader, buttons) {
                Buttoned::Ready(done) => Some(done),
                Buttoned::NeedsGrant(text) => {
                    waiting.push(text);
                    None
                }
                Buttoned::Dropped => None,
            });
    let more = card
        .more
        .iter()
        .filter_map(|asked| match button(&asked.command, reader, buttons) {
            Buttoned::Ready(done) => Some(done),
            Buttoned::NeedsGrant(text) => {
                waiting.push(text);
                None
            }
            Buttoned::Dropped => None,
        })
        .collect();
    let mut lines: Vec<String> = card
        .lines
        .iter()
        .take(SMALL_LIST_MAX)
        .map(|l| clean(l))
        .collect();
    for text in waiting {
        if lines.len() < SMALL_LIST_MAX {
            lines.push(text);
        } else if let Some(last) = lines.last_mut() {
            *last = text;
        }
    }
    Card {
        title: clean(&card.title),
        eyebrow: card.eyebrow.as_deref().map(clean),
        subtitle: card.subtitle.as_deref().map(clean),
        lines,
        status: card.status.map(|status| Status {
            health: status.health,
            label: clean(&status.label),
        }),
        meters: card
            .meters
            .into_iter()
            .take(SMALL_LIST_MAX)
            .map(|meter| Meter {
                label: clean(&meter.label),
                percent: meter.percent.map(clamp_percent),
                limit: limit_of(meter.limit),
                usual: usual_of(meter.usual),
            })
            .collect(),
        footer: card.footer.as_deref().map(clean),
        url: card.url.as_deref().and_then(web),
        module: None,
        target: card
            .target
            .as_ref()
            .and_then(|target| own_place(target, reader)),
        command,
        more,
        action: card.action.and_then(|action| {
            web(&action.url).map(|url| Action {
                label: clean_to(&action.label, 120),
                url,
                target: None,
            })
        }),
        // For a front end that reads no `picture`: a private one it is not
        // to draw is not named here.
        image: picture
            .as_ref()
            .filter(|picture| !picture.private)
            .and_then(|picture| picture.path.clone()),
        // A name of the front end's own set; one it does not know is its
        // neutral shape, so only the form is asked here.
        icon: card.icon.filter(|name| icon_name(name).is_some()),
        mark: card.mark.filter(|mark| *mark != Mark::Unknown),
        value: card.value.map(|value| row_value(&value)),
        picture,
        ..Card::default()
    }
}

/// How many of what is limited over a whole screen it kept.
#[derive(Default)]
struct Kept {
    buttons: usize,
    forms: usize,
    pictures: usize,
    /// Whether it has its main button (ADR 87).
    main: bool,
}

/// One block, cleaned; `None` when its type is not allowed, or when it is a
/// form the core drops. A table or card list that keeps a button says whose
/// it is. A form that is `main` may also lead to a screen of the app.
fn block(
    block: Block,
    main: bool,
    allowed: &[BlockKind],
    reader: &Reader<'_>,
    kept: &mut Kept,
) -> Option<Block> {
    let kind = kind_of(&block)?;
    if !allowed.contains(&kind) {
        return None;
    }
    Some(match block {
        Block::Hero {
            eyebrow,
            headline,
            health,
            facts,
        } => Block::Hero {
            eyebrow: clean(&eyebrow),
            headline: clean(&headline),
            health,
            facts: facts
                .into_iter()
                .take(SMALL_LIST_MAX)
                .map(|fact| Fact {
                    value: clean_to(&fact.value, 128),
                    label: clean_to(&fact.label, 128),
                })
                .collect(),
        },
        Block::Table {
            title,
            note,
            columns,
            rows,
        } => {
            let columns: Vec<Column> = columns
                .into_iter()
                .take(COLUMNS_MAX)
                .map(|column| Column {
                    label: clean_to(&column.label, 128),
                    numeric: column.numeric,
                })
                .collect();
            let width = columns.len();
            let buttons = &mut kept.buttons;
            let before = *buttons;
            let rows = rows
                .into_iter()
                .take(ROWS_MAX)
                .map(|row| {
                    let mut row: Vec<Cell> = row
                        .into_iter()
                        .take(width)
                        .map(|sent| cell(sent, reader, buttons))
                        .collect();
                    row.resize(width, Cell::Empty);
                    row
                })
                .collect();
            let title = clean(&title);
            Block::Table {
                title: if *buttons > before {
                    marked(&title, reader)
                } else {
                    title
                },
                note: note.as_deref().map(clean),
                columns,
                rows,
            }
        }
        Block::Cards {
            title,
            style,
            cards,
        } => {
            let Kept {
                buttons, pictures, ..
            } = &mut *kept;
            let before = *buttons;
            let cards = cards
                .into_iter()
                .take(CARDS_MAX)
                .map(|sent| card(sent, reader, pictures, buttons))
                .collect();
            let title = clean(&title);
            Block::Cards {
                title: if *buttons > before {
                    marked(&title, reader)
                } else {
                    title
                },
                style: match style {
                    CardStyle::Unknown => CardStyle::Panel,
                    known => known,
                },
                cards,
            }
        }
        Block::Notice {
            title,
            tone,
            text,
            detail,
            code,
        } => Block::Notice {
            title: clean(&title),
            tone: match tone {
                Tone::Unknown => Tone::Empty,
                known => known,
            },
            text: clean(&text),
            detail: detail.as_deref().map(clean),
            code: code.as_deref().map(clean),
        },
        Block::Form {
            title,
            note,
            command,
            fields,
            ..
        } if kept.forms < FORMS_MAX => {
            let sent = forms::Sent {
                title: &title,
                note: note.as_deref(),
                command: &command,
                fields: &fields,
            };
            let form = match &command {
                Command::Open { target } if main => forms::opens(target, reader)?,
                _ => match forms::form(&sent, reader) {
                    Ok(form) => form,
                    Err(forms::Refused::NeedsGrant(declared)) => {
                        return Some(waiting_notice(declared, reader));
                    }
                    Err(forms::Refused::Dropped) => return None,
                },
            };
            kept.forms += 1;
            form
        }
        Block::Chart {
            title,
            note,
            unit,
            style,
            start,
            step,
            series,
            summary,
            axis,
            range,
            named,
        } => {
            let words = Words {
                i18n: reader.tx.i18n,
                lang: reader.tx.lang,
            };
            let chart = Chart {
                title: clean(&title),
                note: note.as_deref().map(clean),
                unit: clean_to(&unit, 32),
                style: match style {
                    ChartStyle::Unknown => ChartStyle::Line,
                    known => known,
                },
                start,
                step,
                series: series
                    .into_iter()
                    .map(|one| Series {
                        label: clean_to(&one.label, 128),
                        points: one.points,
                        kind: match one.kind {
                            SeriesKind::Unknown => SeriesKind::Measured,
                            known => known,
                        },
                    })
                    .collect(),
                summary: clean(&summary),
                range,
                named: named
                    .into_iter()
                    .map(|one| Named {
                        at: one.at,
                        text: clean(&one.text),
                    })
                    .collect(),
            };
            match axis {
                Some(axis) => chart.block_by(words, axis),
                None => chart.block(words),
            }
        }
        Block::Days {
            title,
            note,
            first,
            series,
            summary,
        } => Days {
            title: clean(&title),
            note: note.as_deref().map(clean),
            first,
            series: series
                .into_iter()
                .map(|one| DaySeries {
                    label: clean_to(&one.label, 128),
                    days: one.days,
                })
                .collect(),
            summary: clean(&summary),
        }
        .block(Words {
            i18n: reader.tx.i18n,
            lang: reader.tx.lang,
        }),
        Block::Countdown {
            title,
            ends_at,
            seconds,
            action,
        } => {
            let Some(ends) = time::unix(&ends_at) else {
                return Some(Block::Notice {
                    title: clean(&title),
                    tone: Tone::Failed,
                    text: reader.tx.t("apps.block_broken").to_string(),
                    detail: None,
                    code: None,
                });
            };
            let action = action.and_then(|action| {
                let label = clean_to(&action.label, 120);
                if label.is_empty() {
                    return None;
                }
                let url = web(&action.url);
                let target = action.target.as_ref().and_then(|t| own_place(t, reader));
                if url.is_none() && target.is_none() {
                    return None;
                }
                Some(Action {
                    label,
                    url: url.unwrap_or_default(),
                    target,
                })
            });
            Block::Countdown {
                title: clean(&title),
                ends_at: time::rfc3339(ends),
                seconds: seconds.clamp(COUNTDOWN_SECONDS_MIN, COUNTDOWN_SECONDS_MAX),
                action,
            }
        }
        Block::Reading {
            title,
            language,
            sentences,
        } => Block::Reading {
            title: clean(&title),
            language: clean(&language),
            sentences: sentences
                .into_iter()
                .take(READING_SENTENCES_MAX)
                .map(|sentence| ReadingSentence {
                    pieces: sentence
                        .pieces
                        .into_iter()
                        .take(READING_PIECES_MAX)
                        .map(|piece| ReadingPiece {
                            text: clean_to(&piece.text, READING_TEXT_MAX),
                            reading: piece
                                .reading
                                .map(|reading| clean_to(&reading, READING_TEXT_MAX))
                                .filter(|reading| !reading.is_empty()),
                            target: piece
                                .target
                                .as_ref()
                                .and_then(|target| own_place(target, reader)),
                        })
                        .collect(),
                    sense: sentence
                        .sense
                        .map(|sense| clean_to(&sense, READING_SENSE_MAX))
                        .filter(|sense| !sense.is_empty()),
                })
                .collect(),
        },
        _ => return None,
    })
}

/// Why an app's answer could not be read at all.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Unreadable(pub String);

/// What an app answered for one screen: its own title, when it gave one,
/// cleaned and limited, and its blocks, also cleaned and limited.
#[derive(Debug, Clone, PartialEq)]
pub struct ScreenRead {
    /// The title the app gave, or `None` to use the widget's manifest title.
    pub title: Option<String>,
    /// The blocks, top to bottom.
    pub blocks: Vec<Block>,
}

/// The title and blocks of an app's screen answer, cleaned and limited,
/// keeping only the `allowed` block types, and only the buttons and the forms
/// `reader` may send. The title is cleaned as other texts and cut to
/// [`TITLE_MAX`] characters; a missing or blank one is `None`. A block that
/// cannot be read is replaced by a notice saying so. A chart without a
/// summary has one written in the reader's language. The mark of the main
/// button (ADR 87) is kept once, with the form directly after it.
///
/// # Errors
///
/// [`Unreadable`] when the answer is larger than [`SCREEN_MAX_BYTES`] or is
/// not a JSON object with a list of blocks.
pub fn screen_answer(
    bytes: &[u8],
    allowed: &[BlockKind],
    reader: &Reader<'_>,
) -> Result<ScreenRead, Unreadable> {
    if bytes.len() > SCREEN_MAX_BYTES {
        return Err(Unreadable(format!(
            "the answer is larger than {SCREEN_MAX_BYTES} bytes"
        )));
    }
    let not_a_screen = |why: &str| Unreadable(format!("the answer is not a screen: {why}"));
    // Only `blocks` and `title` are read: the module and anything else an app
    // sends are the core's to set.
    let value: Value =
        serde_json::from_slice(bytes).map_err(|error| not_a_screen(&error.to_string()))?;
    let Value::Object(mut object) = value else {
        return Err(not_a_screen("not a JSON object"));
    };
    let title = object
        .remove("title")
        .and_then(|value| value.as_str().map(str::to_string))
        .map(|text| shortened(&clean(&text), TITLE_MAX))
        .filter(|title| !title.is_empty());
    let Some(Value::Array(incoming)) = object.remove("blocks") else {
        return Err(not_a_screen("no list of blocks"));
    };
    let mut blocks = Vec::new();
    let mut kept = Kept::default();
    let mut marked = false;
    for value in incoming.into_iter().take(BLOCKS_MAX) {
        let main = std::mem::take(&mut marked);
        match serde_json::from_value::<Block>(value) {
            Ok(Block::Main) => marked = !kept.main && allowed.contains(&BlockKind::Form),
            Ok(parsed) => {
                let main = main && matches!(parsed, Block::Form { .. });
                if let Some(cleaned) = block(parsed, main, allowed, reader, &mut kept) {
                    if main {
                        kept.main = true;
                        blocks.push(Block::Main);
                    }
                    blocks.push(cleaned);
                }
            }
            Err(_) => blocks.push(Block::Notice {
                title: String::new(),
                tone: Tone::Failed,
                text: reader.tx.t("apps.block_broken"),
                detail: None,
                code: None,
            }),
        }
    }
    Ok(ScreenRead { title, blocks })
}

#[cfg(test)]
mod tests {
    use super::*;
    use paapeos_core::apps::{AppState, Grants, Manifest};
    use paapeos_core::presentation::i18n::{I18n, Lang};
    use serde_json::json;

    const ALL: [BlockKind; 9] = [
        BlockKind::Hero,
        BlockKind::Table,
        BlockKind::Cards,
        BlockKind::Notice,
        BlockKind::Chart,
        BlockKind::Form,
        BlockKind::Days,
        BlockKind::Countdown,
        BlockKind::Reading,
    ];

    /// What a reader reads of an app, granted nothing unless `may` says who
    /// may run an action.
    fn read_by(
        bytes: &[u8],
        allowed: &[BlockKind],
        may: &dyn Fn(&ActionDeclaration) -> bool,
    ) -> Result<ScreenRead, Unreadable> {
        let i18n = I18n::load().unwrap();
        let manifest = include_str!("../../../paapeos-core/src/apps/manifest/fixtures/http.toml");
        let manifest = Manifest::from_toml(manifest).unwrap();
        let app = InstalledApp {
            grants: Grants::all(&manifest),
            manifest,
            state: AppState::Enabled,
            ungranted: Vec::new(),
            endpoint: None,
            service: None,
            installed_at: 0,
            updated_at: 0,
            installed_by: "owner".into(),
            health: None,
            revision: 1,
            events_cursor: None,
            origin: None,
        };
        let tx = Texts {
            i18n: &i18n,
            lang: Lang::En,
            site: "",
            adapters: &[],
            caller: None,
            asker: &paapeos_core::people::NOBODY,
        };
        let reader = Reader {
            app: &app,
            tx: &tx,
            may_run: may,
            own_screen: false,
        };
        screen_answer(bytes, allowed, &reader)
    }

    fn sanitized_by(
        bytes: &[u8],
        allowed: &[BlockKind],
        may: &dyn Fn(&ActionDeclaration) -> bool,
    ) -> Result<Vec<Block>, Unreadable> {
        read_by(bytes, allowed, may).map(|read| read.blocks)
    }

    /// What anybody reads of an app that was granted nothing.
    fn sanitized(bytes: &[u8], allowed: &[BlockKind]) -> Result<Vec<Block>, Unreadable> {
        sanitized_by(bytes, allowed, &|_| false)
    }

    fn read(value: Value, allowed: &[BlockKind]) -> Vec<Block> {
        sanitized(&serde_json::to_vec(&value).unwrap(), allowed).unwrap()
    }

    #[test]
    fn keeps_only_the_declared_block_types() {
        let screen = json!({"module": "vault", "title": "x", "blocks": [
            {"type": "notice", "title": "", "tone": "good", "text": "ok", "detail": null, "code": null},
            {"type": "form", "title": "Sign in", "note": null, "command": {"action": "submit_task"}, "fields": [], "submit": "Go", "error": null},
            {"type": "log", "title": "", "note": null, "lines": []},
            {"type": "hero", "eyebrow": "", "headline": "h", "health": "up", "facts": []},
            {"type": "iframe", "src": "https://evil.example.com"}
        ]});
        let blocks = read(screen.clone(), &[BlockKind::Notice]);
        assert_eq!(blocks.len(), 1);
        assert!(matches!(blocks[0], Block::Notice { .. }));
        assert_eq!(read(screen, &ALL).len(), 2);
    }

    #[test]
    fn a_screen_may_give_its_own_title() {
        let title_of = |value: Value| {
            let bytes = serde_json::to_vec(&value).unwrap();
            read_by(&bytes, &ALL, &|_| false).unwrap().title
        };
        assert_eq!(title_of(json!({"blocks": []})), None);
        assert_eq!(
            title_of(json!({"title": "  Add account  ", "blocks": []})),
            Some("Add account".into())
        );
        assert_eq!(
            title_of(json!({"title": "a\u{0007}b\u{202E}c", "blocks": []})),
            Some("a b c".into())
        );
        assert_eq!(title_of(json!({"title": " \u{0007} ", "blocks": []})), None);
        assert_eq!(title_of(json!({"title": 3, "blocks": []})), None);
        let long = "é".repeat(150);
        let title = title_of(json!({"title": long, "blocks": []})).unwrap();
        assert_eq!(title.chars().count(), TITLE_MAX);
        assert!(title.ends_with('…'));
        assert_eq!(
            title_of(json!({"module": "vault", "title": "Mine", "blocks": []})),
            Some("Mine".into())
        );
    }

    #[test]
    fn drops_commands_targets_and_addresses_that_are_not_web() {
        let screen = json!({"blocks": [{"type": "table", "title": "t", "note": null,
        "columns": [{"label": "a", "numeric": false}, {"label": "b", "numeric": false}],
        "rows": [[
            {"type": "command", "label": "Restart", "command": {"action": "restart_workload", "kind": "deployment", "namespace": "kube-system", "name": "coredns"}},
            {"type": "link", "text": "click", "url": "javascript:alert(1)"},
            {"type": "open", "text": "Pool", "target": {"kind": "task_form"}},
            {"type": "extra"}
        ], [
            {"type": "link", "text": "ok", "url": "https://finance.example.com/a"}
        ]]}]});
        let blocks = read(screen, &ALL);
        let Block::Table { rows, .. } = &blocks[0] else {
            panic!("a table")
        };
        assert_eq!(rows[0].len(), 2, "cut to the columns");
        assert_eq!(rows[0][0], Cell::Empty);
        assert_eq!(rows[0][1], Cell::text("click"));
        assert_eq!(rows[1][1], Cell::Empty, "padded to the columns");
        assert!(
            matches!(&rows[1][0], Cell::Link { url, .. } if url == "https://finance.example.com/a")
        );
    }

    #[test]
    fn cards_lose_module_links_targets_and_bad_addresses() {
        let screen = json!({"blocks": [{"type": "cards", "title": "c", "style": "glitter",
            "cards": [{"title": "a", "eyebrow": null, "subtitle": null, "lines": [], "status": null,
                "meters": [{"label": "m", "percent": 1e300}], "footer": null,
                "url": "data:text/html,<script>", "module": "vault",
                "target": {"kind": "enrolment_form"},
                "action": {"label": "Go", "url": "file:///etc/passwd"},
                "command": {"label": "Go", "command": {"action": "call",
                    "id": "app.personal-finance.mark_paid", "arguments": {"bill": "power"}}},
                "more": [{"label": "Go", "command": {"action": "call",
                    "id": "app.personal-finance.archive", "arguments": {"month": "current"}}}]}]}]});
        let blocks = read(screen, &ALL);
        let Block::Cards { cards, style, .. } = &blocks[0] else {
            panic!("cards")
        };
        assert_eq!(*style, CardStyle::Panel);
        assert_eq!(cards.len(), 1, "the card stays");
        let card = &cards[0];
        assert!(card.url.is_none() && card.module.is_none() && card.target.is_none());
        assert!(card.action.is_none());
        assert!(card.command.is_none() && card.more.is_empty());
        assert_eq!(card.meters[0].percent, Some(100.0));
    }

    #[test]
    fn a_card_keeps_its_commands_with_the_apps_labels_and_the_same_limit() {
        let allowed =
            |declared: &ActionDeclaration| matches!(declared.id.as_str(), "mark_paid" | "archive");
        let card = |title: &str, action: &str, arguments: Value| {
            json!({"title": title, "lines": [], "meters": [],
                "mark": "todo", "command": {"label": "Mine", "command": {
                    "action": "call", "id": format!("app.personal-finance.{action}"),
                    "arguments": arguments, "confirm": "Mine?"}}})
        };
        let many: Vec<Value> = (0..70)
            .map(|n| {
                card(
                    &format!("Bill {n}"),
                    "mark_paid",
                    json!({ "bill": format!("bill {n}") }),
                )
            })
            .collect();
        let screen = json!({"blocks": [
            {"type": "table", "title": "t", "note": null,
             "columns": [{"label": "a", "numeric": false}, {"label": "b", "numeric": false}],
             "rows": [[
                {"type": "text", "text": "one"},
                {"type": "command", "label": "Mine", "command": {
                    "action": "call", "id": "app.personal-finance.archive",
                    "arguments": {"month": "current"}}}]],
             },
            {"type": "cards", "title": "Cards", "style": "row", "cards": many},
        ]});
        let bytes = serde_json::to_vec(&screen).unwrap();
        let blocks = sanitized_by(&bytes, &ALL, &allowed).unwrap();
        let [Block::Table { title, rows, .. }, Block::Cards {
            title: cards_title,
            cards,
            ..
        }] = &blocks[..]
        else {
            panic!("a table and cards: {blocks:?}")
        };
        assert_eq!(title, "Personal finance: t");
        let Cell::Command { label, .. } = &rows[0][1] else {
            panic!("a table button: {rows:?}")
        };
        assert_eq!(label, "Archive the month");
        // The table has one button already, so the last card is without its.
        assert_eq!(cards.len(), CARDS_MAX);
        let mut kept = 1;
        for card in cards {
            if let Some(asked) = &card.command {
                assert_eq!(asked.label, "Mark as paid");
                let Command::Call {
                    confirm, arguments, ..
                } = &asked.command
                else {
                    panic!("a call: {asked:?}")
                };
                assert!(confirm
                    .as_deref()
                    .is_some_and(|q| q.starts_with("Personal finance: ")));
                assert!(arguments.contains_key("bill"));
                kept += 1;
            }
        }
        assert_eq!(kept, BUTTONS_MAX);
        assert_eq!(cards_title, "Personal finance: Cards");
    }

    #[test]
    fn cuts_every_list_and_text() {
        let row: Vec<Value> = (0..40)
            .map(|_| json!({"type": "text", "text": "x".repeat(10_000)}))
            .collect();
        let rows: Vec<Value> = (0..1000).map(|_| json!(row.clone())).collect();
        let columns: Vec<Value> = (0..40)
            .map(|_| json!({"label": "c", "numeric": false}))
            .collect();
        let mut blocks: Vec<Value> = vec![
            json!({"type": "table", "title": "\u{0007}bell", "note": null, "columns": columns, "rows": rows}),
        ];
        for _ in 0..100 {
            blocks.push(json!({"type": "notice", "title": "", "tone": "info", "text": "n", "detail": null, "code": null}));
        }
        let bytes = serde_json::to_vec(&json!({"blocks": blocks})).unwrap();
        // Too large as a whole: refused.
        assert!(sanitized(&bytes, &ALL).is_err());
        let mut small_rows: Vec<Value> = (0..300)
            .map(|_| json!([{"type": "text", "text": "x".repeat(500)}]))
            .collect();
        small_rows[0] = json!([{"type": "text", "text": "x".repeat(3000)}]);
        let screen = json!({"blocks": [{"type": "table", "title": "\u{0007}bell", "note": null,
            "columns": [{"label": "c", "numeric": false}], "rows": small_rows}]});
        let blocks = sanitized(&serde_json::to_vec(&screen).unwrap(), &ALL).unwrap();
        let Block::Table { rows, title, .. } = &blocks[0] else {
            panic!("a table")
        };
        assert_eq!(title, " bell");
        assert_eq!(rows.len(), ROWS_MAX);
        let Cell::Text { text } = &rows[0][0] else {
            panic!("text")
        };
        assert!(text.len() <= TEXT_MAX_BYTES && text.ends_with('…'));
        let many: Vec<Value> = (0..100)
            .map(|_| json!({"type": "notice", "title": "", "tone": "info", "text": "n", "detail": null, "code": null}))
            .collect();
        assert_eq!(read(json!({"blocks": many}), &ALL).len(), BLOCKS_MAX);
    }

    #[test]
    fn a_broken_block_is_a_notice_and_a_broken_answer_an_error() {
        let blocks = read(
            json!({"blocks": [{"type": "hero", "headline": 5}, {"type": "notice", "title": "", "tone": "good", "text": "fine", "detail": null, "code": null}]}),
            &ALL,
        );
        assert!(
            matches!(&blocks[0], Block::Notice { text, tone: Tone::Failed, .. } if text.starts_with("The app sent a block"))
        );
        assert!(matches!(&blocks[1], Block::Notice { text, .. } if text == "fine"));
        for junk in [
            &b"<html>"[..],
            b"[]",
            b"[[]]",
            b"{}",
            b"\"blocks\"",
            b"{\"blocks\": 3}",
            b"",
        ] {
            assert!(sanitized(junk, &ALL).is_err(), "{junk:?}");
        }
        let deep = format!("{{\"blocks\": [{}{}]}}", "[".repeat(5000), "]".repeat(5000));
        assert!(sanitized(deep.as_bytes(), &ALL).is_err());
    }

    #[test]
    fn a_declared_chart_is_kept_and_cleaned() {
        let points: Vec<Value> = (0..400).map(|i| json!(i)).collect();
        let answer = json!({"blocks": [{"type": "chart", "title": "a\u{0007}", "note": null,
            "unit": "u".repeat(100), "style": "spiral", "start": 10, "step": 0,
            "series": [
                {"label": "\u{202E}x", "points": points},
                {"label": "b", "points": [1, null]},
                {"label": "c", "points": []}, {"label": "d", "points": []},
                {"label": "e", "points": []}
            ],
            "summary": "  \u{0007} "}]});
        assert_eq!(read(answer.clone(), &[BlockKind::Table]), []);
        let blocks = read(answer, &ALL);
        let [Block::Chart {
            title,
            unit,
            style,
            start,
            step,
            series,
            summary,
            ..
        }] = &blocks[..]
        else {
            panic!("a chart: {blocks:?}")
        };
        assert_eq!(title, "a ");
        assert!(unit.len() <= 32);
        assert_eq!(*style, ChartStyle::Line);
        assert_eq!((*start, *step), (50, 1));
        assert_eq!(series.len(), 4);
        assert_eq!(series[0].label, "x");
        assert_eq!(series[0].points.len(), 360);
        assert!(summary.starts_with("x: Now 399 uuu"), "{summary}");
    }

    #[test]
    fn an_app_cannot_send_a_figure() {
        let answer = json!({"blocks": [
            {"type": "figure", "summary": "s", "figure":
                {"kind": "decks", "decks": [{"name": "a", "due": 3, "done": 1}]}},
            {"type": "cards", "title": "", "style": "row", "cards": [
                {"title": "a", "lines": [], "meters": [
                    {"label": "m", "percent": 94, "limit": 85, "usual": [70, 30]},
                    {"label": "n", "percent": 10, "limit": 0.5, "usual": [20, 400]}]}]},
            {"type": "chart", "title": "", "note": null, "unit": "", "style": "line",
             "start": 0, "step": 86400, "summary": "s",
             "series": [{"label": "p", "points": [1, 2], "kind": "plan"},
                        {"label": "q", "points": [1, 2], "kind": "guess"}],
             "range": [3, 1], "named": [{"at": 1, "text": "Rent\u{0007} \u{202E}of the month"}]}
        ]});
        let blocks = read(answer, &ALL);
        let [Block::Cards { cards, .. }, Block::Chart {
            series,
            range,
            named,
            ..
        }] = &blocks[..]
        else {
            panic!("the figure is dropped, and nothing else: {blocks:?}")
        };
        let meters = &cards[0].meters;
        assert_eq!(meters[0].limit, Some(85.0));
        assert_eq!(meters[0].usual, Some([30.0, 70.0]));
        assert_eq!(
            (meters[1].limit, meters[1].usual),
            (None, Some([20.0, 100.0]))
        );
        assert_eq!(series[0].kind, SeriesKind::Plan);
        assert_eq!(series[1].kind, SeriesKind::Measured);
        assert_eq!(*range, Some([1.0, 3.0]));
        assert_eq!(named[0].text, "Rent  of the mo…");
    }

    #[test]
    fn a_countdown_is_cleaned_checked_and_kept_only_when_declared() {
        let sent = json!({"blocks": [
            {"type": "countdown", "title": "Rest\u{0007}", "ends_at": "2027-01-01T00:01:30-03:00",
             "seconds": 0, "action": {"label": "Next\u{202E}", "url": "https://gym.example.org/next",
             "target": {"kind": "task_form"}}},
            {"type": "countdown", "title": "Bad", "ends_at": "tomorrow", "seconds": 90, "action": null},
            {"type": "countdown", "title": "Long", "ends_at": "2027-01-01T00:01:30Z",
             "seconds": 999_999, "action": {"label": "x", "url": "javascript:alert(1)"}}
        ]});
        let bytes = serde_json::to_vec(&sent).unwrap();
        assert!(sanitized(&bytes, &[BlockKind::Notice]).unwrap().is_empty());
        let blocks = read(sent, &[BlockKind::Countdown]);
        let [Block::Countdown {
            title,
            ends_at,
            seconds,
            action,
        }, Block::Notice { tone, .. }, Block::Countdown {
            seconds: long,
            action: none,
            ..
        }] = &blocks[..]
        else {
            panic!("countdowns: {blocks:?}");
        };
        assert_eq!(title, "Rest ");
        assert_eq!(ends_at, "2027-01-01T03:01:30Z");
        assert_eq!(*seconds, 1);
        let action = action.as_ref().expect("an action");
        assert_eq!(action.label, "Next");
        assert_eq!(action.url, "https://gym.example.org/next");
        assert!(action.target.is_none());
        assert_eq!(*tone, Tone::Failed);
        assert_eq!(*long, COUNTDOWN_SECONDS_MAX);
        assert!(none.is_none());
    }

    #[test]
    fn a_reading_is_cleaned_limited_and_keeps_only_the_app_s_own_places() {
        let long = "é".repeat(300);
        let mut pieces = vec![json!({
            "text": "Olá\u{0007}",
            "reading": "o\u{202E}la",
            "target": {"kind": "app_screen", "app": "personal-finance", "screen": "bills", "item": "power-7"}
        })];
        pieces.push(json!({"text": long.clone(), "reading": long.clone()}));
        pieces.extend((0..READING_PIECES_MAX + 5).map(|n| json!({"text": format!("w{n}")})));
        let mut sentences: Vec<Value> = (0..READING_SENTENCES_MAX + 5)
            .map(|_| json!({"pieces": [], "sense": long.clone()}))
            .collect();
        sentences[0] = json!({
            "pieces": pieces,
            "sense": long.clone()
        });
        let sent = json!({"blocks": [{
            "type": "reading",
            "title": "Li\u{0007}ção",
            "language": "pt-BR",
            "sentences": sentences
        }]});
        let bytes = serde_json::to_vec(&sent).unwrap();
        assert!(sanitized(&bytes, &[BlockKind::Notice]).unwrap().is_empty());
        let blocks = read(sent, &[BlockKind::Reading]);
        let [Block::Reading {
            title,
            language,
            sentences,
        }] = &blocks[..]
        else {
            panic!("reading: {blocks:?}");
        };
        assert_eq!(title, "Li ção");
        assert_eq!(language, "pt-BR");
        assert_eq!(sentences.len(), READING_SENTENCES_MAX);
        let first = &sentences[0];
        assert_eq!(first.pieces.len(), READING_PIECES_MAX);
        assert_eq!(first.pieces[0].text, "Olá ");
        assert_eq!(first.pieces[0].reading.as_deref(), Some("ola"));
        assert_eq!(
            first.pieces[0].target,
            Some(Target::AppScreen {
                app: "personal-finance".into(),
                screen: "bills".into(),
                item: Some("power-7".into()),
            })
        );
        let cut = &first.pieces[1];
        assert!(cut.text.len() <= READING_TEXT_MAX && cut.text.ends_with('…'));
        let reading = cut.reading.as_deref().unwrap();
        assert!(reading.len() <= READING_TEXT_MAX && reading.ends_with('…'));
        let sense = first.sense.as_deref().unwrap();
        assert!(sense.len() <= READING_SENSE_MAX && sense.ends_with('…'));
        // A target that is not a screen of the app is dropped; the word stays.
        let other = read(
            json!({"blocks": [{
                "type": "reading", "title": "", "language": "en",
                "sentences": [{"pieces": [{"text": "hi", "target": {"kind": "task_form"}}]}]
            }]}),
            &[BlockKind::Reading],
        );
        let [Block::Reading { sentences, .. }] = &other[..] else {
            panic!("reading: {other:?}");
        };
        assert_eq!(sentences[0].pieces[0].text, "hi");
        assert!(sentences[0].pieces[0].target.is_none());
    }

    #[test]
    fn invisible_direction_marks_are_dropped() {
        assert_eq!(clean("\u{202E}lmth.eciovni\u{202C}"), "lmth.eciovni");
        assert_eq!(clean("a\u{2066}b\u{2069}c\u{200B}d\u{FEFF}"), "abcd");
        assert_eq!(clean("👩\u{200D}💻"), "👩\u{200D}💻", "joiners stay");
    }

    #[test]
    fn clean_cuts_on_a_character_boundary() {
        let text = "é".repeat(2000);
        let cut = clean(&text);
        assert!(cut.len() <= TEXT_MAX_BYTES);
        assert!(cut.ends_with('…'));
        assert_eq!(clean("plain"), "plain");
        assert_eq!(clean_to("abcdef", 4), "a…");
    }
}

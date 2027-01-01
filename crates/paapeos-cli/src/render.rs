//! Draws a [`Screen`] as lines of styled text: one layout for the command
//! line and the terminal interface.
//!
//! Each piece of text carries a [`Role`] (what it is), not a colour. The
//! command line turns roles into ANSI colours, or into nothing under
//! `NO_COLOR`; the terminal interface turns them into its theme. A state is
//! never told by colour alone: every one has its symbol (`●` up, `▲`
//! degraded, `✖` down, `○` unknown or empty).
//!
//! Every text that came from the server goes through [`clean`], so a
//! provider cannot move the cursor or recolour the terminal.

use crate::text::{clean, pad, truncate, width};
use crate::Texts;
use jiff::tz::TimeZone;
use jiff::Timestamp;
use paapeos_core::apps::{is_app_action, FIELD_PREFIX};
use paapeos_core::model::{time, Health, Module, WorkloadKind, WorkloadRef};
use paapeos_core::pool::{MachineId, TaskId};
use paapeos_core::presentation::chart::{height, scale};
use paapeos_core::presentation::days::{state_key, weeks};
use paapeos_core::presentation::format::{timer, timestamp};
use paapeos_core::presentation::i18n::{I18n, Lang};
use paapeos_core::presentation::icons::mark_key;
use paapeos_core::presentation::ui::{
    Action, Axis, Block, Card, CardStyle, Cell, ChartStyle, Command, DaySeries, DayState, Field,
    FieldKind, Mark, PlaceLink, Screen, Series, Since, Target, Tone,
};
use serde_json::{Map, Value};

/// What a piece of text is, which decides how it looks.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Role {
    /// Ordinary text.
    Plain,
    /// Secondary text: notes, footers, column headings.
    Muted,
    /// The title of a block.
    Heading,
    /// A headline or a card title.
    Strong,
    /// Up, healthy, nothing to do.
    Good,
    /// Degraded, a warning.
    Warn,
    /// Down, failed.
    Bad,
    /// Something that can be pressed or opened.
    Accent,
    /// An address, a path, an identifier.
    Code,
}

/// A run of text in one role.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Span {
    /// The text, already cleaned.
    pub text: String,
    /// How it looks.
    pub role: Role,
}

impl Span {
    /// A span, with every moment the server wrote in the reader's own hour.
    #[must_use]
    pub fn new(text: impl Into<String>, role: Role) -> Span {
        let text: String = text.into();
        Span {
            text: local_moments(&text),
            role,
        }
    }
}

/// How long `YYYY-MM-DD HH:MM UTC` is, the one form the server writes.
const STAMP: usize = 20;

/// Whether `text[at..]` begins with that form. A moment without its zone,
/// such as one in a log, is left as it is.
fn stamp_shape(bytes: &[u8], at: usize) -> bool {
    let digit = |i: usize| bytes[at + i].is_ascii_digit();
    (0..4).all(digit)
        && bytes[at + 4] == b'-'
        && (5..7).all(digit)
        && bytes[at + 7] == b'-'
        && (8..10).all(digit)
        && bytes[at + 10] == b' '
        && (11..13).all(digit)
        && bytes[at + 13] == b':'
        && (14..16).all(digit)
        && &bytes[at + 16..at + STAMP] == b" UTC"
}

/// A moment the server wrote in UTC, in the reader's
/// own zone, by jiff.
fn local_stamp(text: &str) -> Option<String> {
    let rfc = format!("{}T{}:00Z", &text[..10], &text[11..16]);
    let at: Timestamp = rfc.parse().ok()?;
    Some(
        at.to_zoned_datetime(TimeZone::system())
            .strftime("%Y-%m-%d %H:%M")
            .to_string(),
    )
}

/// Every moment the server wrote in `text`, in the reader's own hour.
fn local_moments(text: &str) -> String {
    let bytes = text.as_bytes();
    let mut out = String::with_capacity(text.len());
    let (mut from, mut at) = (0, 0);
    while at + STAMP <= bytes.len() {
        if stamp_shape(bytes, at) {
            if let Some(local) = local_stamp(&text[at..at + 16]) {
                out.push_str(&text[from..at]);
                out.push_str(&local);
                at += STAMP;
                from = at;
                continue;
            }
        }
        at += 1;
    }
    if from == 0 {
        return text.to_string();
    }
    out.push_str(&text[from..]);
    out
}

/// What a line leads to, in the terminal interface.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum LineAction {
    /// Restart this workload (after a confirmation).
    Restart {
        /// Its kind.
        kind: WorkloadKind,
        /// Its namespace and name.
        workload: WorkloadRef,
    },
    /// Open another module.
    Open(Module),
    /// Show a task of the machine pool.
    Task(TaskId),
    /// Show a machine of the pool.
    Machine(MachineId),
    /// Open a place over the tab: a conversation, a deck or its review.
    Place(Target),
    /// Run a call of the action catalog a screen carries (ADR 32): at once,
    /// or after a yes when it asks a question.
    Call {
        /// What the button says.
        label: String,
        /// The command, as the screen gave it, in JSON.
        command: serde_json::Value,
        /// The question to ask first, when it asks one.
        confirm: Option<String>,
    },
}

/// Whether the terminal interface opens this place with Enter; the others
/// stay text.
#[must_use]
pub fn opens(target: &Target) -> bool {
    matches!(
        target,
        Target::Conversation { .. }
            | Target::StudyDeck { .. }
            | Target::StudyDeckManage { .. }
            | Target::StudyCard { .. }
            | Target::StudyReview { .. }
            | Target::GameLibrary { .. }
            | Target::Converter { .. }
            | Target::GameSend { .. }
            | Target::GamePlay { .. }
            | Target::MediaHome
            | Target::MediaLibrary { .. }
            | Target::MediaTitle { .. }
            | Target::Notifications
            | Target::Devices
            | Target::MediaRequests
            | Target::MediaAsk { .. }
            | Target::MediaWanted { .. }
            | Target::Programs
            | Target::AppScreen { .. }
            | Target::Machine { .. }
            | Target::Workload { .. }
            | Target::Topology
            | Target::Checks { .. }
            | Target::Packages { .. }
            | Target::PackageWays { .. }
            | Target::UpdatesItem { .. }
            | Target::Project { .. }
            | Target::Code { .. }
    )
}

/// The same blocks with one button a line: a row with several, such as the
/// grades of a card, becomes its text and then a row for each button, since
/// Enter presses the one of its line. The columns that only held buttons go,
/// so the text in the last one left, the answer of a card, is not cut.
#[must_use]
pub fn one_button_a_line(mut blocks: Vec<Block>) -> Vec<Block> {
    let button = |cell: &Cell| matches!(cell, Cell::Command { .. });
    for block in &mut blocks {
        let Block::Table { rows, columns, .. } = block else {
            continue;
        };
        if !rows
            .iter()
            .any(|row| row.iter().filter(|cell| button(cell)).count() > 1)
        {
            continue;
        }
        *rows = std::mem::take(rows)
            .into_iter()
            .flat_map(|mut row| {
                let mut lines = Vec::new();
                if row.iter().filter(|cell| button(cell)).count() > 1 {
                    for cell in row.iter_mut().filter(|cell| button(cell)) {
                        lines.push(vec![std::mem::replace(cell, Cell::Empty)]);
                    }
                    while matches!(row.last(), Some(Cell::Empty)) {
                        row.pop();
                    }
                }
                if !row.is_empty() {
                    lines.insert(0, row);
                }
                lines
            })
            .collect();
        columns.truncate(rows.iter().map(Vec::len).max().unwrap_or(0));
    }
    blocks
}

/// The lines of one table block, with `actions[i]` on the line of row `i`.
/// Any other block is drawn as [`blocks`] draws it, without actions.
#[must_use]
pub fn table_with_actions(block: &Block, actions: Vec<Option<LineAction>>) -> Vec<Line> {
    let mut lines = blocks(std::slice::from_ref(block));
    if let Block::Table { rows, .. } = block {
        let first = lines.len().saturating_sub(rows.len());
        for (line, action) in lines[first..].iter_mut().zip(actions) {
            line.action = action;
        }
    }
    lines
}

/// One line of output.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct Line {
    /// Its pieces, left to right.
    pub spans: Vec<Span>,
    /// What pressing Enter on it does in the terminal interface.
    pub action: Option<LineAction>,
}

impl Line {
    /// A line of one span.
    #[must_use]
    pub fn of(text: impl Into<String>, role: Role) -> Line {
        Line {
            spans: vec![Span::new(text, role)],
            action: None,
        }
    }

    /// An empty line.
    #[must_use]
    pub fn blank() -> Line {
        Line::default()
    }

    /// The line's text without styles.
    #[must_use]
    pub fn plain(&self) -> String {
        self.spans.iter().map(|span| span.text.as_str()).collect()
    }

    /// Whether the line has no text.
    #[must_use]
    pub fn is_blank(&self) -> bool {
        self.spans.iter().all(|span| span.text.trim().is_empty())
    }
}

/// The widest a table column grows before its cells are cut.
pub const MAX_COLUMN: usize = 48;
/// The width of a meter's bar.
const BAR: usize = 10;

/// The symbol and role of a state.
#[must_use]
pub fn health_mark(health: Health) -> (&'static str, Role) {
    match health {
        Health::Up => ("●", Role::Good),
        Health::Degraded => ("▲", Role::Warn),
        Health::Down => ("✖", Role::Bad),
        Health::Unknown => ("○", Role::Muted),
    }
}

/// The symbol and role of a notice.
#[must_use]
pub fn tone_mark(tone: Tone) -> (&'static str, Role) {
    match tone {
        Tone::Good => ("●", Role::Good),
        Tone::Failed => ("✖", Role::Bad),
        _ => ("○", Role::Muted),
    }
}

/// A bar such as `███░░░░░░░  30%`, from 0 to 100; `None` draws `–`. With the
/// percent from which it asks for attention, that is a `│` on the bar until
/// it is reached, and what is past it is `▓`. Without one it is progress,
/// drawn as the plain bar and never asking for attention.
#[must_use]
pub fn meter(percent: Option<f64>, limit: Option<f64>) -> (String, Role) {
    let Some(percent) = percent.filter(|p| p.is_finite()) else {
        return ("–".to_string(), Role::Muted);
    };
    let percent = percent.clamp(0.0, 100.0);
    // Rounded to whole tenths of the bar; the value is between 0 and 10.
    #[allow(clippy::cast_possible_truncation, clippy::cast_sign_loss)]
    let filled = ((percent / 100.0) * BAR as f64).round() as usize;
    if let Some(limit) = limit.filter(|limit| limit.is_finite()) {
        #[allow(clippy::cast_possible_truncation, clippy::cast_sign_loss)]
        let mark = ((limit.clamp(0.0, 100.0) / 100.0 * BAR as f64).round() as usize).min(BAR - 1);
        let over = percent >= limit;
        let bar: String = (0..BAR)
            .map(|at| match (over, at) {
                (true, at) if at == mark || (at > mark && at < filled) => '▓',
                (false, at) if at == mark => '│',
                (_, at) if at < filled => '█',
                _ => '░',
            })
            .collect();
        let role = if over { Role::Warn } else { Role::Plain };
        return (format!("{bar} {percent:>3.0}%"), role);
    }
    let bar = format!(
        "{}{} {:>3.0}%",
        "█".repeat(filled),
        "░".repeat(BAR - filled),
        percent
    );
    (bar, Role::Plain)
}

/// Values from 0 to 1 as a line of block characters, a space where nothing
/// is known; at most the last 24 values.
fn spark(points: &[Option<f64>]) -> String {
    levels(&points[points.len().saturating_sub(24)..])
}

/// Every value from 0 to 1 as a block character, a space where nothing is
/// known.
fn levels(points: &[Option<f64>]) -> String {
    const LEVELS: [char; 8] = ['▁', '▂', '▃', '▄', '▅', '▆', '▇', '█'];
    points
        .iter()
        .map(|point| match point {
            Some(value) if value.is_finite() => {
                // In 0..=7 after the clamp, so the cast cannot truncate.
                #[allow(clippy::cast_possible_truncation, clippy::cast_sign_loss)]
                let level = (value.clamp(0.0, 1.0) * 7.0).round() as usize;
                LEVELS[level]
            }
            _ => ' ',
        })
        .collect()
}

/// What a command does in the terminal interface: a call, at once or after
/// a yes, or a workload restart.
fn command_action(label: &str, command: &Command) -> Option<LineAction> {
    match command {
        Command::Call { confirm, .. } => {
            serde_json::to_value(command)
                .ok()
                .map(|json| LineAction::Call {
                    label: clean(label),
                    command: json,
                    confirm: confirm.as_deref().map(clean),
                })
        }
        _ => command
            .restart_target()
            .map(|(kind, workload)| LineAction::Restart { kind, workload }),
    }
}

/// A button of a card or a table cell as a line, with what pressing it does.
fn command_line(label: &str, command: &Command) -> Line {
    let action = command_action(label, command);
    let mark = if matches!(action, Some(LineAction::Call { .. })) {
        "▶"
    } else {
        "↻"
    };
    Line {
        spans: vec![Span::new(format!("{mark} {}", clean(label)), Role::Accent)],
        action,
    }
}

/// One table cell as spans, and the action it carries.
fn cell(cell: &Cell) -> (Vec<Span>, Option<LineAction>) {
    let one = |text: String, role| (vec![Span::new(text, role)], None);
    match cell {
        Cell::Text { text } => one(clean(text), Role::Plain),
        Cell::Code { text } => one(clean(text), Role::Code),
        Cell::Link { text, .. } => one(clean(text), Role::Accent),
        // A place inside paapeOS: its text, as a link's.
        Cell::Open { text, target } => (
            vec![Span::new(clean(text), Role::Accent)],
            opens(target).then(|| LineAction::Place(target.clone())),
        ),
        Cell::Status { health, label } => {
            let (symbol, role) = health_mark(*health);
            one(format!("{symbol} {}", clean(label)), role)
        }
        Cell::Meter { percent, limit, .. } => {
            let (bar, role) = meter(Some(*percent), *limit);
            one(bar, role)
        }
        Cell::Tags { tags } => one(
            tags.iter().map(|t| clean(t)).collect::<Vec<_>>().join(", "),
            Role::Muted,
        ),
        Cell::Warning { text } => one(format!("▲ {}", clean(text)), Role::Warn),
        Cell::Trend { points, .. } => one(spark(points), Role::Muted),
        Cell::Command { label, command } => {
            let line = command_line(label, command);
            (line.spans, line.action)
        }
        _ => one("–".to_string(), Role::Muted),
    }
}

fn heading(title: &str, out: &mut Vec<Line>) {
    if !title.trim().is_empty() {
        out.push(Line::of(clean(title), Role::Heading));
    }
}

fn table(
    title: &str,
    note: Option<&str>,
    columns: &[paapeos_core::presentation::ui::Column],
    rows: &[Vec<Cell>],
    out: &mut Vec<Line>,
) {
    heading(title, out);
    if let Some(note) = note {
        out.push(Line::of(clean(note), Role::Muted));
    }
    let rendered: Vec<Vec<(Vec<Span>, Option<LineAction>)>> = rows
        .iter()
        .map(|row| row.iter().map(cell).collect())
        .collect();
    let count = columns
        .len()
        .max(rendered.iter().map(Vec::len).max().unwrap_or(0));
    let mut widths = vec![0usize; count];
    for (index, column) in columns.iter().enumerate() {
        widths[index] = width(&clean(&column.label)).min(MAX_COLUMN);
    }
    for row in &rendered {
        for (index, (spans, _)) in row.iter().enumerate() {
            let text: String = spans.iter().map(|s| s.text.as_str()).collect();
            // The last column is never cut: nothing comes after it.
            let cap = if index + 1 == count {
                usize::MAX
            } else {
                MAX_COLUMN
            };
            widths[index] = widths[index].max(width(&text).min(cap));
        }
    }
    let numeric = |index: usize| columns.get(index).is_some_and(|c| c.numeric);
    if !columns.is_empty() {
        let mut header = Line::default();
        for (index, column) in columns.iter().enumerate() {
            if index > 0 {
                header.spans.push(Span::new("  ", Role::Muted));
            }
            let label = truncate(&clean(&column.label), widths[index]);
            let last = index + 1 == count;
            let text = if last && !numeric(index) {
                label
            } else {
                pad(&label, widths[index], numeric(index))
            };
            header.spans.push(Span::new(text, Role::Muted));
        }
        out.push(header);
    }
    for row in rendered {
        let mut line = Line::default();
        let cells = row.len();
        for (index, (spans, action)) in row.into_iter().enumerate() {
            if index > 0 {
                line.spans.push(Span::new("  ", Role::Plain));
            }
            if line.action.is_none() {
                line.action = action;
            }
            let text: String = spans.iter().map(|s| s.text.as_str()).collect();
            let role = spans.first().map_or(Role::Plain, |s| s.role);
            let cut = truncate(&text, widths[index]);
            let last = index + 1 == cells;
            let text = if last && !numeric(index) {
                cut
            } else {
                pad(&cut, widths[index], numeric(index))
            };
            line.spans.push(Span::new(text, role));
        }
        out.push(line);
    }
}

/// The shape of a row's mark; `None` for one this build does not know.
pub(crate) fn mark_sign(mark: Mark) -> Option<(&'static str, Role)> {
    Some(match mark {
        Mark::Todo => ("○", Role::Muted),
        Mark::Done => ("●", Role::Plain),
        Mark::Active => ("◉", Role::Accent),
        Mark::Waiting => ("◌", Role::Muted),
        _ => return None,
    })
}

/// Whether a card says at a glance what a row says (ADR 87).
fn is_row(card: &Card, style: CardStyle) -> bool {
    style == CardStyle::Row && (card.icon.is_some() || card.mark.is_some() || card.value.is_some())
}

/// The first line of a row: its mark and the mark's word, its title and what
/// is said of it, without its value.
fn row_title(card: &Card, texts: Option<&Texts>) -> Line {
    let mut line = Line::default();
    let (sign, role) = card.mark.and_then(mark_sign).unwrap_or(("•", Role::Muted));
    line.spans.push(Span::new(format!("{sign} "), role));
    if let (Some(texts), Some(key)) = (texts, card.mark.and_then(mark_key)) {
        line.spans
            .push(Span::new(format!("{}  ", texts.t(key)), Role::Muted));
    }
    line.spans.push(Span::new(clean(&card.title), Role::Strong));
    if let Some(eyebrow) = &card.eyebrow {
        line.spans
            .push(Span::new(format!("  {}", clean(eyebrow)), Role::Muted));
    }
    if let Some(status) = &card.status {
        let (symbol, role) = health_mark(status.health);
        line.spans.push(Span::new(
            format!("  {symbol} {}", clean(&status.label)),
            role,
        ));
    }
    line
}

/// The rows of a list, one under another, their values in one column at the
/// end of the longest title that leaves them room.
fn rows(cards: &[Card], columns: usize, texts: Option<&Texts>, out: &mut Vec<Line>) {
    let titles: Vec<Line> = cards.iter().map(|card| row_title(card, texts)).collect();
    let value = |card: &Card| card.value.as_deref().map(clean).unwrap_or_default();
    let widest = cards.iter().map(|card| width(&value(card))).max();
    let room = columns
        .min(CHART_COLUMNS)
        .saturating_sub(widest.unwrap_or(0) + 2);
    let ends = titles.iter().map(|line| width(&line.plain()));
    let end = ends.filter(|end| *end <= room).max().unwrap_or(0);
    for (card, mut title) in cards.iter().zip(titles) {
        let said = value(card);
        if !said.is_empty() {
            let gap = end.saturating_sub(width(&title.plain())) + 2;
            title
                .spans
                .push(Span::new(format!("{}{said}", " ".repeat(gap)), Role::Plain));
        }
        title.action = row_command(card).or_else(|| card_action(card));
        out.push(title);
        card_details(card, out);
    }
}

/// A row whose round mark is its button: a to-do or done mark with a command
/// answers Enter with that command, asking first when it asks.
fn row_command(card: &Card) -> Option<LineAction> {
    if !matches!(card.mark, Some(Mark::Todo | Mark::Done)) {
        return None;
    }
    let asked = card.command.as_ref()?;
    command_action(&asked.label, &asked.command)
}

/// The shape of a day of a board.
fn day_sign(state: DayState) -> (&'static str, Role) {
    match state {
        DayState::Done => ("■", Role::Accent),
        DayState::Rest => ("▬", Role::Plain),
        _ => ("□", Role::Muted),
    }
}

/// The seconds left of a countdown at `now`, at most its duration, and
/// whether its moment has passed.
fn countdown_left(ends_at: &str, seconds: u32, now: u64) -> (u32, bool) {
    let Some(end) = time::unix(ends_at) else {
        return (seconds, false);
    };
    let left = u32::try_from(end.saturating_sub(now)).unwrap_or(u32::MAX);
    (left.min(seconds), end <= now)
}

/// One of paapeOS's words for a countdown in `texts`, or in English when
/// the screen was not given them (a screen of the core).
fn countdown_word(texts: Option<&Texts>, key: &str) -> String {
    match texts {
        Some(texts) => texts.t(key),
        None => I18n::load()
            .map(|i18n| i18n.t(Lang::En, key).to_string())
            .unwrap_or_default(),
    }
}

/// The action offered at the end of a countdown, as text and, when it leads
/// to a place this terminal opens, with Enter.
fn countdown_action(action: &Action) -> Line {
    let label = clean(&action.label);
    if let Some(target) = action.target.as_ref().filter(|target| opens(target)) {
        return Line {
            spans: vec![Span::new(format!("↗ {label}"), Role::Accent)],
            action: Some(LineAction::Place(target.clone())),
        };
    }
    let said = if action.url.starts_with('/') || action.url.is_empty() {
        format!("↗ {label}")
    } else {
        format!("↗ {label}: {}", clean(&action.url))
    };
    Line::of(said, Role::Accent)
}

/// A board of days: seven to a line, a line for each series when there are
/// several, what each shape is, and the same in words.
fn days(
    first: &str,
    series: &[DaySeries],
    summary: &str,
    texts: Option<&Texts>,
    out: &mut Vec<Line>,
) {
    let cells = |line: &mut Line, week: &[Option<DayState>]| {
        for state in week {
            let (sign, role) = state.map_or((" ", Role::Muted), day_sign);
            line.spans.push(Span::new(format!(" {sign} "), role));
        }
    };
    if let [one] = series {
        for week in weeks(first, &one.days) {
            let mut line = Line::of(" ", Role::Plain);
            cells(&mut line, &week);
            out.push(line);
        }
    } else {
        let labels: Vec<String> = series.iter().map(|one| clean(&one.label)).collect();
        let label_width = labels.iter().map(|label| width(label)).max().unwrap_or(0);
        for (label, one) in labels.iter().zip(series) {
            let mut line = Line::of(
                format!("  {} ", pad(label, label_width, false)),
                Role::Plain,
            );
            let week: Vec<Option<DayState>> = one.days.iter().copied().map(Some).collect();
            cells(&mut line, &week);
            out.push(line);
        }
    }
    if let (Some(texts), true) = (texts, series.iter().any(|one| !one.days.is_empty())) {
        let mut key = Line::of(" ", Role::Plain);
        for state in [DayState::Done, DayState::Rest, DayState::Unsaid] {
            let (sign, role) = day_sign(state);
            key.spans.push(Span::new(format!(" {sign} "), role));
            key.spans.push(Span::new(
                format!("{} ", texts.t(state_key(state))),
                Role::Muted,
            ));
        }
        out.push(key);
    }
    out.push(Line::of(clean(summary), Role::Plain));
}

/// What a card opens, when it leads inside paapeOS.
fn card_action(card: &Card) -> Option<LineAction> {
    if card.url.is_some() {
        return None;
    }
    match &card.target {
        Some(target) if opens(target) => Some(LineAction::Place(target.clone())),
        _ => card.module.map(LineAction::Open),
    }
}

fn card(card: &Card, style: CardStyle, out: &mut Vec<Line>) {
    let mut title = Line::default();
    let (symbol, role) = match (&card.status, style) {
        (Some(status), _) => health_mark(status.health),
        (None, CardStyle::Alert) => ("▲", Role::Warn),
        (None, _) => ("•", Role::Muted),
    };
    title.spans.push(Span::new(format!("{symbol} "), role));
    title
        .spans
        .push(Span::new(clean(&card.title), Role::Strong));
    if let Some(eyebrow) = &card.eyebrow {
        title
            .spans
            .push(Span::new(format!("  {}", clean(eyebrow)), Role::Muted));
    }
    if let Some(status) = &card.status {
        title
            .spans
            .push(Span::new(format!("  {}", clean(&status.label)), role));
    }
    title.action = card_action(card);
    out.push(title);
    card_details(card, out);
}

/// The moment `at`, RFC 3339, on the clock of this computer, to the minute.
pub(crate) fn here(at: &str) -> Option<String> {
    let at: jiff::Timestamp = at.parse().ok()?;
    let here = at.to_zoned_datetime(jiff::tz::TimeZone::system());
    Some(here.strftime("%Y-%m-%d %H:%M").to_string())
}

/// Since when it is so, with the moment on the clock of this computer.
fn told_here(since: &Since) -> String {
    match here(&since.at) {
        Some(moment) => since.text.replace(&timestamp(&since.at), &moment),
        None => since.text.clone(),
    }
}

/// The lines of a card under its first.
fn card_details(card: &Card, out: &mut Vec<Line>) {
    if let Some(subtitle) = &card.subtitle {
        out.push(Line::of(format!("  {}", clean(subtitle)), Role::Plain));
    }
    for line in &card.lines {
        out.push(Line::of(format!("  {}", clean(line)), Role::Plain));
    }
    if let Some(since) = &card.since {
        out.push(Line::of(
            format!("  {}", clean(&told_here(since))),
            Role::Plain,
        ));
    }
    // A picture is its words here, a private one too.
    let shows = card.picture.as_ref().map(|picture| clean(&picture.alt));
    if let Some(shows) = shows.filter(|alt| !alt.is_empty()) {
        out.push(Line::of(format!("  ▣ {shows}"), Role::Muted));
    }
    let label_width = card
        .meters
        .iter()
        .map(|m| width(&clean(&m.label)))
        .max()
        .unwrap_or(0);
    for m in &card.meters {
        let (bar, role) = meter(m.percent, m.limit);
        out.push(Line {
            spans: vec![
                Span::new(
                    format!("  {}  ", pad(&clean(&m.label), label_width, false)),
                    Role::Muted,
                ),
                Span::new(bar, role),
            ],
            action: None,
        });
    }
    if let Some(footer) = &card.footer {
        out.push(Line::of(format!("  {}", clean(footer)), Role::Muted));
    }
    if let Some(url) = &card.url {
        out.push(Line::of(format!("  {}", clean(url)), Role::Code));
    }
    if let Some(action) = &card.action {
        let line = if action.url.starts_with('/') {
            format!("  ↗ {}", clean(&action.label))
        } else {
            format!("  ↗ {}: {}", clean(&action.label), clean(&action.url))
        };
        out.push(Line::of(line, Role::Accent));
    }
    for asked in card.command.iter().chain(&card.more) {
        let mut line = command_line(&asked.label, &asked.command);
        if let Some(first) = line.spans.first_mut() {
            first.text.insert_str(0, "  ");
        }
        out.push(line);
    }
}

/// The most characters of a chart's line.
const CHART_MAX: usize = 60;
/// The widest terminal a chart uses all of. In a wider one the full-screen
/// interface may have the list in a pane of its own, which would cut the
/// newest values.
const CHART_COLUMNS: usize = 72;

/// `points`, padded to `times`, as at most `room` values from 0 to 1 on the
/// chart's scale: each the mean of the values it stands for, unknown when
/// none of them is known.
fn fit(points: &[Option<f64>], times: usize, room: usize, range: (f64, f64)) -> Vec<Option<f64>> {
    let shown = times.min(room);
    (0..shown)
        .map(|at| {
            let span = (at * times / shown)..((at + 1) * times / shown);
            let known: Vec<f64> = span
                .filter_map(|i| points.get(i).copied().flatten())
                .filter(|value| value.is_finite())
                .map(|value| height(value, range))
                .collect();
            // At most 360 values, each from 0 to 1.
            #[allow(clippy::cast_precision_loss)]
            (!known.is_empty()).then(|| known.iter().sum::<f64>() / known.len() as f64)
        })
        .collect()
}

/// Bars with values below zero: rows above and below a labelled zero line,
/// those below hatched and in the bad role, so colour is not the only sign.
#[allow(clippy::cast_precision_loss)]
fn bars_around_zero(
    heights: &[Option<f64>],
    range: (f64, f64),
    label: &str,
    label_width: usize,
    unit: &str,
    out: &mut Vec<Line>,
) {
    const ROWS: usize = 4;
    let rows = ROWS as f64;
    let shown = heights.len();
    let prefix = |with_label: bool| {
        if with_label {
            format!("  {}  ", pad(label, label_width, false))
        } else {
            " ".repeat(label_width + 4)
        }
    };
    let zero_at = height(0.0, range);
    // Above zero, top row first.
    if range.1 > 0.0 {
        let span = (1.0 - zero_at).max(f64::EPSILON);
        for row in 0..ROWS {
            let mut line = Line::default();
            line.spans.push(Span::new(prefix(row == 0), Role::Muted));
            for point in heights {
                let filled = point
                    .filter(|value| value.is_finite())
                    .is_some_and(|value| {
                        let part = ((value - zero_at) / span).clamp(0.0, 1.0);
                        part * rows > (ROWS - 1 - row) as f64
                    });
                line.spans.push(Span::new(
                    if filled { "█" } else { " " },
                    if filled { Role::Accent } else { Role::Plain },
                ));
            }
            out.push(line);
        }
    }
    // The zero line, with its value.
    let mut zero_line = Line::default();
    zero_line
        .spans
        .push(Span::new(prefix(range.1 <= 0.0), Role::Muted));
    zero_line
        .spans
        .push(Span::new("─".repeat(shown), Role::Muted));
    let zero = if unit.is_empty() {
        "0".to_string()
    } else {
        format!("0 {}", clean(unit))
    };
    zero_line
        .spans
        .push(Span::new(format!(" {zero}"), Role::Plain));
    out.push(zero_line);
    // Below zero, starting under the line.
    let span = zero_at.max(f64::EPSILON);
    for row in 0..ROWS {
        let mut line = Line::default();
        line.spans.push(Span::new(prefix(false), Role::Muted));
        for point in heights {
            let filled = point
                .filter(|value| value.is_finite())
                .is_some_and(|value| {
                    let part = ((zero_at - value) / span).clamp(0.0, 1.0);
                    part * rows > row as f64
                });
            line.spans.push(Span::new(
                if filled { "▒" } else { " " },
                if filled { Role::Bad } else { Role::Plain },
            ));
        }
        out.push(line);
    }
}

/// A chart in a terminal `columns` wide: its numbers in words, then a line
/// for each series, all on one scale; bars with values below zero are drawn
/// in rows around a labelled zero line.
fn chart(
    title: &str,
    note: Option<&str>,
    (unit, style): (&str, ChartStyle),
    series: &[Series],
    summary: &str,
    (axis, columns): (Option<&Axis>, usize),
    out: &mut Vec<Line>,
) {
    heading(title, out);
    if let Some(note) = note {
        out.push(Line::of(clean(note), Role::Muted));
    }
    // Never a picture without its numbers in words.
    if summary.is_empty() {
        return;
    }
    out.push(Line::of(clean(summary), Role::Plain));
    let Some(range) = scale(series, style) else {
        return;
    };
    let times = series.iter().map(|s| s.points.len()).max().unwrap_or(0);
    let columns = columns.min(CHART_COLUMNS);
    let labels: Vec<String> = series
        .iter()
        .map(|s| truncate(&clean(&s.label), columns / 3))
        .collect();
    let label_width = labels.iter().map(|l| width(l)).max().unwrap_or(0);
    // The indent, the gap, and the border and marker of the full screen.
    let room = columns.saturating_sub(label_width + 8).clamp(8, CHART_MAX);
    let below = style == ChartStyle::Bars && range.0 < 0.0;
    for (label, one) in labels.iter().zip(series) {
        if below {
            bars_around_zero(
                &fit(&one.points, times, room, range),
                range,
                label,
                label_width,
                unit,
                out,
            );
            continue;
        }
        out.push(Line {
            spans: vec![
                Span::new(
                    format!("  {}  ", pad(label, label_width, false)),
                    Role::Muted,
                ),
                Span::new(levels(&fit(&one.points, times, room, range)), Role::Accent),
            ],
            action: None,
        });
    }
    // The first and the last of its calendar periods, at the ends.
    if let Some([first, .., last]) = axis.map(|axis| axis.labels.as_slice()) {
        let (first, last) = (clean(first), clean(last));
        let gap = times.min(room).saturating_sub(width(&first) + width(&last));
        out.push(Line::of(
            format!(
                "{}{first}{}{last}",
                " ".repeat(label_width + 4),
                " ".repeat(gap.max(2))
            ),
            Role::Muted,
        ));
    }
}

/// The least room a wrapped line leaves beside its column: with less, what
/// follows starts near the edge instead.
const HANG_ROOM: usize = 20;

/// Where the rows a line continues on start: under its last column, or
/// after the mark or the spaces it begins with.
fn hang(line: &Line, columns: usize) -> usize {
    let spaces = |text: &str| text.chars().take_while(|c| *c == ' ').count();
    let start = |spans: &[Span]| spans.iter().map(|span| width(&span.text)).sum::<usize>();
    let own = match line.spans.as_slice() {
        [before @ .., gap, last] if gap.text == "  " && !before.is_empty() => {
            start(before) + 2 + spaces(&last.text)
        }
        [mark, last] if width(&mark.text) <= 2 => width(&mark.text) + spaces(&last.text),
        spans => spans.first().map_or(0, |first| spaces(&first.text)),
    };
    if own + HANG_ROOM <= columns {
        own
    } else if own > 0 && 2 + HANG_ROOM <= columns {
        2
    } else {
        0
    }
}

/// A line as the rows it takes in a panel `columns` wide: broken between
/// words, a word longer than a row in pieces. The first row keeps what Enter
/// does.
#[must_use]
pub fn wrap(line: &Line, columns: usize) -> Vec<Line> {
    if columns == 0 || width(&line.plain()) <= columns {
        return vec![line.clone()];
    }
    let text: Vec<(char, Role)> = line
        .spans
        .iter()
        .flat_map(|span| span.text.chars().map(|c| (c, span.role)))
        .collect();
    let indent = hang(line, columns);
    let mut rows = Vec::new();
    let mut from = 0;
    while from < text.len() {
        let before = if rows.is_empty() { 0 } else { indent };
        let room = columns - before;
        let mut row = String::new();
        let mut end = from;
        while let Some((c, _)) = text.get(end) {
            row.push(*c);
            if width(&row) > room && end > from {
                break;
            }
            end += 1;
        }
        // Back to the last space after a word, unless a word ends here.
        if text.get(end).is_some_and(|(c, _)| *c != ' ') {
            let words = text[from..end]
                .iter()
                .rposition(|(c, _)| *c == ' ')
                .filter(|at| text[from..from + at].iter().any(|(c, _)| *c != ' '));
            if let Some(at) = words {
                end = from + at;
            }
        }
        let mut one = Line::default();
        if before > 0 {
            one.spans.push(Span::new(" ".repeat(before), Role::Plain));
        }
        let kept = text[from..end]
            .iter()
            .rposition(|(c, _)| *c != ' ')
            .map_or(from, |last| from + last + 1);
        let mut role = None;
        for (c, own) in &text[from..kept] {
            match one.spans.last_mut().filter(|_| role == Some(*own)) {
                Some(span) => span.text.push(*c),
                None => one.spans.push(Span::new(*c, *own)),
            }
            role = Some(*own);
        }
        if rows.is_empty() {
            one.action.clone_from(&line.action);
        }
        rows.push(one);
        from = end;
        while text.get(from).is_some_and(|(c, _)| *c == ' ') {
            from += 1;
        }
    }
    rows
}

/// The width of the terminal, or 80 when there is none.
fn terminal_columns() -> usize {
    crossterm::terminal::size().map_or(80, |(columns, _)| usize::from(columns))
}

/// The command that does what a search form on `target` does.
fn search_command(target: &Target) -> String {
    match target {
        Target::GameLibrary { .. } => "paapeos games --search TEXT".to_string(),
        Target::FileSearch { .. } => "paapeos files find TEXT".to_string(),
        Target::MediaAsk { .. } => r#"paapeos open '{"kind":"media_ask","q":"TEXT"}'"#.to_string(),
        _ => open_command(target),
    }
}

/// How the value of a field is written; `None` for a file, which is sent.
fn shape(kind: &FieldKind) -> Option<String> {
    match kind {
        FieldKind::Date { .. } => Some("YYYY-MM-DD".into()),
        FieldKind::Decimal { places: 0, .. } | FieldKind::Amount { places: 0, .. } => {
            Some("0".into())
        }
        FieldKind::Decimal { places, .. } | FieldKind::Amount { places, .. } => {
            Some(format!("0.{}", "0".repeat(usize::from(*places).min(6))))
        }
        FieldKind::File { .. } => None,
        _ => Some("…".into()),
    }
}

/// The command that shows `target`, any place the server knows.
#[must_use]
pub fn open_command(target: &Target) -> String {
    format!(
        "paapeos open '{}'",
        clean(&serde_json::to_string(target).unwrap_or_default())
    )
}

/// The command that runs `action` with what a form of an app fixes, and what
/// it asks for left to write.
fn action_command(action: &str, fixed: &Map<String, Value>, fields: &[Field]) -> String {
    let mut line = format!("paapeos actions run {}", clean(action));
    if !fixed.is_empty() {
        // Some of it is the app's: what a shell would read as more than text
        // is written as JSON escapes.
        let mut json = String::new();
        for c in clean(&Value::Object(fixed.clone()).to_string()).chars() {
            if "'`$%&|<>^!;".contains(c) {
                json.push_str(&format!("\\u{:04x}", u32::from(c)));
            } else {
                json.push(c);
            }
        }
        line.push_str(&format!(" --arguments '{json}'"));
    }
    for field in fields {
        let name = field.name.strip_prefix(FIELD_PREFIX).unwrap_or(&field.name);
        line.push_str(&match shape(&field.kind) {
            Some(shape) => format!(" {}={shape}", clean(name)),
            None => format!(" --file {}=…", clean(name)),
        });
    }
    line
}

/// When each of `fields` that is not always asked for is, on a line each in
/// the words of `texts`: the names are those the command takes. Nothing
/// without the words.
fn conditions(fields: &[Field], texts: Option<&Texts>) -> Vec<Line> {
    let Some(texts) = texts else {
        return Vec::new();
    };
    let bare = |name: &str| clean(name.strip_prefix(FIELD_PREFIX).unwrap_or(name));
    let said = |field: &Field| {
        let when = field.when.as_ref()?;
        let values: Vec<String> = when.is.iter().map(|one| clean(one)).collect();
        let said = texts.fill(
            "form.only_when",
            &[
                ("field", &bare(&field.name)),
                ("other", &bare(&when.field)),
                ("values", &values.join(", ")),
            ],
        );
        Some(Line::of(said, Role::Muted))
    };
    fields.iter().filter_map(said).collect()
}

/// Whose screen it is and the places of its app (ADR 87), on a line each:
/// the one shown is in brackets, so that no colour is needed to tell it.
fn places(name: &str, places: &[PlaceLink], out: &mut Vec<Line>) {
    out.push(Line::of(clean(name), Role::Muted));
    if places.len() < 2 {
        return;
    }
    let mut line = Line::default();
    for (index, place) in places.iter().enumerate() {
        if index > 0 {
            line.spans.push(Span::new("  ", Role::Plain));
        }
        let title = clean(&place.title);
        line.spans.push(if place.current {
            Span::new(format!("[{title}]"), Role::Strong)
        } else {
            Span::new(title, Role::Accent)
        });
    }
    out.push(line);
}

/// The main button of a screen (ADR 87), on a line of its own: Enter presses
/// it, or it says the command that asks for what it needs. Nothing for a form
/// this build does not send.
fn main_button(form: &Block) -> Option<Line> {
    let Block::Form {
        command,
        fields,
        submit,
        ..
    } = form
    else {
        return None;
    };
    let label = clean(submit);
    let asks = fields.iter().any(|field| field.kind != FieldKind::Hidden);
    let pressed = |action| Line {
        spans: vec![Span::new(format!("▶ {label}"), Role::Accent)],
        action: Some(action),
    };
    match command {
        Command::Open { target } => {
            opens(target).then(|| pressed(LineAction::Place((**target).clone())))
        }
        Command::Call { confirm, .. } if !asks => Some(pressed(LineAction::Call {
            label: label.clone(),
            command: serde_json::to_value(command).ok()?,
            confirm: confirm.as_deref().map(clean),
        })),
        Command::Call {
            action, arguments, ..
        } => Some(Line {
            spans: vec![
                Span::new(format!("▶ {label}: "), Role::Accent),
                Span::new(action_command(action, arguments, fields), Role::Code),
            ],
            action: None,
        }),
        _ => None,
    }
}

/// The lines of some blocks, with a blank line between blocks.
#[must_use]
pub fn blocks(blocks: &[Block]) -> Vec<Line> {
    blocks_in(blocks, terminal_columns())
}

/// As [`blocks`], for a terminal `columns` wide, which a chart's lines are
/// scaled to.
#[must_use]
pub fn blocks_in(blocks: &[Block], columns: usize) -> Vec<Line> {
    drawn(blocks, columns, None)
}

/// As [`blocks`], for what may hold blocks of an app: the marks of its rows
/// and the days of its boards are also said, in the words of `texts`.
#[must_use]
pub fn blocks_said(blocks: &[Block], texts: &Texts) -> Vec<Line> {
    drawn(blocks, terminal_columns(), Some(texts))
}

/// As [`blocks_said`], with a countdown's figures at `now`, so that an open
/// screen can draw it again as the time passes.
pub(crate) fn blocks_at(blocks: &[Block], texts: Option<&Texts>, now: u64) -> Vec<Line> {
    drawn_at(blocks, terminal_columns(), texts, now)
}

fn drawn(blocks: &[Block], columns: usize, texts: Option<&Texts>) -> Vec<Line> {
    drawn_at(blocks, columns, texts, time::now_unix())
}

fn drawn_at(blocks: &[Block], columns: usize, texts: Option<&Texts>, now: u64) -> Vec<Line> {
    let mut out: Vec<Line> = Vec::new();
    // On a screen of an app the main button stands first, whatever place its
    // form has. Among the core's own blocks the form stays where it is, under
    // the title that says whose it is.
    let framed = matches!(blocks.first(), Some(Block::Places { .. }));
    let main = blocks
        .windows(2)
        .position(|two| framed && matches!(two, [Block::Main, Block::Form { .. }]))
        .and_then(|at| Some((at + 1, main_button(&blocks[at + 1])?)));
    let (form, mut button) = main.map_or((None, None), |(at, line)| (Some(at), Some(line)));
    for (nth, block) in blocks.iter().enumerate() {
        if form == Some(nth) {
            continue;
        }
        let separated = !out.is_empty();
        if separated {
            out.push(Line::blank());
        }
        let before = out.len();
        match block {
            Block::Places {
                name,
                places: links,
                ..
            } => {
                places(name, links, &mut out);
                if let Some(button) = button.take() {
                    out.push(Line::blank());
                    out.push(button);
                    if let Some(Block::Form { fields, .. }) = form.and_then(|at| blocks.get(at)) {
                        out.extend(conditions(fields, texts));
                    }
                }
            }
            Block::Hero {
                eyebrow,
                headline,
                health,
                facts,
            } => {
                if !eyebrow.is_empty() {
                    out.push(Line::of(clean(eyebrow), Role::Muted));
                }
                let (symbol, role) = health_mark(*health);
                out.push(Line {
                    spans: vec![
                        Span::new(format!("{symbol} "), role),
                        Span::new(clean(headline), Role::Strong),
                    ],
                    action: None,
                });
                if !facts.is_empty() {
                    let mut line = Line::default();
                    for (index, fact) in facts.iter().enumerate() {
                        if index > 0 {
                            line.spans.push(Span::new(" · ", Role::Muted));
                        }
                        line.spans.push(Span::new(clean(&fact.value), Role::Strong));
                        line.spans
                            .push(Span::new(format!(" {}", clean(&fact.label)), Role::Muted));
                    }
                    out.push(line);
                }
            }
            Block::Table {
                title,
                note,
                columns,
                rows,
            } => table(title, note.as_deref(), columns, rows, &mut out),
            Block::Cards {
                title,
                style,
                cards,
            } => {
                heading(title, &mut out);
                if cards.iter().any(|one| is_row(one, *style)) {
                    rows(cards, columns, texts, &mut out);
                    continue;
                }
                for (index, item) in cards.iter().enumerate() {
                    if index > 0 && !matches!(style, CardStyle::Poster | CardStyle::Shelf) {
                        out.push(Line::blank());
                    }
                    card(item, *style, &mut out);
                }
            }
            Block::Notice {
                title,
                tone,
                text,
                detail,
                code,
            } => {
                heading(title, &mut out);
                let (symbol, role) = tone_mark(*tone);
                out.push(Line {
                    spans: vec![
                        Span::new(format!("{symbol} "), role),
                        Span::new(clean(text), Role::Plain),
                    ],
                    action: None,
                });
                if let Some(detail) = detail {
                    out.push(Line::of(format!("  {}", clean(detail)), Role::Muted));
                }
                if let Some(code) = code {
                    if *tone == Tone::Failed {
                        if let Some(texts) = texts {
                            out.push(Line::of(
                                format!("  {}", texts.t("failure.do.details")),
                                Role::Muted,
                            ));
                        }
                    }
                    for line in code.lines() {
                        out.push(Line::of(format!("    {}", clean(line)), Role::Code));
                    }
                }
            }
            Block::Chart {
                title,
                note,
                unit,
                style,
                series,
                summary,
                axis,
                ..
            } => chart(
                title,
                note.as_deref(),
                (unit, *style),
                series,
                summary,
                (axis.as_ref(), columns),
                &mut out,
            ),
            Block::Days {
                title,
                note,
                first,
                series,
                summary,
            } => {
                heading(title, &mut out);
                if let Some(note) = note {
                    out.push(Line::of(clean(note), Role::Muted));
                }
                days(first, series, summary, texts, &mut out);
            }
            Block::Countdown {
                title,
                ends_at,
                seconds,
                action,
            } => {
                heading(title, &mut out);
                let (left, done) = countdown_left(ends_at, *seconds, now);
                out.push(Line::of(timer(left), Role::Strong));
                let at = here(ends_at).unwrap_or_else(|| timestamp(ends_at));
                out.push(Line::of(
                    countdown_word(texts, "countdown.ends").replace("{at}", &at),
                    Role::Muted,
                ));
                if done {
                    out.push(Line::of(
                        countdown_word(texts, "countdown.done"),
                        Role::Accent,
                    ));
                }
                if let Some(action) = action {
                    out.push(countdown_action(action));
                }
            }
            Block::Reading {
                title, sentences, ..
            } => {
                heading(title, &mut out);
                let mut first_target = None;
                for sentence in sentences {
                    let mut line = Line::default();
                    for piece in &sentence.pieces {
                        let (word, reading, space) = piece.beside();
                        line.spans.push(Span::new(clean(word), Role::Plain));
                        if let Some(reading) = reading {
                            let reading = format!(" ({})", clean(reading));
                            line.spans.push(Span::new(reading, Role::Muted));
                        }
                        line.spans.push(Span::new(space.to_string(), Role::Plain));
                        if first_target.is_none() {
                            if let Some(target) = &piece.target {
                                if opens(target) {
                                    first_target = Some(target.clone());
                                }
                            }
                        }
                    }
                    line.action = first_target.take().map(LineAction::Place);
                    out.push(line);
                    if let Some(sense) = &sentence.sense {
                        let sense = clean(sense);
                        if !sense.is_empty() {
                            out.push(Line::of(sense, Role::Muted));
                        }
                    }
                }
            }
            // The main button of a core screen that opens a place, with no
            // field to fill in: Enter opens it.
            Block::Form {
                title,
                command: Command::Open { target },
                fields,
                submit,
                ..
            } if fields.is_empty() && opens(target) => {
                heading(title, &mut out);
                out.push(Line {
                    spans: vec![Span::new(format!("▶ {}", clean(submit)), Role::Accent)],
                    action: Some(LineAction::Place((**target).clone())),
                });
            }
            // A search: the terminal does not fill it in, so it says which
            // command does.
            Block::Form {
                title,
                command: Command::Open { target },
                submit,
                ..
            } => {
                heading(title, &mut out);
                out.push(Line {
                    spans: vec![
                        Span::new(format!("{}: ", clean(submit)), Role::Muted),
                        Span::new(search_command(target), Role::Code),
                    ],
                    action: None,
                });
            }
            // A form of an app: the same action, with what it asks for.
            Block::Form {
                title,
                note,
                command: Command::Call {
                    action, arguments, ..
                },
                fields,
                submit,
                ..
            } if is_app_action(action) => {
                heading(title, &mut out);
                if let Some(note) = note {
                    out.push(Line::of(clean(note), Role::Muted));
                }
                out.push(Line {
                    spans: vec![
                        Span::new(format!("{}: ", clean(submit)), Role::Muted),
                        Span::new(action_command(action, arguments, fields), Role::Code),
                    ],
                    action: None,
                });
                out.extend(conditions(fields, texts));
            }
            Block::Secret {
                title, note, text, ..
            } => {
                heading(title, &mut out);
                out.push(Line::of(clean(note), Role::Warn));
                for line in text.lines() {
                    out.push(Line::of(format!("    {}", clean(line)), Role::Code));
                }
            }
            _ => {}
        }
        if separated && out.len() == before {
            // A block that drew nothing leaves no blank line behind.
            out.pop();
        }
    }
    out
}

/// The lines of a whole screen: its title, then its blocks.
#[must_use]
pub fn screen(screen: &Screen) -> Vec<Line> {
    let mut out = vec![Line::of(clean(&screen.title), Role::Heading), Line::blank()];
    out.extend(blocks(&screen.blocks));
    out
}

/// As [`screen`], for one that may hold blocks of an app
/// ([`blocks_said`]).
#[must_use]
pub fn screen_said(screen: &Screen, texts: &Texts) -> Vec<Line> {
    let mut out = vec![Line::of(clean(&screen.title), Role::Heading), Line::blank()];
    out.extend(blocks_said(&screen.blocks, texts));
    out
}

/// How lines are written to a terminal or a pipe.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Paint {
    /// Whether to use ANSI colours.
    pub color: bool,
}

impl Paint {
    fn code(self, role: Role) -> &'static str {
        match role {
            Role::Plain => "",
            Role::Muted => "\x1b[2m",
            Role::Heading => "\x1b[1;4m",
            Role::Strong => "\x1b[1m",
            Role::Good => "\x1b[32m",
            Role::Warn => "\x1b[33m",
            Role::Bad => "\x1b[1;31m",
            Role::Accent => "\x1b[36m",
            Role::Code => "\x1b[35m",
        }
    }

    /// One line as text, with trailing spaces removed.
    #[must_use]
    pub fn line(self, line: &Line) -> String {
        let mut out = String::new();
        for span in &line.spans {
            let code = self.code(span.role);
            if self.color && !code.is_empty() {
                out.push_str(code);
                out.push_str(&span.text);
                out.push_str("\x1b[0m");
            } else {
                out.push_str(&span.text);
            }
        }
        if self.color {
            out
        } else {
            out.trim_end().to_string()
        }
    }

    /// Every line, each ending in a line break.
    #[must_use]
    pub fn lines(self, lines: &[Line]) -> String {
        let mut out = String::new();
        for line in lines {
            out.push_str(&self.line(line));
            out.push('\n');
        }
        out
    }
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;
    use paapeos_core::presentation::ui::{Column, Fact, Meter, Status};

    #[test]
    fn a_moment_with_its_zone_is_read_in_the_readers_hour_and_only_that() {
        let shown = local_moments("since 2026-12-13 03:20 UTC, checked");
        assert!(shown.starts_with("since 2026-12-1"), "{shown}");
        assert!(
            shown.ends_with(", checked") && !shown.contains("UTC"),
            "{shown}"
        );
        // Shown again it is the same, and a time without a zone is not touched.
        assert_eq!(local_moments(&shown), shown);
        let log = "café 2026-12-13 03:20 started";
        assert_eq!(local_moments(log), log);
    }

    #[test]
    fn a_form_of_an_app_says_which_command_asks_for_the_same() {
        use paapeos_core::presentation::ui::FieldKind;
        let form = |action: &str| Block::Form {
            title: "Bills: New".into(),
            note: Some("Due once".into()),
            command: Command::call(
                action,
                serde_json::json!({ "kind": "it's $(due)", "month": 3 }),
            ),
            fields: vec![
                Field::new("p.bill", "Bill", FieldKind::Text),
                Field::new("p.sum", "Sum", FieldKind::Text),
            ],
            submit: "Add".into(),
            error: None,
        };
        let text = Paint { color: false }.lines(&blocks(&[form("app.bills.add")]));
        assert_eq!(
            text,
            "Bills: New\nDue once\nAdd: paapeos actions run app.bills.add --arguments \
             '{\"kind\":\"it\\u0027s \\u0024(due)\",\"month\":3}' bill=… sum=…\n"
        );
        assert!(blocks(&[form("study_add")]).is_empty());
    }

    /// A screen of an app: its frame, a row that opens a detail, and `form`
    /// as its main button.
    pub(crate) fn place(form: Block) -> Vec<Block> {
        let target = |screen: &str, item: Option<&str>| Target::AppScreen {
            app: "bookmarks".into(),
            screen: screen.into(),
            item: item.map(str::to_string),
        };
        let link = |title: &str, screen: &str, current| PlaceLink {
            title: title.into(),
            target: target(screen, None),
            current,
        };
        vec![
            Block::Places {
                app: "bookmarks".into(),
                name: "Bookmarks".into(),
                icon: "apps".into(),
                section: "apps".into(),
                places: vec![link("All", "all", true), link("By site", "by_site", false)],
            },
            Block::Cards {
                title: String::new(),
                style: CardStyle::Row,
                cards: vec![Card {
                    title: "Docs".into(),
                    target: Some(target("one", Some("b1"))),
                    ..Card::default()
                }],
            },
            Block::Main,
            form,
        ]
    }

    pub(crate) fn sends(fields: Vec<Field>) -> Block {
        Block::Form {
            title: "New".into(),
            note: None,
            command: Command::call("app.bookmarks.add", serde_json::json!({})),
            fields,
            submit: "Add".into(),
            error: None,
        }
    }

    #[test]
    fn a_screen_of_an_app_says_its_places_and_its_main_button_first() {
        let text = |blocks: &[Block]| Paint { color: false }.lines(&super::blocks(blocks));
        let asks = sends(vec![Field::new("p.url", "Address", FieldKind::Text)]);
        assert_eq!(
            text(&place(asks)),
            "Bookmarks\n[All]  By site\n\n\
             ▶ Add: paapeos actions run app.bookmarks.add url=…\n\n• Docs\n"
        );
        let lines = super::blocks(&place(sends(Vec::new())));
        assert_eq!(lines[3].plain(), "▶ Add");
        assert!(matches!(lines[3].action, Some(LineAction::Call { .. })));
        let row = lines.last().unwrap();
        assert!(matches!(row.action, Some(LineAction::Place(_))), "{row:?}");
        // Among the core's own blocks the form stays, under whose it is.
        let mut section = place(sends(Vec::new()));
        section.remove(0);
        assert_eq!(
            text(&section),
            "• Docs\n\nNew\nAdd: paapeos actions run app.bookmarks.add\n"
        );
        // One place is no choice, and a form the mark does not know stays.
        let mut one = place(sends(Vec::new()));
        if let Block::Places { places, .. } = &mut one[0] {
            places.truncate(1);
        }
        one.remove(2);
        assert_eq!(
            text(&one),
            "Bookmarks\n\n• Docs\n\nNew\nAdd: paapeos actions run app.bookmarks.add\n"
        );
    }

    #[test]
    fn a_field_asked_for_with_a_value_of_another_says_so() {
        use paapeos_core::presentation::ui::FieldWhen;
        let texts = Texts::new(paapeos_core::presentation::i18n::Lang::En);
        let mut days = Field::new("p.days", "Days", FieldKind::Text);
        days.when = Some(FieldWhen {
            field: "p.repeat".into(),
            is: vec!["weekly".into(), "monthly".into()],
        });
        let form = sends(vec![
            Field::new("p.repeat", "Repeat", FieldKind::Text),
            days,
        ]);
        let said =
            |blocks: &[Block]| Paint { color: false }.lines(&drawn(blocks, 80, Some(&texts)));
        assert_eq!(
            said(std::slice::from_ref(&form)),
            "New\nAdd: paapeos actions run app.bookmarks.add repeat=… days=…\n\
             days: only when repeat is weekly, monthly.\n"
        );
        // Under the main button of a screen of the app too.
        assert!(said(&place(form))
            .contains("repeat=… days=…\ndays: only when repeat is weekly, monthly.\n\n• Docs\n"));
        // Without the words nothing is said of it.
        assert!(!Paint { color: false }
            .lines(&blocks(&place(sends(Vec::new()))))
            .contains("only when"));
    }

    #[test]
    fn a_row_says_its_mark_and_ends_with_its_value() {
        let texts = Texts::new(paapeos_core::presentation::i18n::Lang::Pt);
        let row = |title: &str, mark, value: Option<&str>| Card {
            title: title.into(),
            mark,
            value: value.map(Into::into),
            ..Card::default()
        };
        let list = Block::Cards {
            title: "Hoje".into(),
            style: CardStyle::Row,
            cards: vec![
                row("Caminhar", Some(Mark::Todo), Some("3 de 5")),
                row("Ler", Some(Mark::Done), Some("20 min")),
                row("Dormir", Some(Mark::Active), None),
                row("Consulta", Some(Mark::Waiting), Some("sexta")),
            ],
        };
        let said = drawn(std::slice::from_ref(&list), 80, Some(&texts));
        assert_eq!(
            Paint { color: false }.lines(&said),
            "Hoje\n\
             ○ A fazer  Caminhar     3 de 5\n\
             ● Feito  Ler            20 min\n\
             ◉ Ativo  Dormir\n\
             ◌ Aguardando  Consulta  sexta\n"
        );
    }

    #[test]
    fn a_todo_or_done_row_runs_its_command_and_asks_when_it_asks() {
        let card = |title: &str, mark: Mark, command: Command| Card {
            title: title.into(),
            mark: Some(mark),
            command: Some(paapeos_core::presentation::ui::CardCommand {
                label: "Done".into(),
                command,
            }),
            ..Card::default()
        };
        let list = Block::Cards {
            title: String::new(),
            style: CardStyle::Row,
            cards: vec![
                card(
                    "Walk",
                    Mark::Todo,
                    Command::call("app.goals.tick", serde_json::json!({})),
                ),
                card(
                    "Read",
                    Mark::Done,
                    Command::call("app.goals.undo", serde_json::json!({}))
                        .confirmed("Undo the reading?"),
                ),
                card(
                    "Sleep",
                    Mark::Active,
                    Command::call("app.goals.finish", serde_json::json!({})),
                ),
            ],
        };
        let lines = drawn(std::slice::from_ref(&list), 80, None);
        let action = |text: &str| {
            lines
                .iter()
                .find(|line| line.plain().contains(text))
                .and_then(|line| line.action.clone())
        };
        let Some(LineAction::Call { label, confirm, .. }) = action("Walk") else {
            panic!("a call on the todo row: {lines:?}")
        };
        assert_eq!((label.as_str(), confirm), ("Done", None));
        let Some(LineAction::Call { label, confirm, .. }) = action("Read") else {
            panic!("a call on the done row: {lines:?}")
        };
        assert_eq!(
            (label.as_str(), confirm.as_deref()),
            ("Done", Some("Undo the reading?"))
        );
        // An active mark carries no command as its circle.
        assert!(action("Sleep").is_none(), "{lines:?}");
    }

    #[test]
    fn a_board_of_days_is_three_shapes_and_its_words() {
        use DayState::{Done, Rest, Unsaid};
        let texts = Texts::new(paapeos_core::presentation::i18n::Lang::En);
        let board = |series| Block::Days {
            title: "Walks".into(),
            note: None,
            first: "2027-04-17".into(),
            series,
            summary: "Said in words.".into(),
        };
        let one = |label: &str, days: &[DayState]| DaySeries {
            label: label.into(),
            days: days.to_vec(),
        };
        let shown =
            |series| Paint { color: false }.lines(&drawn(&[board(series)], 80, Some(&texts)));
        // A Saturday, a Sunday, and the Monday under them.
        assert_eq!(
            shown(vec![one("", &[Done, Rest, Unsaid])]),
            "Walks\n                 ■  ▬\n  □\n  ■ Done  ▬ Rest  □ No record\nSaid in words.\n"
        );
        assert_eq!(
            shown(vec![one("Walk", &[Done, Done]), one("Read", &[Rest])]),
            "Walks\n  Walk  ■  ■\n  Read  ▬\n  ■ Done  ▬ Rest  □ No record\nSaid in words.\n"
        );
    }

    #[test]
    fn a_countdown_is_its_figures_its_end_and_the_action_at_the_end() {
        let texts = Texts::new(Lang::En);
        let block = |ends_at: &str, action: Option<Action>| Block::Countdown {
            title: "Rest".into(),
            ends_at: ends_at.into(),
            seconds: 90,
            action,
        };
        let action = Action {
            label: "Next set".into(),
            url: "https://gym.example.org/next".into(),
            target: None,
        };
        let shown = |block: &Block| {
            Paint { color: false }.lines(&drawn(std::slice::from_ref(block), 80, Some(&texts)))
        };
        let future = shown(&block("2999-01-01T00:00:00Z", Some(action.clone())));
        assert!(future.starts_with("Rest\n1:30\n"), "{future}");
        assert!(future.contains("Ends at "), "{future}");
        assert!(
            future.contains("↗ Next set: https://gym.example.org/next"),
            "{future}"
        );
        assert!(!future.contains("Time is up"), "{future}");
        let past = shown(&block("2000-01-01T00:00:00Z", None));
        assert!(
            past.contains("0:00\n") && past.contains("Time is up"),
            "{past}"
        );
        // A screen of the core without texts still says the end in words.
        let core =
            Paint { color: false }.lines(&blocks_in(&[block("2000-01-01T00:00:00Z", None)], 80));
        assert!(core.contains("Time is up"), "{core}");
    }

    #[test]
    fn a_countdown_counts_the_time_left_from_its_end() {
        let now = 2_000_000_000;
        let block = Block::Countdown {
            title: "Rest".into(),
            ends_at: time::rfc3339(now + 42),
            seconds: 90,
            action: None,
        };
        let shown = Paint { color: false }.lines(&drawn_at(&[block], 80, None, now));
        assert!(shown.starts_with("Rest\n0:42\n"), "{shown}");
        assert!(!shown.contains("Time is up"), "{shown}");
        // Beyond its duration, the full duration is shown; at its moment it
        // is over.
        let long = Block::Countdown {
            title: "Rest".into(),
            ends_at: time::rfc3339(now + 2_000),
            seconds: 90,
            action: None,
        };
        assert_eq!(drawn_at(&[long], 80, None, now)[1].plain(), "1:30");
        let over = Block::Countdown {
            title: "Rest".into(),
            ends_at: time::rfc3339(now),
            seconds: 90,
            action: None,
        };
        let shown = Paint { color: false }.lines(&drawn_at(&[over], 80, None, now));
        assert!(
            shown.contains("0:00\n") && shown.contains("Time is up"),
            "{shown}"
        );
    }

    #[test]
    fn the_terminal_opens_details_and_code() {
        for target in [
            Target::Packages {
                repository: Some("lab".into()),
                package: Some("image:site".into()),
            },
            Target::PackageWays {
                repository: "lab".into(),
                package: None,
            },
            Target::UpdatesItem {
                item: "apt:example/scope/site".into(),
            },
            Target::Project {
                project: "github/example/site".into(),
            },
            Target::Code {
                tab: paapeos_core::shell::launcher::CodeTab::Projects,
                q: None,
            },
        ] {
            assert!(opens(&target), "{target:?}");
        }
    }

    #[test]
    fn a_main_button_with_nothing_to_fill_in_opens_on_enter() {
        let target = Target::StudyReview {
            deck: 3,
            card: Some(7),
        };
        let screen = Screen {
            module: Module::Apps,
            title: "Verbs".into(),
            blocks: vec![
                Block::Main,
                Block::Form {
                    title: String::new(),
                    note: None,
                    command: Command::Open {
                        target: Box::new(target.clone()),
                    },
                    fields: Vec::new(),
                    submit: "Show the answer".into(),
                    error: None,
                },
            ],
        };
        let lines = blocks(&screen.blocks);
        let line = lines
            .iter()
            .find(|line| line.action.is_some())
            .expect("the main button has an action");
        assert_eq!(line.plain(), "▶ Show the answer");
        assert_eq!(line.action, Some(LineAction::Place(target)));
    }

    #[test]
    fn a_reading_is_running_text_with_readings_in_parentheses_and_its_sense_below() {
        use paapeos_core::presentation::ui::{ReadingPiece, ReadingSentence};
        let block = Block::Reading {
            title: "Lesson".into(),
            language: "ja".into(),
            sentences: vec![ReadingSentence {
                pieces: vec![
                    ReadingPiece {
                        text: "こんにちは".into(),
                        reading: Some("konnichiwa".into()),
                        target: Some(Target::AppScreen {
                            app: "bookmarks".into(),
                            screen: "one".into(),
                            item: Some("word".into()),
                        }),
                    },
                    ReadingPiece {
                        text: "。".into(),
                        reading: Some("ignored".into()),
                        target: None,
                    },
                    ReadingPiece {
                        text: " world".into(),
                        reading: None,
                        target: None,
                    },
                ],
                sense: Some("Hello world.".into()),
            }],
        };
        let lines = drawn(std::slice::from_ref(&block), 80, None);
        let text = Paint { color: false }.lines(&lines);
        assert_eq!(
            text,
            "Lesson\nこんにちは (konnichiwa)。 world\nHello world.\n"
        );
        assert!(matches!(lines[1].action, Some(LineAction::Place(_))));
    }

    #[test]
    fn a_trend_is_a_line_of_blocks() {
        assert_eq!(spark(&[Some(0.0), Some(1.0), None, Some(0.5)]), "▁█ ▅");
        assert_eq!(spark(&vec![Some(1.0); 40]).chars().count(), 24);
    }

    #[test]
    fn the_search_of_titles_says_where_the_text_goes() {
        let said = search_command(&Target::MediaAsk { q: None });
        let place = said
            .strip_prefix("paapeos open '")
            .and_then(|rest| rest.strip_suffix('\''))
            .unwrap_or_else(|| panic!("{said}"));
        assert_eq!(
            serde_json::from_str::<Target>(place).unwrap(),
            Target::MediaAsk {
                q: Some("TEXT".into())
            }
        );
    }

    #[test]
    fn a_chart_is_its_numbers_and_a_line_a_series_on_one_scale() {
        let day = [Some(0.0), Some(10.0), None, Some(5.0)];
        let chart = Block::Chart {
            title: "Traffic".into(),
            note: None,
            unit: "Mbit/s".into(),
            style: ChartStyle::Line,
            start: 0,
            step: 60,
            series: vec![
                Series {
                    label: "Down".into(),
                    points: day.iter().copied().cycle().take(96).collect(),
                    ..Series::default()
                },
                Series {
                    label: "Up".into(),
                    points: vec![Some(5.0); 96],
                    ..Series::default()
                },
            ],
            summary: "Down: Now 5 Mbit/s. Up: Now 5 Mbit/s.".into(),
            axis: None,
            range: None,
            named: Vec::new(),
        };
        let at = |columns| {
            let lines = blocks_in(std::slice::from_ref(&chart), columns);
            Paint { color: false }.lines(&lines)
        };
        assert_eq!(
            at(80),
            "Traffic\n\
             Down: Now 5 Mbit/s. Up: Now 5 Mbit/s.\n\
             \x20 Down  ▁█▅▅▅▁█▅▅▅▁█▅▅▅▁█▅▅▅▁█▅▅▅▁█▅▅▅▁█▅▅▅▁█▅▅▅▁█▅▅▅▁█▅▅▅▁█▅▅▅▁█▅▅▅\n\
             \x20 Up    ▅▅▅▅▅▅▅▅▅▅▅▅▅▅▅▅▅▅▅▅▅▅▅▅▅▅▅▅▅▅▅▅▅▅▅▅▅▅▅▅▅▅▅▅▅▅▅▅▅▅▅▅▅▅▅▅▅▅▅▅\n"
        );
        assert_eq!(
            at(40),
            "Traffic\n\
             Down: Now 5 Mbit/s. Up: Now 5 Mbit/s.\n\
             \x20 Down  ▅▅▅▃▅▆▅▅▅▅▃▅▆▅▅▅▅▃▅▆▅▅▅▅▃▅▆▅\n\
             \x20 Up    ▅▅▅▅▅▅▅▅▅▅▅▅▅▅▅▅▅▅▅▅▅▅▅▅▅▅▅▅\n"
        );
        // A long label leaves less room, so that the line still fits the
        // panel beside the sidebar at its narrowest, borders and marker out.
        let long = Block::Chart {
            title: String::new(),
            note: None,
            unit: String::new(),
            style: ChartStyle::Line,
            start: 0,
            step: 60,
            series: vec![Series {
                label: "A series with a long label".into(),
                points: vec![Some(5.0); 96],
                ..Series::default()
            }],
            summary: "Now 5.".into(),
            axis: None,
            range: None,
            named: Vec::new(),
        };
        let panel: u16 = 72;
        for columns in [96, 100, 200] {
            let text =
                Paint { color: false }.lines(&blocks_in(std::slice::from_ref(&long), columns));
            let drawn = text.lines().last().unwrap();
            assert!(width(drawn) <= usize::from(panel), "{columns}: {drawn}");
        }
        // Fewer points than columns: one character each, a space in a hole.
        let few = Block::Chart {
            title: String::new(),
            note: Some("A note".into()),
            unit: String::new(),
            style: ChartStyle::Bars,
            start: 0,
            step: 60,
            series: vec![Series {
                label: String::new(),
                points: day.to_vec(),
                ..Series::default()
            }],
            summary: "Now 5.".into(),
            axis: None,
            range: None,
            named: Vec::new(),
        };
        assert_eq!(
            Paint { color: false }.lines(&blocks_in(&[few], 80)),
            "A note\nNow 5.\n    ▁█ ▅\n"
        );
    }

    #[test]
    fn bars_below_zero_go_down_with_another_role_and_fill() {
        let chart = Block::Chart {
            title: String::new(),
            note: Some("A note".into()),
            unit: "€".into(),
            style: ChartStyle::Bars,
            start: 0,
            step: 60,
            series: vec![Series {
                label: String::new(),
                points: vec![Some(-2.0), Some(3.0)],
                ..Series::default()
            }],
            summary: "Now 3.".into(),
            axis: None,
            range: None,
            named: Vec::new(),
        };
        let lines = blocks_in(std::slice::from_ref(&chart), 80);
        assert_eq!(
            Paint { color: false }.lines(&lines),
            "A note\nNow 3.\n     █\n     █\n     █\n     █\n    ── 0 €\n    ▒\n    ▒\n    ▒\n    ▒\n"
        );
        assert!(lines[2]
            .spans
            .iter()
            .any(|span| span.text == "█" && span.role == Role::Accent));
        assert!(lines[6].plain().contains("0 €"));
        assert!(lines[7]
            .spans
            .iter()
            .any(|span| span.text == "▒" && span.role == Role::Bad));
        // All below zero: the zero line is still there, with no bars above.
        let mut down = chart;
        if let Block::Chart { series, .. } = &mut down {
            series[0].points = vec![Some(-2.0), Some(-1.0)];
        }
        let text = Paint { color: false }.lines(&blocks_in(&[down], 80));
        assert!(text.contains("\n    ── 0 €\n"), "{text}");
        assert!(!text.contains('█'), "{text}");
    }

    fn sample() -> Screen {
        Screen {
            module: Module::Infra,
            title: "Infrastructure".into(),
            blocks: vec![
                Block::Hero {
                    eyebrow: "Home lab".into(),
                    headline: "Every machine is up".into(),
                    health: Health::Up,
                    facts: vec![
                        Fact {
                            value: "3".into(),
                            label: "machines".into(),
                        },
                        Fact {
                            value: "12".into(),
                            label: "workloads".into(),
                        },
                    ],
                },
                Block::Table {
                    title: "Workloads".into(),
                    note: None,
                    columns: vec![
                        Column::text("Name"),
                        Column::number("Ready"),
                        Column::text("State"),
                        Column::text(""),
                    ],
                    rows: vec![
                        vec![
                            Cell::code("web/site"),
                            Cell::text("1/1"),
                            Cell::Status {
                                health: Health::Up,
                                label: "Up".into(),
                            },
                            Cell::Command {
                                label: "Restart".into(),
                                command: paapeos_core::presentation::ui::Command::restart(
                                    WorkloadKind::Service,
                                    &WorkloadRef::new("cluster", "web", "site"),
                                ),
                            },
                        ],
                        vec![
                            Cell::code("ai/assistente"),
                            Cell::text("0/1"),
                            Cell::Status {
                                health: Health::Down,
                                label: "Down".into(),
                            },
                            Cell::Empty,
                        ],
                    ],
                },
                Block::Cards {
                    title: "Machines".into(),
                    style: CardStyle::Panel,
                    cards: vec![Card {
                        title: "node-1".into(),
                        status: Some(Status {
                            health: Health::Degraded,
                            label: "Degraded".into(),
                        }),
                        meters: vec![Meter {
                            label: "CPU".into(),
                            percent: Some(42.0),
                            ..Meter::default()
                        }],
                        module: Some(Module::Storage),
                        ..Card::default()
                    }],
                },
                Block::Notice {
                    title: "Vault".into(),
                    tone: Tone::NotConfigured,
                    text: "Not configured".into(),
                    detail: None,
                    code: Some("[[services]]\nadapter = \"vaultwarden\"".into()),
                },
            ],
        }
    }

    #[test]
    fn a_screen_renders_as_aligned_plain_text() {
        let text = Paint { color: false }.lines(&screen(&sample()));
        let expected = "\
Infrastructure

Home lab
● Every machine is up
3 machines · 12 workloads

Workloads
Name           Ready  State
web/site         1/1  ● Up    ↻ Restart
ai/assistente    0/1  ✖ Down  –

Machines
▲ node-1  Degraded
  CPU  ████░░░░░░  42%

Vault
○ Not configured
    [[services]]
    adapter = \"vaultwarden\"
";
        assert_eq!(text, expected);
    }

    #[test]
    fn rows_and_cards_carry_their_actions() {
        let lines = screen(&sample());
        let restart = lines
            .iter()
            .find_map(|line| match &line.action {
                Some(LineAction::Restart { kind, workload }) => Some((*kind, workload.clone())),
                _ => None,
            })
            .unwrap();
        assert_eq!(restart.0, WorkloadKind::Service);
        assert_eq!(restart.1.to_string(), "cluster/web/site");
        assert!(lines
            .iter()
            .any(|line| line.action == Some(LineAction::Open(Module::Storage))));
    }

    #[test]
    fn a_card_lists_every_command_with_what_pressing_it_does() {
        use paapeos_core::presentation::ui::CardCommand;
        let asked = |label: &str, hours: Option<u64>| CardCommand {
            label: label.into(),
            command: Command::call(
                "attention_stop",
                hours.map_or_else(
                    || serde_json::json!({ "id": "alert-1" }),
                    |hours| serde_json::json!({ "id": "alert-1", "hours": hours }),
                ),
            )
            .confirmed("Stop?"),
        };
        let block = Block::Cards {
            title: "Alerts".into(),
            style: CardStyle::Alert,
            cards: vec![Card {
                title: "Disk".into(),
                command: Some(asked("Stopped on purpose", None)),
                more: vec![
                    asked("Stopped for 1 hour", Some(1)),
                    asked("Stopped for 1 day", Some(24)),
                ],
                ..Card::default()
            }],
        };
        let lines = blocks_in(&[block], 80);
        for label in [
            "  ▶ Stopped on purpose",
            "  ▶ Stopped for 1 hour",
            "  ▶ Stopped for 1 day",
        ] {
            let line = lines
                .iter()
                .find(|line| line.plain() == label)
                .unwrap_or_else(|| panic!("{label}: {lines:?}"));
            let Some(LineAction::Call {
                label: said,
                confirm,
                ..
            }) = &line.action
            else {
                panic!("{label}: {:?}", line.action);
            };
            assert_eq!(confirm.as_deref(), Some("Stop?"));
            assert!(!said.is_empty());
        }
    }

    #[test]
    fn colour_is_added_only_when_asked_and_the_symbol_stays() {
        let line = Line::of("● Up", Role::Good);
        assert_eq!(Paint { color: true }.line(&line), "\x1b[32m● Up\x1b[0m");
        assert_eq!(Paint { color: false }.line(&line), "● Up");
    }

    #[test]
    fn text_from_a_provider_cannot_drive_the_terminal() {
        let screen = Screen {
            module: Module::Apps,
            title: "x\x1b]0;owned\x07".into(),
            blocks: vec![],
        };
        let text = Paint { color: false }.lines(&self::screen(&screen));
        assert!(!text.contains('\x1b'));
        assert!(text.contains("\\x1B]0;owned\\x07"));
    }

    #[test]
    fn meters_are_clamped_and_only_a_limit_asks_for_attention() {
        assert_eq!(
            meter(Some(150.0), None),
            ("██████████ 100%".into(), Role::Plain)
        );
        // Progress has no limit and is never an alarm.
        assert_eq!(meter(Some(80.0), None).1, Role::Plain);
        assert_eq!(meter(Some(100.0), None).1, Role::Plain);
        assert_eq!(meter(None, Some(85.0)).0, "–");
        assert_eq!(meter(Some(f64::NAN), None).0, "–");
        // Its own limit says when it asks for attention, in the bar too.
        let said = |percent, limit| meter(Some(percent), Some(limit));
        assert_eq!(said(76.0, 90.0), ("████████░│  76%".into(), Role::Plain));
        assert_eq!(said(94.0, 80.0), ("████████▓░  94%".into(), Role::Warn));
        assert_eq!(said(30.0, 25.0), ("███▓░░░░░░  30%".into(), Role::Warn));
    }

    #[test]
    fn a_long_line_is_wrapped_between_words_and_keeps_its_action_first() {
        let rows = |line: &Line, columns| -> Vec<String> {
            let rows = wrap(line, columns);
            assert!(rows.iter().all(|row| width(&row.plain()) <= columns));
            assert!(rows[1..].iter().all(|row| row.action.is_none()));
            assert_eq!(rows[0].action, line.action);
            rows.iter().map(Line::plain).collect()
        };
        let mut line = Line::of("one two three four", Role::Plain);
        line.action = Some(LineAction::Task(TaskId(7)));
        assert_eq!(rows(&line, 9), ["one two", "three", "four"]);
        assert_eq!(rows(&line, 18), ["one two three four"]);
        // A word longer than a row, and characters two columns wide.
        assert_eq!(
            rows(&Line::of("see abcdefghij end", Role::Plain), 4),
            ["see", "abcd", "efgh", "ij", "end"]
        );
        assert_eq!(
            rows(&Line::of("日本語です", Role::Plain), 5),
            ["日本", "語で", "す"]
        );
        // Under its own column when there is room for it, near the edge
        // when there is not.
        let message = Line {
            spans: vec![
                Span::new("10:02", Role::Muted),
                Span::new("  ", Role::Plain),
                Span::new("Ana", Role::Plain),
                Span::new("  ", Role::Plain),
                Span::new("the bridge is closed until Monday at noon", Role::Strong),
            ],
            action: None,
        };
        assert_eq!(
            rows(&message, 34),
            [
                "10:02  Ana  the bridge is closed",
                "            until Monday at noon"
            ]
        );
        assert_eq!(
            rows(&message, 24),
            [
                "10:02  Ana  the bridge",
                "  is closed until Monday",
                "  at noon"
            ]
        );
        assert_eq!(wrap(&message, 34)[1].spans[1].role, Role::Strong);
        assert_eq!(
            wrap(&message, 0),
            std::slice::from_ref(&message),
            "not drawn yet"
        );
    }
}

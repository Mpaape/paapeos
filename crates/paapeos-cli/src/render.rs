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
use paapeos_core::apps::{is_app_action, FIELD_PREFIX};
use paapeos_core::model::{Health, Module, WorkloadKind, WorkloadRef};
use paapeos_core::pool::{MachineId, TaskId};
use paapeos_core::presentation::chart::{height, scale};
use paapeos_core::presentation::ui::{
    Block, Card, CardStyle, Cell, ChartStyle, Command, Field, FieldKind, PlaceLink, Screen, Series,
    Target, Tone,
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
    /// A span.
    #[must_use]
    pub fn new(text: impl Into<String>, role: Role) -> Span {
        Span {
            text: text.into(),
            role,
        }
    }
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
            | Target::StudyReview { .. }
            | Target::GameLibrary { .. }
            | Target::Converter { .. }
            | Target::GameSend { .. }
            | Target::GamePlay { .. }
            | Target::MediaHome
            | Target::MediaLibrary { .. }
            | Target::MediaTitle { .. }
            | Target::Notifications
            | Target::MediaRequests
            | Target::MediaAsk { .. }
            | Target::MediaWanted { .. }
            | Target::Programs
            | Target::AppScreen { .. }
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

/// A bar such as `███░░░░░░░  30%`, from 0 to 100; `None` draws `–`.
#[must_use]
pub fn meter(percent: Option<f64>) -> (String, Role) {
    let Some(percent) = percent.filter(|p| p.is_finite()) else {
        return ("–".to_string(), Role::Muted);
    };
    let percent = percent.clamp(0.0, 100.0);
    // Rounded to whole tenths of the bar; the value is between 0 and 10.
    #[allow(clippy::cast_possible_truncation, clippy::cast_sign_loss)]
    let filled = ((percent / 100.0) * BAR as f64).round() as usize;
    let role = if percent >= 90.0 {
        Role::Bad
    } else if percent >= 75.0 {
        Role::Warn
    } else {
        Role::Good
    };
    let bar = format!(
        "{}{} {:>3.0}%",
        "█".repeat(filled),
        "░".repeat(BAR - filled),
        percent
    );
    (bar, role)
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
        Cell::Meter { percent, .. } => {
            let (bar, role) = meter(Some(*percent));
            one(bar, role)
        }
        Cell::Tags { tags } => one(
            tags.iter().map(|t| clean(t)).collect::<Vec<_>>().join(", "),
            Role::Muted,
        ),
        Cell::Warning { text } => one(format!("▲ {}", clean(text)), Role::Warn),
        Cell::Trend { points, .. } => one(spark(points), Role::Muted),
        Cell::Command { label, command } => {
            let action = match command {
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
            };
            let mark = if matches!(action, Some(LineAction::Call { .. })) {
                "▶"
            } else {
                "↻"
            };
            (
                vec![Span::new(format!("{mark} {}", clean(label)), Role::Accent)],
                action,
            )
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
    if card.url.is_none() {
        title.action = match &card.target {
            Some(target) if opens(target) => Some(LineAction::Place(target.clone())),
            _ => card.module.map(LineAction::Open),
        };
    }
    out.push(title);
    if let Some(subtitle) = &card.subtitle {
        out.push(Line::of(format!("  {}", clean(subtitle)), Role::Plain));
    }
    for line in &card.lines {
        out.push(Line::of(format!("  {}", clean(line)), Role::Plain));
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
        let (bar, role) = meter(m.percent);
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
        out.push(Line::of(
            format!("  ↗ {}: {}", clean(&action.label), clean(&action.url)),
            Role::Accent,
        ));
    }
}

/// The most characters of a chart's line.
const CHART_MAX: usize = 60;
/// The widest terminal a chart uses all of. In a wider one the full-screen
/// interface has its sidebar beside the panel, which would cut the newest
/// values.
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

/// A chart in a terminal `columns` wide: its numbers in words, then a line
/// for each series, all on one scale.
fn chart(
    title: &str,
    note: Option<&str>,
    style: ChartStyle,
    series: &[Series],
    summary: &str,
    columns: usize,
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
    for (label, one) in labels.iter().zip(series) {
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
                    for line in code.lines() {
                        out.push(Line::of(format!("    {}", clean(line)), Role::Code));
                    }
                }
            }
            Block::Chart {
                title,
                note,
                style,
                series,
                summary,
                ..
            } => chart(
                title,
                note.as_deref(),
                *style,
                series,
                summary,
                columns,
                &mut out,
            ),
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
                },
                Series {
                    label: "Up".into(),
                    points: vec![Some(5.0); 96],
                },
            ],
            summary: "Down: Now 5 Mbit/s. Up: Now 5 Mbit/s.".into(),
            axis: None,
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
            }],
            summary: "Now 5.".into(),
            axis: None,
        };
        let panel = crate::tui::view::WIDE_WIDTH - crate::tui::view::SIDEBAR_WIDTH - 4;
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
            }],
            summary: "Now 5.".into(),
            axis: None,
        };
        assert_eq!(
            Paint { color: false }.lines(&blocks_in(&[few], 80)),
            "A note\nNow 5.\n    ▁█ ▅\n"
        );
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
    fn meters_are_clamped_and_coloured_by_level() {
        assert_eq!(meter(Some(150.0)).0, "██████████ 100%");
        assert_eq!(meter(Some(80.0)).1, Role::Warn);
        assert_eq!(meter(None).0, "–");
        assert_eq!(meter(Some(f64::NAN)).0, "–");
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

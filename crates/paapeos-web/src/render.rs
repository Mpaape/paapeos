//! The generic renderer: draws a `Screen`, the blocks the kernel built,
//! already translated. It names no module and no service, so a new service,
//! adapter or module needs no change here.

use crate::figure_view::figured;
use crate::icons::icon;
use crate::routes::target_path;
use crate::views::{
    asked, hue_class, layout, meter, page_head_icon, sparkline, still, usage_bar, Ctx,
};
use axum::extract::Query;
use axum::http::Uri;
use maud::{html, Html};
use paapeos_core::apps::exact::{Decimal, PLACES_MAX};
use paapeos_core::model::{time, Health, Module};
use paapeos_core::presentation::chart::{height, scale, with_unit};
use paapeos_core::presentation::days::{day_names, state_key, weeks, SHORT_DAYS};
use paapeos_core::presentation::format::{timer, timestamp};
use paapeos_core::presentation::i18n::Lang;
use paapeos_core::presentation::icons::mark_key;
use paapeos_core::presentation::ui::{
    Axis, Block, Card, CardCommand, CardStyle, Cell, ChartStyle, Choice, Command, DaySeries,
    DayState, Field, FieldKind, FileKind, LogLine, Mark, Picture, ReadingPiece, ReadingSentence,
    Screen, Series, Stream, Target, Tone,
};

/// The currencies that have a sign in the reader's language; any other shows
/// its code (ADR 87).
pub(crate) const CURRENCIES: [&str; 3] = ["BRL", "EUR", "USD"];

/// Where every command and form of a screen is posted, but a restart.
pub(crate) const COMMAND_PATH: &str = "/actions/command";

fn status_pill(health: Health, label: &str) -> Html {
    html! {
        span class=(format!("pill {}", health.slug())) { (label) }
    }
}

/// What the confirmation of a command says, and how its buttons look.
struct Confirm<'a> {
    question: String,
    hint: &'a str,
    yes: &'a str,
    icon: &'static str,
    danger: bool,
}

impl Confirm<'_> {
    fn yes_class(&self) -> &'static str {
        if self.danger {
            "button danger"
        } else {
            "button primary"
        }
    }
}

/// The confirmation of a command posted to [`COMMAND_PATH`]; `None` for a
/// command that is not a button (a form's) or that this build does not
/// know. `label` is the button's, and `subject` names the row it is on.
fn confirmation<'a>(
    cx: &'a Ctx,
    label: &'a str,
    subject: Option<&str>,
    command: &Command,
) -> Option<Confirm<'a>> {
    let task_question = |key: &str, task: String| cx.t(key).replace("{task}", &task);
    let confirm = match command {
        Command::CancelTask { task } => Confirm {
            question: task_question("action.confirm_cancel_task", task.to_string()),
            hint: cx.t("action.confirm_cancel_task_hint"),
            yes: cx.t("action.confirm_cancel_task_yes"),
            icon: "stop",
            danger: true,
        },
        Command::RetryTask { task } => Confirm {
            question: task_question("action.confirm_retry_task", task.to_string()),
            hint: cx.t("action.confirm_retry_task_hint"),
            yes: cx.t("action.confirm_retry_task_yes"),
            icon: "play",
            danger: true,
        },
        Command::DrainMachine { machine, drain } => {
            let target = subject.map_or_else(|| format!("#{machine}"), str::to_string);
            let key = if *drain {
                "action.confirm_drain"
            } else {
                "action.confirm_resume"
            };
            Confirm {
                question: cx.t(key).replace("{target}", &target),
                hint: cx.t(if *drain {
                    "action.confirm_drain_hint"
                } else {
                    "action.confirm_resume_hint"
                }),
                yes: cx.t(if *drain {
                    "action.confirm_drain_yes"
                } else {
                    "action.confirm_resume_yes"
                }),
                icon: if *drain { "pause" } else { "play" },
                danger: *drain,
            }
        }
        Command::Network { act } => {
            use paapeos_core::network::NetworkAction;
            let question = match act {
                NetworkAction::PauseFiltering { source, minutes } => cx
                    .t("network.ask_pause")
                    .replace("{source}", subject.unwrap_or(source))
                    .replace("{minutes}", &minutes.to_string()),
                NetworkAction::ResumeFiltering { source } => cx
                    .t("network.ask_resume")
                    .replace("{source}", subject.unwrap_or(source)),
                NetworkAction::RemoveRecord { name, answer, .. } => cx
                    .t("network.ask_remove_record")
                    .replace("{name}", name)
                    .replace("{answer}", answer),
                NetworkAction::UnlistName { name, .. } => {
                    cx.t("network.ask_unlist").replace("{name}", name)
                }
                NetworkAction::RevokePeer { peer, .. } => cx
                    .t("network.ask_revoke")
                    .replace("{name}", subject.unwrap_or(peer)),
                other => cx
                    .t("network.ask_other")
                    .replace("{source}", other.source()),
            };
            let pause = matches!(act, NetworkAction::PauseFiltering { .. });
            Confirm {
                question,
                hint: cx.t("network.confirm_hint"),
                yes: cx.t("network.confirm_yes"),
                icon: if pause { "pause" } else { "play" },
                danger: !matches!(act, NetworkAction::ResumeFiltering { .. }),
            }
        }
        // Only what ends something warns; the rest is just asked.
        Command::Call {
            confirm: Some(question),
            danger,
            ..
        } => Confirm {
            question: question.clone(),
            hint: if *danger {
                cx.t("action.confirm_call_hint")
            } else {
                ""
            },
            yes: if *danger {
                cx.t("action.confirm_call_yes")
            } else {
                label
            },
            icon: "play",
            danger: *danger,
        },
        _ => return None,
    };
    Some(confirm)
}

/// The round mark of a row that is a button: an empty ring for to do, a ring
/// with a check for done.
fn row_mark_shape(mark: Mark) -> Html {
    let done = matches!(mark, Mark::Done);
    let class = if done {
        "row-mark-shape done"
    } else {
        "row-mark-shape todo"
    };
    let check = match mark {
        Mark::Done => html! { span class="row-mark-check" {} },
        _ => html! {},
    };
    html! { span class=(class) aria-hidden="true" { (check) } }
}

/// A command as a button that opens a confirmation, and a form inside it
/// that posts to its route with the session's CSRF token. No script: the
/// confirmation is a `<details>` element. Without a session (a token-only
/// client) there is nothing to draw; a command this build does not know is
/// its label, without a button.
fn command(cx: &Ctx, label: &str, subject: Option<&str>, command: &Command) -> Html {
    command_with(cx, label, subject, command, None)
}

/// As [`command`], with the round mark of a row as its trigger when `mark`
/// is `Some`. The mark button's accessible name is the command's label.
fn command_with(
    cx: &Ctx,
    label: &str,
    subject: Option<&str>,
    command: &Command,
    mark: Option<Mark>,
) -> Html {
    let trigger_class = if mark.is_some() {
        "row-mark-button"
    } else {
        "button small"
    };
    let content = |icon_name: Option<&str>| match mark {
        Some(mark) => row_mark_shape(mark),
        None => match icon_name {
            Some(name) => html! { (icon(name)) span { (label) } },
            None => html! { (label) },
        },
    };
    let accessible = match (mark, subject) {
        (Some(_), _) => Some(label.to_string()),
        (None, Some(subject)) => Some(format!("{label} {subject}")),
        (None, None) => None,
    };
    if let Command::Open { target } = command {
        return match target_path(target) {
            Some(path) => html! {
                a class=(trigger_class) href=(path) aria-label=[mark.map(|_| label.to_string())] {
                    (content(None))
                }
            },
            None => html! { (label) },
        };
    }
    let Some(csrf) = cx.csrf() else {
        return html! { "–" };
    };
    match command {
        Command::RestartWorkload { kind, .. } => {
            let Some((_, workload)) = command.restart_target() else {
                return html! { "–" };
            };
            let (source, scope, name) = (&workload.source, &workload.scope, &workload.name);
            let target = format!("{scope}/{name}");
            let question = cx.t("action.confirm").replace("{target}", &target);
            let class = if mark.is_some() {
                "row-mark-button"
            } else {
                "button danger small"
            };
            let risk = if mark.is_some() {
                Some(label.to_string())
            } else {
                Some(format!("{label} {target}"))
            };
            html! {
                details class="confirm" {
                    summary class=(class) aria-label=[risk] {
                        (content(Some("restart")))
                    }
                    div class="confirm-pop" role="group" aria-label=(question) {
                        p class="confirm-title" { (question) }
                        p class="hint" { (cx.t("action.confirm_hint")) }
                        form method="post" action="/actions/restart" {
                            input type="hidden" name="csrf" value=(csrf);
                            input type="hidden" name="kind" value=(kind.as_str());
                            input type="hidden" name="source" value=(source);
                            input type="hidden" name="scope" value=(scope);
                            input type="hidden" name="name" value=(name);
                            button type="submit" class="button danger" { (cx.t("action.confirm_yes")) }
                        }
                    }
                }
            }
        }
        // A call of the catalog with no question: the button sends it.
        Command::Call { confirm: None, .. } => {
            let Ok(json) = serde_json::to_string(command) else {
                return html! { (label) };
            };
            html! {
                form method="post" action=(COMMAND_PATH) class="inline" {
                    input type="hidden" name="csrf" value=(csrf);
                    input type="hidden" name="command" value=(json);
                    (back(command))
                    button type="submit" class=(trigger_class) aria-label=[accessible] {
                        (content(None))
                    }
                }
            }
        }
        _ => {
            let (Some(confirm), Ok(json)) = (
                confirmation(cx, label, subject, command),
                serde_json::to_string(command),
            ) else {
                return html! { (label) };
            };
            let class = if mark.is_some() {
                "row-mark-button"
            } else if confirm.danger {
                "button danger small"
            } else {
                "button small"
            };
            html! {
                details class="confirm" {
                    summary class=(class) aria-label=[accessible] {
                        (content(Some(confirm.icon)))
                    }
                    div class="confirm-pop" role="group" aria-label=(confirm.question) {
                        p class="confirm-title" { (confirm.question) }
                        @if !confirm.hint.is_empty() { p class="hint" { (confirm.hint) } }
                        form method="post" action=(COMMAND_PATH) {
                            input type="hidden" name="csrf" value=(csrf);
                            input type="hidden" name="command" value=(json);
                            (back(command))
                            button type="submit" class=(confirm.yes_class()) { (confirm.yes) }
                        }
                    }
                }
            }
        }
    }
}

/// Where a call that names no place comes back to: the page its form is
/// on.
fn back(command: &Command) -> Html {
    // With every private picture covered again.
    let path = page_showing(None);
    html! {
        @if matches!(command, Command::Call { then: None, .. }) && !path.is_empty() {
            input type="hidden" name="_back" value=(path);
        }
    }
}

/// The text of a cell that names its row, for the commands on the row.
fn cell_text(cell: &Cell) -> Option<&str> {
    match cell {
        Cell::Text { text }
        | Cell::Code { text }
        | Cell::Link { text, .. }
        | Cell::Open { text, .. } => Some(text.as_str()),
        _ => None,
    }
}

/// A cell; `subject` is the text of the cell that names its row.
fn cell(cx: &Ctx, cell: &Cell, subject: Option<&str>) -> Html {
    match cell {
        Cell::Text { text } => html! { (text) },
        Cell::Code { text } => html! { code { (text) } },
        Cell::Link { text, url } => html! {
            a href=(url) rel="noopener noreferrer" { (text) }
        },
        Cell::Status { health, label } => status_pill(*health, label),
        Cell::Meter { percent, limit, .. } => usage_bar(cx, Some(*percent), *limit),
        Cell::Tags { tags } => html! {
            span class="tags" {
                @for tag in tags { span class="tag" { (tag) } }
            }
        },
        Cell::Warning { text } => html! { span class="missing" { (icon("alert")) (text) } },
        Cell::Command {
            label,
            command: wanted,
        } => command(cx, label, subject, wanted),
        Cell::Open { text, target } => match target_path(target) {
            Some(path) => html! { a href=(path) { (text) } },
            None => html! { (text) },
        },
        Cell::Trend { points, label } => sparkline(points, label),
        // An empty cell, or a kind of cell this front end does not know yet.
        _ => html! { span class="nil" { "–" } },
    }
}

fn cell_class(cell: &Cell, numeric: bool, state: bool) -> Option<&'static str> {
    if state {
        return Some("st");
    }
    match cell {
        Cell::Meter { .. } => Some("wide"),
        Cell::Command { .. } => Some("act"),
        _ if numeric => Some("num"),
        _ => None,
    }
}

/// Where a card leads: its own address, or the place inside paapeOS it
/// names, or the page of its module.
fn href(card: &Card) -> Option<String> {
    card.url
        .clone()
        .or_else(|| card.target.as_ref().and_then(target_path))
        .or_else(|| {
            card.module
                .map(|module| crate::routes::page_path(module).to_string())
        })
}

/// The title of a card, linked where the card leads.
fn card_title(card: &Card) -> Html {
    let lead = href(card);
    html! {
        @match lead {
            Some(url) => { a href=(url) rel="noopener noreferrer" { (card.title) } },
            None => { (card.title) },
        }
    }
}

/// The picture of a card, with its words when it is one of an app's. A private
/// one is no image of the card: [`covered`] draws it.
fn art(card: &Card, class: &str) -> Html {
    let alt = card
        .picture
        .as_ref()
        .map_or("", |picture| picture.alt.as_str());
    html! {
        @if let Some(image) = card.own_image() {
            img class=(class) src=(image) alt=(alt) loading="lazy" decoding="async";
        }
    }
}

/// The page being drawn with the private picture `id` ([`picture_name`])
/// uncovered, or with none.
fn page_showing(id: Option<&str>) -> String {
    let asked = asked().path;
    let (path, query) = asked.split_once('?').unwrap_or((&asked, ""));
    let mut query: Vec<String> = query
        .split('&')
        .filter(|pair| !pair.is_empty() && !pair.starts_with("shown="))
        .map(str::to_string)
        .collect();
    // Its name has only characters an address takes as they are.
    query.extend(id.map(|id| format!("shown={id}")));
    let query = query.join("&");
    if query.is_empty() {
        path.to_string()
    } else {
        format!("{path}?{query}")
    }
}

/// What the picture at `path` is called in the address of a page: its app and
/// its id, `goals.scan-1`, for two apps of one page may each have a `scan-1`.
fn picture_name(path: &str) -> Option<String> {
    let mut steps = path.rsplit('/');
    let (id, _, app) = (steps.next()?, steps.next()?, steps.next()?);
    Some(format!("{app}.{id}"))
}

/// Whether the address of the page being drawn uncovers the picture `id`.
fn is_shown(id: &str) -> bool {
    let asked = asked().path;
    asked.split_once('?').is_some_and(|(_, query)| {
        query
            .split('&')
            .any(|pair| pair.strip_prefix("shown=") == Some(id))
    })
}

/// The private picture of a card: a cover that says what it is, and a link to
/// this page with that one drawn (ADR 87). Until then nothing of it is asked.
fn covered(cx: &Ctx, card: &Card) -> Html {
    let private = |picture: &&Picture| picture.private;
    let Some(picture) = card.picture.as_ref().filter(private) else {
        return html! {};
    };
    let drawn = Card {
        image: picture.path.clone(),
        ..Card::default()
    };
    let Some((path, id)) = drawn
        .own_image()
        .and_then(|path| Some((path, picture_name(path)?)))
    else {
        return html! {};
    };
    html! {
        @if is_shown(&id) {
            div class="covered" {
                img class="card-art" src=(path) alt=(picture.alt) decoding="async";
                a class="button" href=(page_showing(None)) { (cx.t("picture.cover")) }
            }
        } @else {
            a class="cover" href=(page_showing(Some(&id)))
                aria-label=(cx.t("picture.covered").replace("{alt}", &picture.alt)) {
                (icon("covered"))
                span { (cx.t("picture.show")) }
            }
        }
    }
}

fn poster(card: &Card) -> Html {
    // An app keeps its logo, the same one the shell draws, instead of letters.
    let icon = card.own_image().is_none().then(|| {
        let icon = crate::shell::icons::for_name(&card.title);
        crate::shell::icons::tile_of(&icon, &card.title)
    });
    let inner = html! {
        @if let Some(icon) = icon { (icon) }
        (art(card, "poster-art"))
        @if let Some(eyebrow) = &card.eyebrow { span class="poster-kind" { (eyebrow) } }
        span class="poster-name" { (card.title) }
        @if let Some(subtitle) = &card.subtitle { span class="poster-host" { (subtitle) } }
        @if let Some(status) = &card.status { (status_pill(status.health, &status.label)) }
        @for line in &card.lines { span class="poster-line" { (line) } }
        @if !card.meters.is_empty() {
            div class="poster-meters" {
                @for item in &card.meters {
                    (crate::views::progress(&item.label, item.percent))
                }
            }
        }
    };
    let art = if card.own_image().is_some() {
        " has-art"
    } else {
        ""
    };
    let class = format!("poster {}{art}", hue_class(&card.title));
    html! {
        @match &href(card) {
            Some(url) => { a class=(class) href=(url) rel="noopener noreferrer" { (inner) } },
            None => { div class=(class) { (inner) } },
        }
    }
}

fn panel(cx: &Ctx, card: &Card) -> Html {
    panel_with(cx, card, false, |item| {
        meter(cx, &item.label, item.percent, item.limit)
    })
}

/// A row (ADR 87): its mark by name before its title, and its value at the
/// end. The icon is a drawing of the shell's: here it is not said.
fn row(cx: &Ctx, card: &Card) -> Html {
    panel_with(cx, card, true, |item| {
        crate::views::progress(&item.label, item.percent)
    })
}

/// A title that is watched (ADR 64): a panel whose bars say how far it was,
/// which is never too full.
fn watched(cx: &Ctx, card: &Card) -> Html {
    panel_with(cx, card, false, |item| {
        crate::views::progress(&item.label, item.percent)
    })
}

fn panel_with(
    cx: &Ctx,
    card: &Card,
    is_row: bool,
    bar: impl Fn(&paapeos_core::presentation::ui::Meter) -> Html,
) -> Html {
    let round = is_row
        && matches!(card.mark, Some(Mark::Todo | Mark::Done))
        && card
            .command
            .as_ref()
            .is_some_and(|asked| !matches!(asked.command, Command::Unknown));
    let mark = card.mark.filter(|_| is_row).and_then(mark_key);
    let value = card.value.as_ref().filter(|_| is_row);
    html! {
        article class="card" {
            (art(card, "card-art"))
            (covered(cx, card))
            header class="card-head" {
                @if round {
                    div class="card-row-title" {
                        @if let (Some(mark), Some(asked)) = (card.mark, card.command.as_ref()) {
                            (command_with(cx, &asked.label, Some(&card.title), &asked.command, Some(mark)))
                        }
                        h3 { (card_title(card)) }
                    }
                } @else {
                    h3 {
                        @if let Some(mark) = mark {
                            span class="row-mark" { (cx.t(mark)) } " "
                        }
                        (card_title(card))
                    }
                }
                @if let Some(value) = value { span class="row-value" { (value) } }
                @if let Some(status) = &card.status { (status_pill(status.health, &status.label)) }
            }
            @if let Some(eyebrow) = &card.eyebrow { p class="card-kind" { (eyebrow) } }
            @if let Some(subtitle) = &card.subtitle { p { (subtitle) } }
            @for line in &card.lines { p { (line) } }
            (since(card, "card-since"))
            @if !card.meters.is_empty() {
                div class="meters" {
                    @for item in &card.meters { (bar(item)) }
                }
            }
            @if let Some(footer) = &card.footer { p class="card-foot" { (footer) } }
            @if let Some(action) = &card.action {
                p { a class="button small" href=(action.url) rel="noopener noreferrer" { (action.label) } }
            }
            (asked_of(cx, card, !round))
        }
    }
}

/// Since when it is so: the page's script writes the moment in the reader's
/// time zone.
fn since(card: &Card, class: &str) -> Html {
    html! {
        @if let Some(since) = &card.since {
            time class=(class) datetime=(since.at) data-utc=(timestamp(&since.at)) { (since.text) }
        }
    }
}

/// The commands of a card, the first one first. `command` is left out when
/// the row's round mark is already its button.
fn asked_of(cx: &Ctx, card: &Card, with_command: bool) -> Html {
    let mut commands = card
        .command
        .iter()
        .filter(|_| with_command)
        .chain(&card.more);
    let Some(first) = commands.next() else {
        return html! {};
    };
    let rest: Vec<&CardCommand> = commands.collect();
    let ask = |asked: &CardCommand| command(cx, &asked.label, Some(&card.title), &asked.command);
    let first = html! { div class="card-act" { (ask(first)) } };
    if rest.is_empty() {
        return first;
    }
    let more = cx.t("shell.more_options");
    html! {
        (first)
        details class="more-acts" {
            summary class="button small" aria-label=(more) title=(more) { (icon("more")) }
            div class="confirm-pop" role="group" aria-label=(more) {
                @for asked in &rest {
                    div class="card-act" { (ask(asked)) }
                }
            }
        }
    }
}

/// Something that needs a person: it leads where it is looked at, and under
/// it stand its buttons, which are no part of the link.
fn alert(cx: &Ctx, card: &Card) -> Html {
    if card.command.is_none() && card.more.is_empty() {
        return alert_card(cx, card);
    }
    html! {
        div class="with-acts" { (alert_card(cx, card)) div class="acts" { (asked_of(cx, card, true)) } }
    }
}

fn alert_card(cx: &Ctx, card: &Card) -> Html {
    let class = match &card.status {
        Some(status) if card.eyebrow.as_deref() == Some(cx.t("attention.cause")) => {
            format!("card attention {} cause", status.health.slug())
        }
        Some(status) => format!("card attention {}", status.health.slug()),
        None => "card attention".to_string(),
    };
    let inner = html! {
        span class="attention-icon" { (icon("alert")) }
        span class="attention-body" {
            @if let Some(eyebrow) = &card.eyebrow { span class="attention-kind" { (eyebrow) } }
            strong { (card.title) }
            @if let Some(subtitle) = &card.subtitle { span class="attention-detail" { (subtitle) } }
            @for line in &card.lines { span class="attention-detail" { (line) } }
            (since(card, "attention-detail"))
        }
    };
    html! {
        @match &href(card) {
            Some(url) => { a class=(class) href=(url) { (inner) } },
            None => { article class=(class) { (inner) } },
        }
    }
}

fn heading(title: &str) -> Html {
    html! {
        @if !title.is_empty() { h2 { (title) } }
    }
}

/// Something to copy: the text, and a button that copies it. The button is
/// hidden until the page's script finds a clipboard it may write to
/// (ADR 11); without it the text is still there to select.
pub(crate) fn copyable(cx: &Ctx, text: &str) -> Html {
    html! {
        div class="code-box" {
            pre { code { (text) } }
            button type="button" class="chip copy" data-copy data-done=(cx.t("copy.done")) hidden {
                (icon("copy")) span aria-live="polite" { (cx.t("copy.label")) }
            }
        }
    }
}

fn notice(
    cx: &Ctx,
    title: &str,
    tone: Tone,
    text: &str,
    detail: Option<&String>,
    code: Option<&String>,
) -> Html {
    let (class, symbol) = match tone {
        Tone::Failed => ("state failed", "alert"),
        Tone::Good => ("state good", "check"),
        Tone::NotConfigured => ("state unset", "plug"),
        _ => ("state empty", "inbox"),
    };
    let strong = matches!(tone, Tone::NotConfigured | Tone::Failed);
    html! {
        section class="shelf" {
            (heading(title))
            div class=(class) role=[(tone == Tone::Failed).then_some("alert")] {
                span class="state-icon" { (icon(symbol)) }
                div class="state-body" {
                    p class=[strong.then_some("state-title")] { (text) }
                    @if let Some(detail) = detail { p { (detail) } }
                    @if let Some(code) = code {
                        @if tone == Tone::Failed {
                            details class="fold" {
                                summary { (cx.t("failure.do.details")) }
                                (copyable(cx, code))
                            }
                        } @else {
                            (copyable(cx, code))
                        }
                    }
                }
            }
        }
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

pub(crate) fn block(cx: &Ctx, block: &Block) -> Html {
    match block {
        Block::Hero {
            eyebrow,
            headline,
            health,
            facts,
        } => html! {
            header class=(format!("hero {}", health.slug())) {
                p class="eyebrow" { (eyebrow) }
                h1 { (headline) }
                @if !facts.is_empty() {
                    ul class="facts" {
                        @for fact in facts { li { strong { (fact.value) } " " span { (fact.label) } } }
                    }
                }
            }
        },
        Block::Table {
            title,
            note,
            columns,
            rows,
        } => {
            let choices = !rows.is_empty()
                && rows.iter().all(|row| {
                    !row.is_empty() && row.iter().all(|cell| matches!(cell, Cell::Command { .. }))
                });
            let state = columns.iter().enumerate().find_map(|(at, _)| {
                rows.iter()
                    .any(|row| matches!(row.get(at), Some(Cell::Status { .. })))
                    .then_some(at)
            });
            let drawn = html! {
                @if let Some(note) = note { p class="note" { (note) } }
                div class="table-wrap" {
                    table class=(if choices {
                        "stack choices"
                    } else if state.is_some() {
                        "stack state"
                    } else {
                        "stack"
                    }) {
                        thead { tr {
                            @for column in columns {
                                th scope="col" class=[column.numeric.then_some("num")] { (column.label) }
                            }
                        } }
                        tbody {
                            @for row in rows {
                                tr {
                                    @for (index, item) in row.iter().enumerate() {
                                        @let label = columns.get(index).map(|column| column.label.as_str());
                                        @let subject = row.first().and_then(cell_text);
                                        @if index == 0 {
                                            th scope="row" { (cell(cx, item, None)) }
                                        } @else {
                                            td class=[cell_class(item, columns.get(index).is_some_and(|column| column.numeric), state == Some(index))]
                                                data-label=[label] { (cell(cx, item, subject)) }
                                        }
                                    }
                                }
                            }
                        }
                    }
                }
            };
            if title == cx.t("networking.show_internal") {
                html! {
                    details class="fold" {
                        summary { (title) }
                        (drawn)
                    }
                }
            } else {
                html! {
                    section class="shelf" {
                        (heading(title))
                        (drawn)
                    }
                }
            }
        }
        Block::Cards {
            title,
            style,
            cards,
        } => html! {
            section class="shelf" {
                (heading(title))
                div class=(match style {
                    CardStyle::Poster => "posters",
                    CardStyle::Alert => "alerts",
                    CardStyle::Feature => "feature",
                    CardStyle::Shelf => "posters slide",
                    CardStyle::Still => "grid slide",
                    CardStyle::Row | CardStyle::News => "grid rows",
                    _ => "grid",
                }) {
                    @for item in cards {
                        @match style {
                            CardStyle::Poster | CardStyle::Shelf => { (poster(item)) (covered(cx, item)) },
                            CardStyle::Panel => { (panel(cx, item)) },
                            CardStyle::Alert => { (alert(cx, item)) },
                            CardStyle::Row => { (row(cx, item)) },
                            CardStyle::Feature | CardStyle::Still | CardStyle::News => {
                                (watched(cx, item))
                            },
                            _ => { (panel(cx, item)) },
                        }
                    }
                }
            }
        },
        Block::Notice {
            title,
            tone,
            text,
            detail,
            code,
        } => notice(cx, title, *tone, text, detail.as_ref(), code.as_ref()),
        Block::Form {
            title,
            note,
            command,
            fields,
            submit,
            error,
        } => form(
            cx,
            title,
            note.as_deref(),
            command,
            fields,
            submit,
            error.as_deref(),
        ),
        Block::Log { title, note, lines } => log(title, note.as_deref(), lines),
        Block::Secret {
            title,
            note,
            text,
            qr,
        } => {
            let code = if *qr {
                crate::qr::svg(text, title)
            } else {
                None
            };
            html! {
                section class="shelf" {
                    (heading(title))
                    p class="note" { (note) }
                    @if let Some(code) = code { div class="qr-link" { (Html::from_already_escaped(code)) } }
                    (copyable(cx, text))
                }
            }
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
            ..
        } => html! {
            section class="shelf" {
                (heading(title))
                @if let Some(note) = note { p class="note" { (note) } }
                // Never a picture without its numbers in words.
                @if !summary.is_empty() {
                    (plot(cx.lang, unit, *style, (*start, *step), axis.as_ref(), series, summary))
                    p class="note" { (summary) }
                }
            }
        },
        Block::Days {
            title,
            note,
            first,
            series,
            summary,
        } => html! {
            section class="shelf" {
                (heading(title))
                @if let Some(note) = note { p class="note" { (note) } }
                (days(cx, first, series))
                p class="note" { (summary) }
            }
        },
        Block::Countdown {
            title,
            ends_at,
            seconds,
            action,
        } => {
            let (left, done) = countdown_left(ends_at, *seconds, time::now_unix());
            let ends = cx.t("countdown.ends").replace("{at}", &timestamp(ends_at));
            let done_words = cx.t("countdown.done");
            html! {
                section class="shelf countdown" data-ends-at=(ends_at)
                    data-seconds=(seconds.to_string()) data-done=(done_words) {
                    (heading(title))
                    p class="countdown-figures" { (timer(left)) }
                    p class="note" { time datetime=(ends_at) { (ends) } }
                    p class="countdown-done note" role="status" hidden[!done] {
                        @if done { (done_words) }
                    }
                    @if let Some(action) = action {
                        @let href = action.target.as_ref().and_then(target_path)
                            .or_else(|| (!action.url.is_empty()).then(|| action.url.clone()));
                        @if let Some(href) = href {
                            p { a class="button small" href=(href) rel="noopener noreferrer" { (action.label) } }
                        } @else {
                            p { span class="button small" { (action.label) } }
                        }
                    }
                }
            }
        }
        Block::Reading {
            title,
            language,
            sentences,
        } => html! {
            section class="shelf reading" {
                (heading(title))
                @for sentence in sentences {
                    @let label = reading_sentence_label(sentence);
                    p class="reading-sentence" lang=(language) aria-label=(label) {
                        @for piece in &sentence.pieces {
                            (reading_piece(piece))
                        }
                    }
                    @if let Some(sense) = sentence.sense.as_deref().filter(|sense| !sense.is_empty()) {
                        p class="reading-sense" { (sense) }
                    }
                }
            }
        },
        // A kind of block this front end does not know yet draws nothing.
        _ => html! {},
    }
}

/// The whole sentence in words, with each reading in parentheses, for a
/// screen reader and for a text-only answer.
fn reading_sentence_label(sentence: &ReadingSentence) -> String {
    let mut out = String::new();
    for piece in &sentence.pieces {
        out.push_str(&piece.in_text());
    }
    out
}

/// One piece of a sentence on the page: punctuation is plain text, a word
/// with a reading is a `<ruby>`, and a word that opens a place is a link
/// around it, marked when that place is the page being read.
fn reading_piece(piece: &ReadingPiece) -> Html {
    if piece.is_punctuation() {
        return html! { (piece.text) };
    }
    let reading = piece
        .reading
        .as_deref()
        .filter(|reading| !reading.is_empty());
    let word = match reading {
        Some(reading) => html! { ruby { (piece.text) rt { (reading) } } },
        None => html! { (piece.text) },
    };
    let Some(href) = piece.target.as_ref().and_then(target_path) else {
        return word;
    };
    let here = crate::views::asked().path == href;
    html! {
        a class="reading-word" href=(href) aria-current=[here.then_some("page")] {
            (word)
        }
    }
}

/// The size of a chart's drawing, in the units of its `viewBox`; the page
/// stretches it to its width.
const PLOT: (f64, f64) = (300.0, 100.0);

/// The path of a line series, whose times are `times` apart, broken where
/// nothing is known.
fn line_path(points: &[Option<f64>], times: usize, range: (f64, f64)) -> String {
    use std::fmt::Write as _;
    let (width, tall) = PLOT;
    let y = |value: f64| tall - height(value, range) * tall;
    #[allow(clippy::cast_precision_loss)]
    let times_f = times as f64;
    let mut out = String::new();
    let mut run = 0;
    for (at, point) in points.iter().enumerate() {
        #[allow(clippy::cast_precision_loss)]
        let at_f = at as f64;
        let Some(value) = point.filter(|value| value.is_finite()) else {
            run = 0;
            continue;
        };
        let x = if times > 1 {
            at_f * width / (times_f - 1.0)
        } else {
            width / 2.0
        };
        let letter = if run == 0 { 'M' } else { 'L' };
        let _ = write!(out, "{letter}{x:.2} {:.2}", y(value));
        // A value alone between two holes is a dot.
        let next = points.get(at + 1).copied().flatten();
        if run == 0 && !next.is_some_and(f64::is_finite) {
            out.push_str("h0");
        }
        run += 1;
    }
    out
}

/// Which side of zero a part of a bar chart holds.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum BarSide {
    /// Every bar, when values lie on one side of zero only.
    All,
    /// Bars at or above zero, in the part above the zero line.
    Up,
    /// Bars below zero, in the part below the zero line.
    Down,
}

/// The path of the bars of `index` of `count`, whose times are `times`
/// apart, on one side of zero; `base` is the height of that part's zero.
fn bar_path(
    points: &[Option<f64>],
    (index, count): (usize, usize),
    times: usize,
    range: (f64, f64),
    side: BarSide,
    base: f64,
) -> String {
    use std::fmt::Write as _;
    let (width, tall) = PLOT;
    let y = |value: f64| tall - height(value, range) * tall - base;
    // A chart has at most 360 points of 4 series.
    #[allow(clippy::cast_precision_loss)]
    let (index, count, times_f) = (index as f64, count as f64, times as f64);
    let slot = width / times_f.max(1.0);
    let zero = y(0.0);
    let mut out = String::new();
    for (at, point) in points.iter().enumerate() {
        #[allow(clippy::cast_precision_loss)]
        let at_f = at as f64;
        let Some(value) = point.filter(|value| value.is_finite()) else {
            continue;
        };
        let keep = match side {
            BarSide::All => true,
            BarSide::Up => value >= 0.0,
            BarSide::Down => value < 0.0,
        };
        if !keep {
            continue;
        }
        let bar = slot * 0.8 / count;
        let x = slot * (at_f + 0.1) + bar * index;
        let top = y(value);
        let _ = write!(out, "M{x:.2} {zero:.2}V{top:.2}h{bar:.2}V{zero:.2}Z");
    }
    out
}

/// The drawing of a chart, all series on one scale, with the values at its
/// top and bottom and its first and last time as text. Nothing when no
/// value is known. No script and nothing from outside.
fn plot(
    lang: Lang,
    unit: &str,
    style: ChartStyle,
    (start, step): (u64, u32),
    axis: Option<&Axis>,
    series: &[Series],
    summary: &str,
) -> Html {
    let Some(range) = scale(series, style) else {
        return html! {};
    };
    let times = series.iter().map(|s| s.points.len()).max().unwrap_or(0);
    let time_of = |at: usize| {
        let seconds = (at as u64).saturating_mul(u64::from(step));
        timestamp(&time::rfc3339(start.saturating_add(seconds)))
    };
    let bars = style == ChartStyle::Bars;
    let mixed = bars && range.0 < 0.0 && range.1 > 0.0;
    let down_only = bars && range.1 <= 0.0 && range.0 < 0.0;
    // Where zero is, and the height of each part of the drawing, in its
    // units: a slice above zero and one below meet at the zero line.
    let zero = PLOT.1 - height(0.0, range) * PLOT.1;
    let below = PLOT.1 - zero;
    let zero_label = with_unit(lang, 0.0, unit);
    html! {
        figure class=(if bars { "chart bars" } else { "chart" }) {
            @if series.len() > 1 {
                ul class="chart-key" {
                    @for (index, one) in series.iter().enumerate() {
                        li class=(format!("ser{index}")) { span { (one.label) } }
                    }
                }
            }
            span { (with_unit(lang, range.1, unit)) }
            @if mixed {
                div class="plot-area mixed" {
                    svg class="plot bars"
                        viewBox=(format!("0 0 {} {zero:.2}", PLOT.0))
                        height=(format!("{:.2}%", zero / PLOT.1 * 100.0))
                        preserveAspectRatio="none" role="img" aria-label=(summary) {
                        @for (index, one) in series.iter().enumerate() {
                            path class=(format!("ser{index}"))
                                d=(bar_path(&one.points, (index, series.len()), times, range, BarSide::Up, 0.0)) {}
                        }
                    }
                    div class="plot-zero" { span { (zero_label) } }
                    svg class="plot bars down"
                        viewBox=(format!("0 0 {} {below:.2}", PLOT.0))
                        height=(format!("{:.2}%", below / PLOT.1 * 100.0))
                        preserveAspectRatio="none" aria-hidden="true" {
                        @for (index, one) in series.iter().enumerate() {
                            path class=(format!("ser{index}"))
                                d=(bar_path(&one.points, (index, series.len()), times, range, BarSide::Down, zero)) {}
                        }
                    }
                }
            } @else {
                div class=(if down_only { "plot-area down" } else { "plot-area" }) {
                    svg class=(if !bars {
                            "plot"
                        } else if down_only {
                            "plot bars down"
                        } else {
                            "plot bars"
                        })
                        viewBox=(format!("0 0 {} {}", PLOT.0, PLOT.1)) height="100%"
                        preserveAspectRatio="none" role="img" aria-label=(summary) {
                        @for (index, one) in series.iter().enumerate() {
                            path class=(format!("ser{index}"))
                                d=(if bars {
                                    bar_path(&one.points, (index, series.len()), times, range, BarSide::All, 0.0)
                                } else {
                                    line_path(&one.points, times, range)
                                }) {}
                        }
                    }
                }
            }
            span { (with_unit(lang, range.0, unit)) }
            @match axis {
                // Calendar periods, by name: each under its point when they
                // are all there.
                Some(axis) => {
                    div class=(match axis.labels.len() {
                        each if each == times && each > 7 => "chart-times each many",
                        each if each == times && each > 1 => "chart-times each",
                        _ => "chart-times",
                    }) {
                        @for name in &axis.labels { span { (name) } }
                    }
                },
                None => {
                    div class="chart-times" {
                        span { (time_of(0)) }
                        span { (time_of(times.saturating_sub(1))) }
                    }
                },
            }
        }
    }
}

/// A day of a board: a shape for the eye, and its word for a reader.
fn day(cx: &Ctx, state: DayState) -> Html {
    let key = state_key(state);
    let class = match key {
        "days.done" => "day done",
        "days.rest" => "day rest",
        _ => "day",
    };
    html! { span class=(class) { span class="sr-only" { (cx.t(key)) } } }
}

/// A board of days (ADR 87): the weeks of one series, Monday first, or a
/// line for each of several, under the short names of the days; then what
/// each shape is. Nothing when no day is in it.
fn days(cx: &Ctx, first: &str, series: &[DaySeries]) -> Html {
    let count = series.iter().map(|one| one.days.len()).max().unwrap_or(0);
    if count == 0 {
        return html! {};
    }
    let several = series.len() > 1;
    let mut names = day_names(first, count.min(7));
    names.resize(7, "");
    html! {
        table class="days" {
            thead {
                tr {
                    @if several {
                        td {}
                        @for name in &names { th scope="col" { @if !name.is_empty() { (cx.t(name)) } } }
                    } @else {
                        @for name in SHORT_DAYS { th scope="col" { (cx.t(name)) } }
                    }
                }
            }
            tbody {
                @if several {
                    @for one in series {
                        tr {
                            th scope="row" { (one.label) }
                            @for at in 0..7 {
                                td { @if let Some(state) = one.days.get(at) { (day(cx, *state)) } }
                            }
                        }
                    }
                } @else {
                    @for week in weeks(first, &series[0].days) {
                        tr {
                            @for state in week { td { @if let Some(state) = state { (day(cx, state)) } } }
                        }
                    }
                }
            }
        }
        ul class="days-key" aria-hidden="true" {
            @for state in [DayState::Done, DayState::Rest, DayState::Unsaid] {
                li { (day(cx, state)) (cx.t(state_key(state))) }
            }
        }
    }
}

/// Whether a choice is few and short enough to be drawn as buttons.
fn is_short(options: &[Choice]) -> bool {
    !options.is_empty()
        && options.len() <= 8
        && options
            .iter()
            .all(|option| option.label.chars().count() <= 24)
}

/// The most fields of a form that are shown only with some value of another:
/// the stylesheet has a rule for each.
const WHEN_MARKS: usize = 8;

/// The mark of `item` among the `fields` of its form, when it is shown only
/// while another of them, a choice, holds some value ([`Field::when`]). The
/// stylesheet hides what has a mark while no chosen option names it, without
/// a script; a browser that cannot shows every field, and the server drops
/// what was not asked for.
fn when_mark(fields: &[Field], item: &Field) -> Option<String> {
    let when = item.when.as_ref()?;
    let other = fields.iter().find(|other| other.name == when.field)?;
    if !matches!(other.kind, FieldKind::Choice { .. }) {
        return None;
    }
    let nth = fields
        .iter()
        .filter(|field| field.when.is_some())
        .position(|field| field.name == item.name)?;
    (nth < WHEN_MARKS).then(|| format!("w{nth}"))
}

/// The marks of the fields that the option `value` of `item` shows.
fn shows(fields: &[Field], item: &Field, value: &str) -> Option<String> {
    let marks: Vec<String> = fields
        .iter()
        .filter(|field| {
            let when = field.when.as_ref();
            when.is_some_and(|when| when.field == item.name && when.holds(value))
        })
        .filter_map(|field| when_mark(fields, field))
        .collect();
    (!marks.is_empty()).then(|| marks.join(" "))
}

/// A choice as buttons, one of them pressed at a time: real radio inputs, so
/// that the keyboard and a page without a script have them too. `fields` are
/// those of its form.
fn picks(
    fields: &[Field],
    item: &Field,
    options: &[Choice],
    focused: bool,
    described: Option<&str>,
) -> Html {
    let none = Choice::new("", "–");
    let skips = !item.required && !options.iter().any(|option| option.value.is_empty());
    let options: Vec<&Choice> = skips.then_some(&none).into_iter().chain(options).collect();
    let on = options.iter().position(|option| option.value == item.value);
    html! {
        div class="picks" {
            @for (at, option) in options.iter().enumerate() {
                label {
                    input type="radio" name=(item.name) value=(option.value)
                        checked[on == Some(at)] required[item.required]
                        autofocus[focused && at == on.unwrap_or(0)]
                        aria-invalid=[item.error.is_some().then_some("true")]
                        aria-describedby=[described]
                        data-shows=[shows(fields, item, &option.value)];
                    span { (option.label) }
                }
            }
        }
    }
}

/// What a device is told that a file may be: a help to choose, and no check.
fn accepted(kinds: &[FileKind]) -> String {
    let kinds: Vec<&str> = kinds
        .iter()
        .filter_map(|kind| match kind {
            FileKind::Image => Some("image/jpeg,image/png,image/webp"),
            FileKind::Pdf => Some("application/pdf"),
            FileKind::Text => Some("text/*,.txt,.csv,.tsv,.ofx,.md,.json"),
            _ => None,
        })
        .collect();
    kinds.join(",")
}

/// One field of a form: its label, its control, its hint and its error,
/// tied together for screen readers. The page opens with the focus on it
/// when `focused`, without a script. `fields` are those of its form.
fn field(cx: &Ctx, fields: &[Field], item: &Field, focused: bool) -> Html {
    let id = format!("field-{}", item.name);
    let hint_id = format!("{id}-hint");
    let error_id = format!("{id}-error");
    let described: Vec<&str> = [
        item.hint.as_ref().map(|_| hint_id.as_str()),
        item.error.as_ref().map(|_| error_id.as_str()),
    ]
    .into_iter()
    .flatten()
    .collect();
    let described = (!described.is_empty()).then(|| described.join(" "));
    let invalid = item.error.is_some().then_some("true");
    if let FieldKind::Choice { options } = &item.kind {
        if is_short(options) {
            return html! {
                fieldset class=(if item.error.is_some() { "field pick invalid" } else { "field pick" }) {
                    legend { (item.label) }
                    (picks(fields, item, options, focused, described.as_deref()))
                    @if let Some(hint) = &item.hint { p id=(hint_id) class="hint" { (hint) } }
                    @if let Some(error) = &item.error {
                        p id=(error_id) class="field-error" { (icon("alert")) span { (error) } }
                    }
                }
            };
        }
    }
    // An exact number, with what it is counted in beside it and in its name.
    // It is written with the reader's mark and read back with either.
    let exact = |sign: Option<&str>, before: bool, min: Option<&str>| {
        let unit_id = format!("{id}-unit");
        let named = sign.map(|_| format!("{id}-label {unit_id}"));
        // One that is no number is shown as it was typed.
        let value = match Decimal::read(&item.value, PLACES_MAX) {
            Some(number) => number.as_str().replace('.', cx.t("number.mark")),
            None => item.value.clone(),
        };
        let negative = min.is_some_and(|min| min.starts_with('-'));
        let input = html! {
            input id=(id) name=(item.name) type="text" value=(value) autocomplete="off"
                inputmode=(if negative { "text" } else { "decimal" }) required[item.required]
                autofocus[focused] aria-invalid=[invalid] aria-labelledby=[named]
                aria-describedby=[described.as_deref()];
        };
        let unit =
            html! { @if let Some(sign) = sign { span id=(unit_id) class="unit" { (sign) } } };
        html! {
            div class="exact" {
                @if before { (unit) (input) } @else { (input) (unit) }
            }
        }
    };
    let control = match &item.kind {
        FieldKind::Date { min, max } => html! {
            input id=(id) name=(item.name) type="date" min=[min.as_deref()] max=[max.as_deref()]
                value=(item.value) required[item.required]
                autofocus[focused] aria-invalid=[invalid] aria-describedby=[described.as_deref()];
        },
        FieldKind::Decimal { min, unit, .. } => exact(unit.as_deref(), false, min.as_deref()),
        FieldKind::Amount { currency, min, .. } => {
            let key = format!("currency.{currency}");
            let known = CURRENCIES.contains(&currency.as_str());
            exact(
                Some(if known { cx.t(&key) } else { currency }),
                true,
                min.as_deref(),
            )
        }
        // The file goes with the form; one that is there already, whose name
        // is the app's own, stays unless another is chosen.
        FieldKind::File { kinds, .. } => html! {
            @if !item.value.is_empty() {
                input type="hidden" name=(item.name) value=(item.value);
                p class="hint" { (cx.t("form.file_received")) }
            }
            input id=(id) name=(item.name) type="file" accept=(accepted(kinds))
                required[item.required && item.value.is_empty()]
                autofocus[focused] aria-invalid=[invalid] aria-describedby=[described.as_deref()];
        },
        FieldKind::Number { min, max } => html! {
            input id=(id) name=(item.name) type="number" inputmode="numeric" step="1"
                min=[min] max=[max] value=(item.value) required[item.required]
                autofocus[focused] aria-invalid=[invalid] aria-describedby=[described.as_deref()];
        },
        FieldKind::Lines => html! {
            textarea id=(id) name=(item.name) rows="3" spellcheck="false" required[item.required]
                autofocus[focused] aria-invalid=[invalid] aria-describedby=[described.as_deref()] { (item.value) }
        },
        FieldKind::Choice { options } => html! {
            select id=(id) name=(item.name) required[item.required]
                autofocus[focused] aria-invalid=[invalid] aria-describedby=[described.as_deref()] {
                @if !options.iter().any(|option| option.value == item.value) {
                    option value="" selected { "–" }
                }
                @for option in options {
                    option value=(option.value) selected[option.value == item.value]
                        data-shows=[shows(fields, item, &option.value)] { (option.label) }
                }
            }
        },
        FieldKind::Many { options } => {
            let chosen: Vec<&str> = item.value.split(',').collect();
            return html! {
                fieldset class="many" {
                    legend { (item.label) }
                    @for option in options {
                        label {
                            input type="checkbox" name=(item.name) value=(option.value)
                                checked[chosen.contains(&option.value.as_str())];
                            span { (option.label) }
                        }
                    }
                    @if let Some(hint) = &item.hint { p class="hint" { (hint) } }
                    @if let Some(error) = &item.error {
                        p class="field-error" { (icon("alert")) span { (error) } }
                    }
                }
            };
        }
        // Text, and a kind this front end does not know yet.
        _ => html! {
            input id=(id) name=(item.name) type="text" value=(item.value) autocomplete="off"
                spellcheck="false" required[item.required]
                autofocus[focused] aria-invalid=[invalid] aria-describedby=[described.as_deref()];
        },
    };
    // Only a number with its unit is named by more than its label.
    let label_id = matches!(
        item.kind,
        FieldKind::Decimal { .. } | FieldKind::Amount { .. }
    )
    .then(|| format!("{id}-label"));
    html! {
        div class=(if item.error.is_some() { "field invalid" } else { "field" }) {
            label id=[label_id] for=(id) { (item.label) }
            (control)
            @if let Some(hint) = &item.hint { p id=(hint_id) class="hint" { (hint) } }
            @if let Some(error) = &item.error {
                p id=(error_id) class="field-error" { (icon("alert")) span { (error) } }
            }
        }
    }
}

/// Consecutive fields of the same group, in order.
fn groups(fields: &[Field]) -> Vec<(Option<&str>, Vec<&Field>)> {
    let mut groups: Vec<(Option<&str>, Vec<&Field>)> = Vec::new();
    for item in fields {
        let group = item.group.as_deref();
        match groups.last_mut() {
            Some((last, items)) if *last == group => items.push(item),
            _ => groups.push((group, vec![item])),
        }
    }
    groups
}

/// A form: its fields, and a button that posts them with the command and
/// the session's CSRF token to [`COMMAND_PATH`]. Plain HTML: the server
/// checks every field again and draws the form back with what is wrong.
fn form(
    cx: &Ctx,
    title: &str,
    note: Option<&str>,
    command: &Command,
    fields: &[Field],
    submit: &str,
    error: Option<&str>,
) -> Html {
    if let Command::Open { target } = command {
        // With nothing to fill in it is a link.
        if let (true, None, Some(path)) = (fields.is_empty(), error, target_path(target)) {
            return html! {
                section class="shelf" { (heading(title)) a class="button primary" href=(path) { (submit) } }
            };
        }
        return search_form(cx, title, note, target, fields, submit, error);
    }
    let (Some(csrf), Ok(json)) = (cx.csrf(), serde_json::to_string(command)) else {
        return html! {
            section class="shelf" {
                (heading(title))
                p class="note" { a href="/login" { (cx.t("auth.sign_in")) } }
            }
        };
    };
    html! {
        section class="shelf" {
            (heading(title))
            @if let Some(note) = note { p class="note" { (note) } }
            form class="form" method="post" action=(COMMAND_PATH) enctype=[enctype(fields)] {
                (form_body(cx, (csrf, &json), command, fields, error))
                (form_actions(cx, command, submit, None))
            }
        }
    }
}

/// How a form with a file is sent (ADR 87): in parts, which carry it.
fn enctype(fields: &[Field]) -> Option<&'static str> {
    fields
        .iter()
        .any(|field| matches!(field.kind, FieldKind::File { .. }))
        .then_some("multipart/form-data")
}

/// What a form holds before its button: the command and the session's token,
/// its fields, and what is wrong.
fn form_body(
    cx: &Ctx,
    (csrf, json): (&str, &str),
    command: &Command,
    fields: &[Field],
    error: Option<&str>,
) -> Html {
    // What is said of the whole form is read where it is sent; that some
    // fields are wrong, before them.
    let marked = fields.iter().any(|field| field.error.is_some());
    let why = html! {
        @if let Some(error) = error {
            p class="notice-inline failed" role="alert" { (icon("alert")) span { (error) } }
        }
    };
    html! {
        @if marked { (why) }
        input type="hidden" name="csrf" value=(csrf);
        input type="hidden" name="command" value=(json);
        (back(command))
        (field_groups(cx, fields))
        @if !marked { (why) }
    }
}

/// The button that sends a form, behind its question when it has one. `of` is
/// the id of the form when the button does not stand inside it.
fn form_actions(cx: &Ctx, command: &Command, submit: &str, of: Option<&str>) -> Html {
    html! {
        div class="form-actions" {
            @if let Some(confirm) = confirmation(cx, submit, None, command) {
                // Asked first: the button that sends is behind it. Enter
                // in a field presses a form's first button, even one that
                // is not shown: this one, which does nothing.
                button type="submit" form=[of] disabled hidden {}
                details class="confirm" {
                    summary class="button primary" { (submit) }
                    div class="confirm-pop" role="group" aria-label=(confirm.question) {
                        p class="confirm-title" { (confirm.question) }
                        @if !confirm.hint.is_empty() { p class="hint" { (confirm.hint) } }
                        button type="submit" form=[of] class=(confirm.yes_class()) { (confirm.yes) }
                    }
                }
            } @else {
                button type="submit" form=[of] class="button primary" { (submit) }
            }
        }
    }
}

/// The id of the form that is the main button of its page.
const MAIN_FORM: &str = "main-form";

/// The main button of a screen of an app (ADR 87): what a person fills in,
/// which stands where the form does, and the button, which the page keeps at
/// the foot of the window. `None` for a block that is no form, or without a
/// session.
fn main_button(cx: &Ctx, item: &Block) -> Option<(Option<Html>, Html)> {
    let Block::Form {
        title,
        note,
        command,
        fields,
        submit,
        error,
    } = item
    else {
        return None;
    };
    if let Command::Open { target } = command {
        let path = target_path(target)?;
        let link = html! { a class="button primary" href=(path) { (submit) } };
        return Some((None, link));
    }
    let (csrf, json) = (cx.csrf()?, serde_json::to_string(command).ok()?);
    let body = form_body(cx, (csrf, &json), command, fields, error.as_deref());
    let button = form_actions(cx, command, submit, Some(MAIN_FORM));
    let shown = fields.iter().any(|field| field.kind != FieldKind::Hidden) || error.is_some();
    let form = html! {
        form id=(MAIN_FORM) class="form" method="post" action=(COMMAND_PATH)
            enctype=[enctype(fields)] { (body) }
    };
    if !shown {
        return Some((None, html! { (form) (button) }));
    }
    let stands = html! {
        section class="shelf" {
            (heading(title))
            @if let Some(note) = note { p class="note" { (note) } }
            (form)
        }
    };
    Some((Some(stands), button))
}

/// A screen of an app (ADR 87) in its frame: the app's name, which leads back
/// (to its section, or from a detail to its first place), the bar of its
/// places when it has two or more, its blocks, and its main button.
fn framed(cx: &Ctx, title: &str, frame: &Frame<'_>, blocks: &[Block]) -> Html {
    let detail = !frame.places.iter().any(|place| place.current);
    let back = frame
        .places
        .first()
        .filter(|_| detail)
        .and_then(|place| target_path(&place.target))
        .unwrap_or_else(|| {
            let module = cx.sections.get(frame.section).and_then(|s| s.module);
            module.map_or_else(
                || format!("/sections/{}", frame.section),
                |module| crate::routes::page_path(module).to_string(),
            )
        });
    let mut main = html! {};
    let mut marked = false;
    let mut drawn = Vec::new();
    let (head, blocks) = match figured(&cx.words(), blocks) {
        Some((head, rest)) => (Some(head), rest),
        None => (None, blocks.iter().collect()),
    };
    for &item in &blocks {
        let was = std::mem::replace(&mut marked, matches!(item, Block::Main));
        if let Some((stands, button)) = was.then(|| main_button(cx, item)).flatten() {
            drawn.extend(stands);
            main = html! { div class="place-act" { (button) } };
        } else if !matches!(item, Block::Main) {
            drawn.push(block(cx, item));
        }
    }
    let heroes = blocks
        .iter()
        .filter(|item| matches!(item, Block::Hero { .. }))
        .count();
    let two = drawn.len() > heroes + 1;
    let name = cx.t("apps.places").replace("{app}", frame.name);
    html! {
        header class="place-head" {
            p class="place-app" { a href=(back) { span aria-hidden="true" { "‹ " } (frame.name) } }
            @if !matches!(blocks.first(), Some(Block::Hero { .. })) { h1 { (title) } }
            @if frame.places.len() > 1 {
                nav class="place-bar" aria-label=(name) {
                    ul {
                        @for place in frame.places {
                            @if let Some(path) = target_path(&place.target) {
                                li { a href=(path) aria-current=[place.current.then_some("page")] { (place.title) } }
                            }
                        }
                    }
                }
            }
        }
        @if let Some(head) = head { (head) }
        div class=(if two { "place-blocks two" } else { "place-blocks" }) {
            @for item in drawn { (item) }
        }
        (main)
    }
}

/// Whose screen it is, of the block that says so.
struct Frame<'a> {
    name: &'a str,
    section: &'a str,
    places: &'a [paapeos_core::presentation::ui::PlaceLink],
}

/// The fields of a form, those of one group together, with the focus on the
/// first that is wrong.
fn field_groups(cx: &Ctx, fields: &[Field]) -> Html {
    let wrong = fields.iter().find(|field| field.error.is_some());
    let wrong = wrong.map(|field| field.name.as_str());
    html! {
        @for (group, items) in groups(fields) {
            @let hidden = items.iter().all(|item| item.kind == FieldKind::Hidden);
            @if hidden {
                @for item in items { input type="hidden" name=(item.name) value=(item.value); }
            } @else if let Some(legend) = group {
                fieldset {
                    legend { (legend) }
                    @for item in items { (field_or_hidden(cx, fields, item, wrong == Some(item.name.as_str()))) }
                }
            } @else {
                @for item in items { (field_or_hidden(cx, fields, item, wrong == Some(item.name.as_str()))) }
            }
        }
    }
}

/// A form that opens a place ([`Command::Open`]): a plain `GET` of the
/// place's page. A `GET` form drops the query of its action, so what the
/// place already says goes as hidden fields, except what a field says.
/// Nothing changes on the server, so there is no token.
fn search_form(
    cx: &Ctx,
    title: &str,
    note: Option<&str>,
    target: &Target,
    fields: &[Field],
    submit: &str,
    error: Option<&str>,
) -> Html {
    let Some(path) = target_path(target) else {
        return html! {};
    };
    let mut fixed = path
        .parse::<Uri>()
        .ok()
        .and_then(|uri| Query::<Vec<(String, String)>>::try_from_uri(&uri).ok())
        .map(|Query(pairs)| pairs)
        .unwrap_or_default();
    fixed.retain(|(name, _)| !fields.iter().any(|field| field.name == *name));
    let path = path.split_once('?').map_or(path.as_str(), |(path, _)| path);
    html! {
        section class="shelf" {
            (heading(title))
            @if let Some(note) = note { p class="note" { (note) } }
            form class="form" method="get" action=(path) role="search" {
                @if let Some(error) = error {
                    p class="notice-inline failed" role="alert" { (icon("alert")) span { (error) } }
                }
                @for (name, value) in &fixed {
                    input type="hidden" name=(name) value=(value);
                }
                (field_groups(cx, fields))
                div class="form-actions" {
                    button type="submit" class="button primary" { (submit) }
                }
            }
        }
    }
}

fn field_or_hidden(cx: &Ctx, fields: &[Field], item: &Field, focused: bool) -> Html {
    if item.kind == FieldKind::Hidden {
        html! { input type="hidden" name=(item.name) value=(item.value); }
    } else if let Some(mark) = when_mark(fields, item) {
        // Whether it must be filled in is the server's to say: a control that
        // is not shown could not be, and the browser would not send the form.
        let asked = Field {
            required: false,
            ..item.clone()
        };
        html! { div class={ "when " (mark) } { (field(cx, fields, &asked, focused)) } }
    } else {
        field(cx, fields, item, focused)
    }
}

/// Lines a program wrote, each marked with its stream.
fn log(title: &str, note: Option<&str>, lines: &[LogLine]) -> Html {
    html! {
        section class="shelf" {
            (heading(title))
            @if let Some(note) = note { p class="note" { (note) } }
            @if lines.is_empty() {
                p class="nil" { "–" }
            } @else {
                pre class="log" tabindex="0" aria-label=(title) {
                    @for line in lines {
                        span class=(match line.stream {
                            Stream::Error => "line err",
                            Stream::System => "line sys",
                            _ => "line",
                        }) { (line.text) }
                        "\n"
                    }
                }
            }
        }
    }
}

/// The icon of a screen: its section's, the same the shell draws, else the
/// module's; a bell for the notifications.
fn screen_icon(cx: &Ctx, screen: &Screen) -> Html {
    if screen.module == Module::Overview && screen.title == cx.t("shell.notifications") {
        return icon("bell");
    }
    let lang = cx.lang.code();
    let section = cx
        .sections
        .all()
        .iter()
        .find(|section| {
            section.module == Some(screen.module) && section.names.get(lang) == screen.title
        })
        .or_else(|| {
            cx.active
                .and_then(|module| cx.sections.all().iter().find(|s| s.module == Some(module)))
        });
    let (glyph, name) = match section {
        Some(section) => (
            section.icon.as_str().to_string(),
            section.names.get(lang).to_string(),
        ),
        None => (screen.module.slug().to_string(), screen.title.clone()),
    };
    crate::shell::icons::tile_of(&crate::shell::icons::Icon::Glyph(glyph), &name)
}

fn body(cx: &Ctx, screen: &Screen) -> Html {
    let head_icon = screen_icon(cx, screen);
    if let Some((head, rest)) = figured(&cx.words(), &screen.blocks) {
        return html! {
            (page_head_icon(&screen.title, Some(head_icon)))
            (head)
            @for item in rest { (block(cx, item)) }
        };
    }
    let has_hero = matches!(screen.blocks.first(), Some(Block::Hero { .. }));
    html! {
        @if !has_hero { (page_head_icon(&screen.title, Some(head_icon))) }
        @for item in &screen.blocks { (block(cx, item)) }
    }
}

/// Draws any screen. A screen that opens with a hero needs no page heading.
/// One that holds a form never reloads by itself: it would lose what is
/// being typed. Nor does a screen of an app, which stands in a frame of its
/// own.
pub fn screen(cx: &Ctx, screen: &Screen) -> Html {
    if let Some((
        Block::Places {
            name,
            section,
            places,
            ..
        },
        blocks,
    )) = screen.blocks.split_first()
    {
        let frame = Frame {
            name,
            section,
            places,
        };
        // It may hold a form: it does not reload by itself.
        return still(cx, &screen.title, framed(cx, &screen.title, &frame, blocks));
    }
    let has_form = screen
        .blocks
        .iter()
        .any(|block| matches!(block, Block::Form { .. }));
    if has_form {
        return still_screen(cx, screen);
    }
    layout(cx, &screen.title, body(cx, screen))
}

/// Draws a screen that must not reload by itself: a form, or what a form
/// sent back.
pub(crate) fn still_screen(cx: &Ctx, screen: &Screen) -> Html {
    still(cx, &screen.title, body(cx, screen))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::auth::{AuthMode, Caller};
    use crate::prefs::{Prefs, Theme};
    use paapeos_core::model::Module;
    use paapeos_core::presentation::i18n::{I18n, Lang};
    use paapeos_core::presentation::ui::{Column, Mark, Status};

    #[test]
    fn a_form_whose_command_has_a_question_asks_it_before_it_sends() {
        let form = |command: Command| Block::Form {
            title: "Resolution".into(),
            note: None,
            command,
            fields: Vec::new(),
            submit: "Change".into(),
            error: None,
        };
        let call = Command::call("consoles_restore", serde_json::json!({}));
        let html = |command| {
            with_cx(Some("token"), |cx| {
                super::block(cx, &form(command)).into_string()
            })
        };
        let plain = html(call.clone());
        assert!(
            plain.contains(r#"class="button primary">Change</button>"#),
            "{plain}"
        );
        let asked = html(call.confirmed("Put it back?"));
        let question = asked
            .find(r#"<p class="confirm-title">Put it back?</p>"#)
            .expect("the question");
        // Enter in a field presses the first of the two, which is disabled.
        let buttons: Vec<usize> = asked
            .match_indices(r#"type="submit""#)
            .map(|(at, _)| at)
            .collect();
        let [first, sends] = buttons[..] else {
            panic!("a button for Enter and the one that sends: {asked}");
        };
        assert!(asked[first..].starts_with(r#"type="submit" disabled hidden"#));
        assert!(first < question && question < sends, "{asked}");
        assert!(asked.contains(r#"<summary class="button primary">Change</summary>"#));
    }

    #[test]
    fn only_what_ends_something_is_asked_in_red() {
        let asked = |command: Command| {
            let label = "Go".to_string();
            let form = Block::Form {
                title: "T".into(),
                note: None,
                command: command.clone(),
                fields: Vec::new(),
                submit: label.clone(),
                error: None,
            };
            with_cx(Some("token"), |cx| {
                [
                    super::cell(cx, &Cell::Command { label, command }, None).into_string(),
                    super::block(cx, &form).into_string(),
                ]
            })
        };
        let call = |action: &str| Command::call(action, serde_json::json!({})).confirmed("Sure?");
        let of_an_app = |danger: bool| {
            let command = serde_json::json!({
                "action": "call", "id": "app.finance.pay", "confirm": "Sure?", "danger": danger,
            });
            serde_json::from_value(command).unwrap()
        };
        for command in [
            call("media_request"),
            call("media_subtitle"),
            of_an_app(false),
        ] {
            for html in asked(command) {
                assert!(html.contains("Sure?"), "{html}");
                assert!(!html.contains("danger"), "{html}");
                assert!(!html.contains("audit log"), "{html}");
                assert!(
                    html.contains(r#"class="button primary">Go</button>"#),
                    "{html}"
                );
            }
        }
        for command in [
            call("study_delete_deck"),
            call("restart_workload"),
            of_an_app(true),
        ] {
            for html in asked(command) {
                assert!(
                    html.contains(r#"class="button danger">Yes, go ahead</button>"#),
                    "{html}"
                );
                assert!(html.contains("audit log"), "{html}");
            }
        }
    }

    #[test]
    fn a_secret_is_shown_as_text_and_as_a_qr_code() {
        let block = Block::Secret {
            title: "Configuration for phone".into(),
            note: "Shown once".into(),
            text: "[Interface]\nPrivateKey = KEY".into(),
            qr: true,
        };
        let html = with_cx(None, |cx| super::block(cx, &block).into_string());
        assert!(html.contains("<svg"), "{html}");
        assert!(html.contains("PrivateKey = KEY"));
        assert!(html.contains("Shown once"));
    }

    fn chart(style: ChartStyle, series: Vec<Series>) -> Block {
        Block::Chart {
            title: "Traffic".into(),
            note: None,
            unit: "Mbit/s".into(),
            style,
            start: 1_798_761_600,
            step: 3600,
            series,
            summary: "Now 3 Mbit/s, average 2, peak 3.".into(),
            axis: None,
            range: None,
            named: Vec::new(),
        }
    }

    #[test]
    fn a_row_says_its_mark_before_its_title_and_its_value_after() {
        let row = |lang, style| {
            let cards = vec![Card {
                title: "Walk".into(),
                icon: Some("training".into()),
                mark: Some(Mark::Todo),
                value: Some("3 of 5".into()),
                meters: vec![paapeos_core::presentation::ui::Meter {
                    label: "How far".into(),
                    percent: Some(60.0),
                    ..Default::default()
                }],
                ..Card::default()
            }];
            let title = String::new();
            in_lang(lang, |cx| {
                block(
                    cx,
                    &Block::Cards {
                        title,
                        style,
                        cards,
                    },
                )
            })
        };
        let page = row(Lang::En, CardStyle::Row);
        let at = |text: &str| page.find(text).unwrap_or_else(|| panic!("{text}: {page}"));
        assert!(at(">To do</span>") < at("Walk") && at("Walk") < at(">3 of 5</span>"));
        assert!(at("How far") > at("Walk"));
        assert!(!page.contains("training"), "{page}");
        assert!(row(Lang::Pt, CardStyle::Row).contains(">A fazer</span>"));
        // No other style draws them.
        let panel = row(Lang::En, CardStyle::Panel);
        assert!(!panel.contains("To do") && !panel.contains("3 of 5"));
    }

    #[test]
    fn a_row_with_a_todo_or_done_mark_and_a_command_puts_the_button_on_the_mark() {
        let asked = |mark: Mark, command: Command| {
            let card = Card {
                title: "Walk".into(),
                mark: Some(mark),
                command: Some(paapeos_core::presentation::ui::CardCommand {
                    label: "Done".into(),
                    command,
                }),
                ..Card::default()
            };
            with_cx_in(Lang::En, Some("token"), |cx| row(cx, &card).into_string())
        };
        let call = Command::call("app.goals.tick", serde_json::json!({}));
        let page = asked(Mark::Todo, call.clone());
        assert!(page.contains(r#"class="row-mark-button""#), "{page}");
        assert!(page.contains(r#"aria-label="Done""#), "{page}");
        assert!(page.contains(r#"class="row-mark-shape todo""#), "{page}");
        assert!(!page.contains(">To do</span>"), "{page}");
        assert!(
            !page.contains(">Done</button>"),
            "the mark is the button: {page}"
        );
        let question = asked(
            Mark::Done,
            Command::call("app.goals.undo", serde_json::json!({})).confirmed("Undo?"),
        );
        assert!(question.contains("Undo?"), "{question}");
        assert!(
            question.contains(r#"class="row-mark-shape done""#),
            "{question}"
        );
        assert!(question.contains(r#"aria-label="Done""#), "{question}");
        // Without the command the mark stays its word before the title.
        let plain = in_lang(Lang::En, |cx| {
            let card = Card {
                title: "Walk".into(),
                mark: Some(Mark::Todo),
                ..Card::default()
            };
            row(cx, &card)
        });
        assert!(plain.contains(">To do</span>"), "{plain}");
    }

    #[test]
    fn a_board_of_days_is_a_table_whose_cells_hold_words() {
        use DayState::{Done, Rest, Unsaid};
        let board = |series: Vec<DaySeries>| {
            let board = Block::Days {
                title: "Walks".into(),
                note: None,
                first: "2027-04-17".into(),
                series,
                summary: "Said in words.".into(),
            };
            in_lang(Lang::Pt, |cx| block(cx, &board))
        };
        let one = |label: &str, days: &[DayState]| DaySeries {
            label: label.into(),
            days: days.to_vec(),
        };
        // A Saturday, a Sunday and a Monday: two weeks.
        let page = board(vec![one("", &[Done, Rest, Unsaid])]);
        let body = page.split("</table>").next().unwrap();
        assert_eq!(body.matches("<th scope=\"col\">").count(), 7);
        assert!(body.contains("<th scope=\"col\">seg</th>"));
        assert_eq!(body.matches("<tr>").count(), 3);
        assert_eq!(body.matches("<td></td>").count(), 11);
        for word in ["Feito", "Folga", "Sem registro"] {
            assert_eq!(body.matches(word).count(), 1, "{word}");
            assert_eq!(page.matches(word).count(), 3, "and in the key: {page}");
        }
        assert!(page.contains("Said in words."));
        // Several: a line each, from the first day on.
        let page = board(vec![one("Walk", &[Done, Rest]), one("Read", &[Unsaid])]);
        assert!(page.contains("<th scope=\"row\">Walk</th>"));
        assert!(page.contains("<th scope=\"col\">sáb</th><th scope=\"col\">dom</th><th"));
        assert!(!board(vec![one("", &[])]).contains("<table"));
    }

    #[test]
    fn a_countdown_is_text_without_script_with_its_figures_end_and_action() {
        let block = Block::Countdown {
            title: "Descanso".into(),
            ends_at: "2999-01-01T00:01:30Z".into(),
            seconds: 90,
            action: Some(paapeos_core::presentation::ui::Action {
                label: "Série seguinte".into(),
                url: "https://gym.example.org/next".into(),
                target: None,
            }),
        };
        let page = in_lang(Lang::Pt, |cx| super::block(cx, &block));
        assert!(
            page.contains(r#"data-ends-at="2999-01-01T00:01:30Z""#),
            "{page}"
        );
        assert!(page.contains(r#"data-seconds="90""#), "{page}");
        assert!(page.contains(r#"data-done="Tempo esgotado""#), "{page}");
        assert!(page.contains("<h2>Descanso</h2>"), "{page}");
        assert!(
            page.contains(r#"<p class="countdown-figures">1:30</p>"#),
            "{page}"
        );
        assert!(page.contains("Termina às 2999-01-01 00:01 UTC"), "{page}");
        assert!(
            page.contains(r#"<p class="countdown-done note" role="status" hidden></p>"#),
            "{page}"
        );
        assert!(page.contains(r#"<a class="button small" href="https://gym.example.org/next" rel="noopener noreferrer">Série seguinte</a>"#), "{page}");
        assert!(!page.contains("<script"), "{page}");
    }

    #[test]
    fn a_countdown_counts_left_and_says_when_it_is_over() {
        let now = 2_000_000_000;
        let block = |ends_at: String| Block::Countdown {
            title: "Descanso".into(),
            ends_at,
            seconds: 90,
            action: None,
        };
        let left = super::countdown_left(&time::rfc3339(now + 42), 90, now);
        assert_eq!(left, (42, false));
        assert_eq!(
            super::countdown_left(&time::rfc3339(now + 2_000), 90, now),
            (90, false)
        );
        assert_eq!(
            super::countdown_left(&time::rfc3339(now), 90, now),
            (0, true)
        );
        let page = in_lang(Lang::Pt, |cx| {
            super::block(cx, &block("2000-01-01T00:00:00Z".into()))
        });
        assert!(
            page.contains(r#"<p class="countdown-figures">0:00</p>"#),
            "{page}"
        );
        assert!(
            page.contains(r#"<p class="countdown-done note" role="status">Tempo esgotado</p>"#),
            "{page}"
        );
    }

    #[test]
    fn the_page_script_counts_the_classic_countdowns() {
        let script = include_str!("../assets/pwa.js");
        for part in [
            "section.shelf.countdown[data-ends-at]",
            "countdown-figures",
            "countdown-done",
            "data-done",
            "visibilitychange",
        ] {
            assert!(script.contains(part), "{part}");
        }
    }

    #[test]
    fn a_reading_is_running_text_with_ruby_touchable_words_and_a_sense_below() {
        let block = Block::Reading {
            title: "Lição".into(),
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
                        reading: Some("world".into()),
                        target: None,
                    },
                ],
                sense: Some("Hello world.".into()),
            }],
        };
        let page = in_lang(Lang::Pt, |cx| super::block(cx, &block));
        assert!(
            page.contains(r#"<section class="shelf reading">"#),
            "{page}"
        );
        assert!(page.contains("<h2>Lição</h2>"), "{page}");
        assert!(
            page.contains(
                r#"<p class="reading-sentence" lang="ja" aria-label="こんにちは (konnichiwa)。 world (world)">"#
            ),
            "{page}"
        );
        assert!(
            page.contains(
                r#"<a class="reading-word" href="/apps/bookmarks/screens/one?item=word">"#
            ),
            "{page}"
        );
        assert!(
            page.contains("<ruby>こんにちは<rt>konnichiwa</rt></ruby>"),
            "{page}"
        );
        assert!(page.contains("</a>。"), "{page}");
        assert!(page.contains("<ruby> world<rt>world</rt></ruby>"), "{page}");
        assert!(
            page.contains(r#"<p class="reading-sense">Hello world.</p>"#),
            "{page}"
        );
        assert!(!page.contains("ignored"), "{page}");
        assert!(!page.contains("<script"), "{page}");
    }

    #[test]
    fn a_chart_by_days_prints_their_names_and_no_instant() {
        let page = |labels: &[&str], points: usize| {
            let series = Series {
                label: "a".into(),
                points: vec![Some(1.0); points],
                ..Series::default()
            };
            let mut chart = chart(ChartStyle::Line, vec![series]);
            if let Block::Chart { axis, .. } = &mut chart {
                *axis = Some(Axis {
                    every: paapeos_core::presentation::ui::Every::Day,
                    first: "2027-01-17".into(),
                    labels: labels.iter().map(|name| (*name).to_owned()).collect(),
                });
            }
            in_lang(Lang::Pt, |cx| block(cx, &chart))
        };
        let each = page(&["dom", "seg", "ter"], 3);
        assert!(each.contains(
            "<div class=\"chart-times each\"><span>dom</span><span>seg</span><span>ter</span></div>"
        ));
        let ends = page(&["17 jan", "16 fev"], 31);
        assert!(ends.contains("<div class=\"chart-times\"><span>17 jan</span><span>16 fev</span>"));
        for page in [each, ends] {
            assert!(!page.contains("UTC"), "{page}");
        }
    }

    #[test]
    fn a_chart_is_an_svg_with_one_path_a_series_and_its_numbers_as_text() {
        let series = vec![
            Series {
                label: "Down".into(),
                points: vec![Some(1.0), None, Some(2.0), Some(3.0)],
                ..Series::default()
            },
            Series {
                label: "Up".into(),
                points: vec![Some(0.0), Some(1.5)],
                ..Series::default()
            },
        ];
        let block = chart(ChartStyle::Line, series.clone());
        let html = with_cx(None, |cx| super::block(cx, &block).into_string());
        assert_eq!(html.matches("<svg").count(), 1, "{html}");
        assert_eq!(html.matches("<path").count(), 2, "{html}");
        // A hole breaks the line; the value left alone before it is a dot.
        assert!(
            html.contains(r#"d="M0.00 66.67h0M200.00 33.33L300.00 0.00""#),
            "{html}"
        );
        assert!(html.contains(r#"aria-label="Now 3 Mbit/s, average 2, peak 3.""#));
        assert!(html.contains(r#"<p class="note">Now 3 Mbit/s, average 2, peak 3.</p>"#));
        for text in [
            "<span>3 Mbit/s</span>",
            "<span>0 Mbit/s</span>",
            "2027-01-01 00:00 UTC",
            "2027-01-01 03:00 UTC",
            "Down",
            "Up",
        ] {
            assert!(html.contains(text), "{text}: {html}");
        }
        assert!(
            !html.contains("<script") && !html.contains("style="),
            "{html}"
        );

        let bars = chart(ChartStyle::Bars, series[..1].to_vec());
        let html = with_cx(None, |cx| super::block(cx, &bars).into_string());
        assert_eq!(html.matches("<path").count(), 1, "{html}");
        assert!(html.contains("plot bars") && !html.contains("chart-key"));
        assert!(html.contains("M7.50 100.00V66.67h60.00V100.00Z"), "{html}");

        // Nothing known: the words, and no picture.
        let empty = chart(ChartStyle::Line, Vec::new());
        let html = with_cx(None, |cx| super::block(cx, &empty).into_string());
        assert!(!html.contains("<svg") && html.contains("Now 3 Mbit/s"));
    }

    #[test]
    fn bars_below_zero_go_down_from_a_labelled_zero_line() {
        let points = [Some(-2.0), Some(3.0), Some(-1.0)];
        let bars = |points: &[Option<f64>]| {
            let mut block = chart(
                ChartStyle::Bars,
                vec![Series {
                    label: "Month".into(),
                    points: points.to_vec(),
                    ..Series::default()
                }],
            );
            if let Block::Chart { unit, .. } = &mut block {
                *unit = "€".into();
            }
            with_cx(None, |cx| super::block(cx, &block).into_string())
        };
        let html = bars(&points);
        assert!(html.contains("class=\"chart bars\""), "{html}");
        assert!(html.contains("class=\"plot-area mixed\""), "{html}");
        assert!(html.contains("class=\"plot bars\""), "{html}");
        assert!(html.contains("class=\"plot bars down\""), "{html}");
        assert!(
            html.contains("class=\"plot-zero\"><span>0 €</span>"),
            "{html}"
        );
        // Above and below zero each have their own slice of the scale.
        assert!(html.contains("viewBox=\"0 0 300 60.00\""), "{html}");
        assert!(html.contains("viewBox=\"0 0 300 40.00\""), "{html}");
        assert!(html.contains("height=\"60.00%\""), "{html}");
        assert!(html.contains("height=\"40.00%\""), "{html}");
        assert!(
            html.contains("d=\"M110.00 60.00V0.00h80.00V60.00Z\""),
            "{html}"
        );
        assert!(
            html.contains("d=\"M10.00 0.00V40.00h80.00V0.00ZM210.00 0.00V20.00h80.00V0.00Z\""),
            "{html}"
        );
        assert!(!html.contains("style="), "{html}");

        // Below zero alone is outlined and has no false line at its foot.
        let down = bars(&[Some(-2.0), Some(-1.0)]);
        assert!(down.contains("class=\"plot-area down\""), "{down}");
        assert!(down.contains("class=\"plot bars down\""), "{down}");
        assert!(
            !down.contains("plot-zero") && !down.contains("plot-area mixed"),
            "{down}"
        );
        assert!(!down.contains("style="), "{down}");
    }

    /// What `draw` writes for a reader of `lang`.
    fn in_lang(lang: Lang, draw: impl FnOnce(&Ctx) -> Html) -> String {
        with_cx_in(lang, None, |cx| draw(cx).into_string())
    }

    fn with_cx<R>(csrf: Option<&str>, run: impl FnOnce(&Ctx) -> R) -> R {
        with_cx_in(Lang::En, csrf, run)
    }

    fn with_cx_in<R>(lang: Lang, csrf: Option<&str>, run: impl FnOnce(&Ctx) -> R) -> R {
        let i18n = I18n::load().unwrap();
        let sections = paapeos_core::sections::SectionCatalog::default();
        let caller = Caller {
            csrf: csrf.map(str::to_string),
            ..Caller::nobody(AuthMode::Open)
        };
        let cx = Ctx {
            lang,
            i18n: &i18n,
            title: "paapeOS",
            version: "test",
            refresh_seconds: 30,
            shell: false,
            prefs: Prefs {
                theme: Theme::Auto,
                refresh_off: false,
                reduced_motion: false,
            },
            look: crate::shell::Look::plain(paapeos_core::shell::theme::Base::Dark),
            active: None,
            caller: &caller,
            sections: &sections,
            titles: false,
            requests: false,
            forward_auth: None,
            openid: None,
        };
        run(&cx)
    }

    #[test]
    fn a_screen_with_a_figure_is_framed() {
        let screen = |first: Vec<Block>| {
            let blocks = serde_json::json!([
                { "type": "figure", "summary": "Photos does not answer.",
                  "figure": { "kind": "day", "now": 1, "spans": [] } },
                { "type": "hero", "eyebrow": "Since 18:36.", "headline": "Photos is down",
                  "health": "down", "facts": [{ "value": "3h40", "label": "" }] },
                { "type": "table", "title": "Checks", "note": null, "columns": [], "rows": [] },
                { "type": "main" },
                { "type": "form", "title": "", "note": null, "fields": [], "submit": "Check now",
                  "error": null, "command": { "action": "call", "id": "checks", "params": {} } },
            ]);
            let blocks: Vec<Block> = serde_json::from_value(blocks).unwrap();
            let screen = Screen {
                module: Module::Monitoring,
                title: "Monitoring".into(),
                blocks: first.into_iter().chain(blocks).collect(),
            };
            with_cx(Some("token"), |cx| super::screen(cx, &screen).into_string())
        };
        let places = serde_json::json!({ "type": "places", "app": "checks", "name": "Checks",
            "icon": "apps", "section": "apps", "places": [] });
        // A module's screen, and that of an app in its own frame.
        for html in [
            screen(Vec::new()),
            screen(vec![serde_json::from_value(places).unwrap()]),
        ] {
            let at = |what: &str| {
                assert_eq!(html.matches(what).count(), 1, "{what} in {html}");
                html.find(what).unwrap()
            };
            let order = [
                at(">Monitoring</h1>"),
                at("<svg xmlns="),
                at("<figcaption>Photos does not answer.</figcaption>"),
                at("<strong>3h40</strong>"),
                at("<h2>Photos is down</h2>"),
                at(">Checks</h2>"),
                at(">Check now</button>"),
            ];
            assert!(order.is_sorted(), "{order:?}");
            // The way in of the figure's parts needs a script: it is not here.
            assert!(!html.contains("alvos") && !html.contains("class=\"hero"));
        }
    }

    #[test]
    fn a_table_is_drawn_from_its_cells_alone() {
        let html = with_cx(None, |cx| {
            block(
                cx,
                &Block::Table {
                    title: "Things".to_string(),
                    note: Some("How to read it".to_string()),
                    columns: vec![Column::text("Name"), Column::number("Count")],
                    rows: vec![vec![
                        Cell::link("One", Some("http://one.test")),
                        Cell::text("7"),
                    ]],
                },
            )
        })
        .into_string();
        assert!(html.contains("<h2>Things</h2>"));
        assert!(html.contains("How to read it"));
        assert!(html.contains("<a href=\"http://one.test\""));
        assert!(html.contains("<td class=\"num\" data-label=\"Count\">7</td>"));
    }

    #[test]
    fn a_table_with_a_state_column_marks_it_to_stand_beside_the_name() {
        let html = with_cx(None, |cx| {
            block(
                cx,
                &Block::Table {
                    title: "Things".to_string(),
                    note: None,
                    columns: vec![Column::text("Name"), Column::text("State")],
                    rows: vec![vec![
                        Cell::text("One"),
                        Cell::Status {
                            health: Health::Up,
                            label: "Ready".to_string(),
                        },
                    ]],
                },
            )
        })
        .into_string();
        assert!(html.contains("table class=\"stack state\""), "{html}");
        assert!(
            html.contains("<td class=\"st\" data-label=\"State\"><span class=\"pill up\""),
            "{html}"
        );
    }

    #[test]
    fn a_screen_with_a_form_never_reloads_by_itself() {
        let form = sample_form(None);
        for module in [Module::Apps, Module::Overview, Module::Media, Module::Infra] {
            let mut drawn = paapeos_core::presentation::ui::Screen {
                module,
                title: "Page".to_string(),
                blocks: Vec::new(),
            };
            let without = with_cx(None, |cx| screen(cx, &drawn).into_string());
            assert!(without.contains("http-equiv=\"refresh\""), "{without}");
            drawn.blocks.push(form.clone());
            let with = with_cx(Some("token"), |cx| screen(cx, &drawn).into_string());
            assert!(!with.contains("http-equiv=\"refresh\""), "{with}");
        }
    }

    #[test]
    fn text_from_services_is_escaped() {
        let html =
            with_cx(None, |cx| cell(cx, &Cell::text("<script>x</script>"), None)).into_string();
        assert!(!html.contains("<script>"));
    }

    #[test]
    fn an_alert_card_carries_its_severity_and_a_failed_notice_is_announced() {
        let card = Card {
            title: "Disk".to_string(),
            status: Some(Status {
                health: Health::Down,
                label: "critical".to_string(),
            }),
            ..Card::default()
        };
        let html = with_cx(None, |cx| alert(cx, &card)).into_string();
        assert!(html.contains("card attention down"));
        let html = with_cx(None, |cx| {
            block(
                cx,
                &Block::Notice {
                    title: String::new(),
                    tone: Tone::Failed,
                    text: "Could not load".to_string(),
                    detail: None,
                    code: Some("timed out".to_string()),
                },
            )
        })
        .into_string();
        assert!(html.contains("role=\"alert\""));
        assert!(!html.contains("<h2>"));
        assert!(
            html.contains("<details class=\"fold\"><summary>Details</summary>"),
            "{html}"
        );
        assert!(html.contains("timed out"), "{html}");
    }

    #[test]
    fn a_card_keeps_its_other_commands_in_one_menu() {
        let asked = |label: &str, hours: Option<u64>| {
            let arguments = hours.map_or_else(
                || serde_json::json!({ "id": "alert-1" }),
                |hours| serde_json::json!({ "id": "alert-1", "hours": hours }),
            );
            CardCommand {
                label: label.to_string(),
                command: Command::call("attention_stop", arguments).confirmed("Stop?"),
            }
        };
        let card = |more: Vec<CardCommand>| Card {
            title: "Disk".to_string(),
            command: Some(asked("Stopped on purpose", None)),
            more,
            ..Card::default()
        };
        let single = with_cx(Some("token"), |cx| panel(cx, &card(Vec::new()))).into_string();
        assert!(single.contains("Stopped on purpose"), "{single}");
        assert!(!single.contains("more-acts"), "{single}");

        let html = with_cx(Some("token"), |cx| {
            panel(
                cx,
                &card(vec![
                    asked("Stopped for 1 hour", Some(1)),
                    asked("Stopped for 1 day", Some(24)),
                ]),
            )
        })
        .into_string();
        let (first, menu) = html
            .split_once("<details class=\"more-acts\">")
            .expect("the menu");
        assert!(first.contains("Stopped on purpose"), "{html}");
        assert!(!first.contains("Stopped for 1 hour"), "{html}");
        assert!(menu.contains("aria-label=\"More options\""), "{html}");
        assert!(menu.contains("Stopped for 1 hour"), "{html}");
        assert!(menu.contains("Stopped for 1 day"), "{html}");

        let alert_html = with_cx(Some("token"), |cx| {
            alert(
                cx,
                &card(vec![
                    asked("Stopped for 1 hour", Some(1)),
                    asked("Stopped for 1 day", Some(24)),
                ]),
            )
        })
        .into_string();
        assert!(
            alert_html.contains("<details class=\"more-acts\">"),
            "{alert_html}"
        );
    }

    #[test]
    fn a_restart_asks_for_confirmation_and_needs_a_session() {
        let command = Cell::Command {
            label: "Restart".to_string(),
            command: Command::restart(
                paapeos_core::model::WorkloadKind::Service,
                &paapeos_core::model::WorkloadRef::new("cluster", "web", "blog"),
            ),
        };
        let html = with_cx(Some("token"), |cx| cell(cx, &command, None)).into_string();
        assert!(html.contains("<details class=\"confirm\">"));
        assert!(html.contains("Restart web/blog?"));
        assert!(html.contains("name=\"csrf\" value=\"token\""));
        assert!(html.contains("name=\"source\" value=\"cluster\""));
        assert!(html.contains("name=\"kind\" value=\"service\""));
        let html = with_cx(None, |cx| cell(cx, &command, None)).into_string();
        assert!(!html.contains("<form"));
    }

    #[test]
    fn no_markup_carries_an_inline_style() {
        let screen = Screen {
            module: paapeos_core::model::Module::Media,
            title: "Media".to_string(),
            blocks: vec![
                Block::Cards {
                    title: "Libraries".to_string(),
                    style: CardStyle::Poster,
                    cards: vec![Card {
                        title: "Films".to_string(),
                        ..Card::default()
                    }],
                },
                Block::Table {
                    title: String::new(),
                    note: None,
                    columns: vec![Column::text("Name"), Column::text("Use")],
                    rows: vec![vec![
                        Cell::text("disk"),
                        Cell::Meter {
                            percent: 91.0,
                            label: "Use".to_string(),
                            limit: Some(90.0),
                            usual: None,
                        },
                    ]],
                },
            ],
        };
        let html = with_cx(None, |cx| super::screen(cx, &screen)).into_string();
        assert!(!html.contains("style="), "{html}");
        assert!(html.contains("class=\"poster hue-"));
        assert!(
            html.contains("high"),
            "the band is written, not only coloured"
        );
    }

    #[test]
    fn a_progress_meter_never_names_or_colours_an_alarm() {
        let progress = Cell::Meter {
            percent: 100.0,
            label: "Progress".to_string(),
            limit: None,
            usual: None,
        };
        let html = with_cx(None, |cx| cell(cx, &progress, None)).into_string();
        assert!(!html.contains("high") && !html.contains("medium"), "{html}");
        assert!(!html.contains("band"), "{html}");
        assert!(html.contains("100%"), "{html}");
    }

    #[test]
    fn a_card_draws_an_image_only_of_this_server() {
        let draw = |image: Option<&str>| {
            let item = Card {
                title: "Tetris".to_string(),
                image: image.map(str::to_string),
                ..Card::default()
            };
            let panel = with_cx(None, |cx| panel(cx, &item)).into_string();
            (poster(&item).into_string(), panel)
        };
        let hue = hue_class("Tetris");
        let icon = crate::shell::icons::tile_of(&crate::shell::icons::for_name("Tetris"), "Tetris")
            .into_string();
        let bare = (
            format!(
                "<div class=\"poster {hue}\">{icon}<span class=\"poster-name\">Tetris</span></div>"
            ),
            "<article class=\"card\"><header class=\"card-head\"><h3>Tetris</h3></header></article>"
                .to_string(),
        );
        assert!(!bare.0.contains("poster-mono"));
        assert_eq!(draw(None), bare);
        assert_eq!(draw(Some("https://example.org/a.png")), bare);
        assert_eq!(draw(Some("//example.org/a.png")), bare);
        let known = Card {
            title: "Plex".to_string(),
            ..Card::default()
        };
        let html = poster(&known).into_string();
        assert!(html.contains("/shell/logos/plex.svg"), "{html}");
        assert!(!html.contains(">P<"), "{html}");
        let (poster, panel) = draw(Some("/api/v1/games/games/7/cover"));
        let image = |class: &str| {
            format!(
                "<img class=\"{class}\" src=\"/api/v1/games/games/7/cover\" alt=\"\" \
                 loading=\"lazy\" decoding=\"async\">"
            )
        };
        assert_eq!(
            poster,
            // The picture stands in the place of the icon, not over it.
            bare.0
                .replace(&icon, "")
                .replace(&format!("poster {hue}"), &format!("poster {hue} has-art"))
                .replace(
                    "<span class=\"poster-name\"",
                    &format!("{}<span class=\"poster-name\"", image("poster-art"))
                )
        );
        assert_eq!(
            panel,
            bare.1
                .replace("<header", &format!("{}<header", image("card-art")))
        );
    }

    fn sample_form(error: Option<&str>) -> Block {
        use paapeos_core::presentation::ui::{Choice, Field};
        let mut name = Field::new("name", "Name", FieldKind::Text);
        name.required = true;
        name.value = "<b>build</b>".to_string();
        name.hint = Some("What people call it".to_string());
        name.error = error.map(str::to_string);
        name.group = Some("What runs".to_string());
        let mut args = Field::new("args", "Arguments", FieldKind::Lines);
        args.value = "all\ninstall".to_string();
        args.group = Some("What runs".to_string());
        let memory = Field::new(
            "memory",
            "Memory",
            FieldKind::Number {
                min: Some(1),
                max: Some(64),
            },
        );
        let mut retry = Field::new(
            "retry",
            "Retry",
            FieldKind::Choice {
                options: vec![
                    Choice::new("never", "Never"),
                    Choice::new("idempotent", "Safe to repeat"),
                ],
            },
        );
        retry.value = "idempotent".to_string();
        let mut key = Field::new("key", "", FieldKind::Hidden);
        key.value = "k-1".to_string();
        Block::Form {
            title: "New task".to_string(),
            note: Some("Runs on a machine of the pool".to_string()),
            command: Command::SubmitTask,
            fields: vec![name, args, memory, retry, key],
            submit: "Submit".to_string(),
            error: error.map(|_| "Refused".to_string()),
        }
    }

    #[test]
    fn a_form_posts_its_command_and_fields_with_the_sessions_token() {
        let html = with_cx(Some("token"), |cx| block(cx, &sample_form(None))).into_string();
        assert!(html.contains("<form class=\"form\" method=\"post\" action=\"/actions/command\">"));
        assert!(html.contains("name=\"csrf\" value=\"token\""));
        assert!(html
            .contains("name=\"command\" value=\"{&quot;action&quot;:&quot;submit_task&quot;}\""));
        assert!(html.contains("<fieldset><legend>What runs</legend>"));
        assert!(html.contains("<label for=\"field-name\">Name</label>"));
        assert!(
            html.contains("value=\"&lt;b&gt;build&lt;/b&gt;\""),
            "values are escaped"
        );
        assert!(html.contains("aria-describedby=\"field-name-hint\""));
        assert!(html.contains("required"));
        assert!(html.contains(">all\ninstall</textarea>"));
        assert!(html.contains("type=\"number\""));
        assert!(html.contains("min=\"1\" max=\"64\""));
        // Two short choices are buttons.
        assert!(html.contains("<legend>Retry</legend>"), "{html}");
        assert!(html.contains(
            "<input type=\"radio\" name=\"retry\" value=\"idempotent\" checked><span>Safe to repeat</span>"
        ));
        assert!(!html.contains("<select") && !html.contains("enctype"));
        assert!(html.contains("<input type=\"hidden\" name=\"key\" value=\"k-1\">"));
        assert!(html.contains("<button type=\"submit\" class=\"button primary\">Submit</button>"));
        assert!(!html.contains("aria-invalid"));
        assert!(!html.contains("style="));
    }

    fn drawn(field: Field) -> String {
        let form = Block::Form {
            title: String::new(),
            note: None,
            command: Command::call("app.a.b", serde_json::json!({})),
            fields: vec![field],
            submit: "Send".into(),
            error: None,
        };
        with_cx(Some("token"), |cx| block(cx, &form)).into_string()
    }

    fn choice(count: usize, label: &str) -> Field {
        let options = (0..count).map(|n| Choice::new(n.to_string(), format!("{label}{n}")));
        let options = options.collect();
        Field::new("p.a", "Which", FieldKind::Choice { options })
    }

    #[test]
    fn a_few_short_choices_are_buttons_and_the_rest_a_list() {
        for (count, label, buttons) in [
            (3, "One ", true),
            (8, "One ", true),
            (9, "One ", false),
            (2, "Twenty four characters..", false),
        ] {
            let html = drawn(choice(count, label));
            assert_eq!(html.contains("type=\"radio\""), buttons, "{count} {label}");
            assert_eq!(html.contains("<select"), !buttons, "{count} {label}");
        }
        // One that may be left out has a way to say so; one that must be
        // given has none, and nothing is chosen for the person.
        let mut must = choice(3, "One ");
        assert_eq!(drawn(must.clone()).matches("type=\"radio\"").count(), 4);
        must.required = true;
        let html = drawn(must.clone());
        assert_eq!(html.matches("type=\"radio\"").count(), 3);
        assert!(!html.contains(" checked"), "{html}");
        must.error = Some("Pick one".into());
        let html = drawn(must);
        assert!(html.contains("aria-invalid=\"true\" aria-describedby=\"field-p.a-error\""));
    }

    #[test]
    fn a_field_shown_with_a_value_of_another_has_what_the_stylesheet_hides_it_by() {
        use paapeos_core::presentation::ui::FieldWhen;
        let options = |values: &[&str]| -> Vec<Choice> {
            values.iter().map(|one| Choice::new(*one, *one)).collect()
        };
        let form = |fields: Vec<Field>| {
            let form = Block::Form {
                title: String::new(),
                note: None,
                command: Command::call("app.a.b", serde_json::json!({})),
                fields,
                submit: "Send".into(),
                error: None,
            };
            with_cx(Some("token"), |cx| block(cx, &form)).into_string()
        };
        let repeat = |values: &[&str]| {
            let kind = FieldKind::Choice {
                options: options(values),
            };
            let mut repeat = Field::new("p.repeat", "Repeat", kind);
            repeat.required = true;
            repeat
        };
        let weekly = FieldWhen {
            field: "p.repeat".into(),
            is: vec!["weekly".into()],
        };
        let kind = FieldKind::Many {
            options: options(&["mon", "wed"]),
        };
        let mut days = Field::new("p.days", "Days", kind);
        days.when = Some(weekly.clone());
        let mut until = Field::new("p.until", "Until", FieldKind::Text);
        until.required = true;
        until.when = Some(weekly);

        // The option that shows them names their marks, and no other does.
        let fields = vec![repeat(&["never", "weekly"]), days.clone(), until.clone()];
        let html = form(fields);
        assert!(
            html.contains("value=\"weekly\" required data-shows=\"w0 w1\">"),
            "{html}"
        );
        assert!(html.contains("value=\"never\" required>"), "{html}");
        assert!(html.contains("<div class=\"when w0\"><fieldset class=\"many\">"));
        assert!(html.contains("<div class=\"when w1\"><div class=\"field\">"));
        // What is not shown cannot be filled in: the server asks for it.
        assert!(!html.contains("spellcheck=\"false\" required"), "{html}");
        // The same in a list.
        let long: Vec<String> = (0..8).map(|n| format!("n{n}")).collect();
        let mut values: Vec<&str> = long.iter().map(String::as_str).collect();
        values.push("weekly");
        let html = form(vec![repeat(&values), days.clone(), until]);
        assert!(
            html.contains("<option value=\"weekly\" data-shows=\"w0 w1\">weekly</option>"),
            "{html}"
        );
        assert!(html.contains("<option value=\"n0\">n0</option>"), "{html}");
        // Without the field it depends on there is nothing to hide it by.
        assert!(!form(vec![days]).contains("class=\"when"));
        // The stylesheet has a rule for each mark.
        let style = include_str!("../assets/app.css");
        for nth in 0..WHEN_MARKS {
            assert!(style.contains(&format!("[data-shows~=\"w{nth}\"]:checked)) .w{nth}")));
        }
    }

    #[test]
    fn a_day_and_a_number_have_their_inputs_and_a_file_its_form() {
        let mut day = Field::new(
            "p.day",
            "Day",
            FieldKind::Date {
                min: Some("2027-01-01".into()),
                max: None,
            },
        );
        day.value = "2027-01-31".into();
        let html = drawn(day);
        assert!(
            html.contains("type=\"date\" min=\"2027-01-01\" value=\"2027-01-31\""),
            "{html}"
        );
        let weight = |min: Option<&str>| {
            let kind = FieldKind::Decimal {
                min: min.map(str::to_string),
                max: None,
                places: 1,
                step: Some("0.1".into()),
                unit: Some("kg".into()),
            };
            Field::new("p.w", "Weight", kind)
        };
        let html = drawn(weight(None));
        assert!(html.contains("inputmode=\"decimal\""), "{html}");
        assert!(html.contains("aria-labelledby=\"field-p.w-label field-p.w-unit\""));
        assert!(html.contains("<span id=\"field-p.w-unit\" class=\"unit\">kg</span>"));
        // A telephone's keys for numbers have no minus.
        assert!(drawn(weight(Some("-5"))).contains("inputmode=\"text\""));
        // With the reader's mark; what is no number stays as it was typed.
        for (typed, shown) in [("70.5", "70,5"), ("1.234,5", "1.234,5"), ("7,", "7,")] {
            let mut one = weight(None);
            one.value = typed.into();
            let html = with_cx_in(Lang::Pt, None, |cx| {
                field(cx, std::slice::from_ref(&one), &one, false)
            });
            let html = html.into_string();
            assert!(html.contains(&format!("value=\"{shown}\"")), "{html}");
        }
        for (code, sign) in [("BRL", "R$"), ("CHF", "CHF")] {
            let kind = FieldKind::Amount {
                currency: code.into(),
                min: None,
                max: None,
                places: 2,
            };
            let html = drawn(Field::new("p.m", "Price", kind));
            assert!(
                html.contains(&format!("class=\"unit\">{sign}</span><input")),
                "{html}"
            );
        }
        let kind = FieldKind::File {
            kinds: vec![FileKind::Pdf],
            max_bytes: 1024,
            camera: false,
        };
        let paper = Field::new("p.f", "Paper", kind);
        // Also as the main button of a screen, whose form stands apart.
        let main = Block::Form {
            title: String::new(),
            note: None,
            command: Command::call("app.a.b", serde_json::json!({})),
            fields: vec![paper.clone()],
            submit: "Send".into(),
            error: None,
        };
        let main = with_cx(Some("token"), |cx| main_button(cx, &main)).unwrap();
        let stands = main.0.expect("the form").into_string();
        assert!(
            stands.contains("enctype=\"multipart/form-data\""),
            "{stands}"
        );
        let html = drawn(paper);
        assert!(html.contains("enctype=\"multipart/form-data\""), "{html}");
        assert!(
            html.contains("type=\"file\" accept=\"application/pdf\""),
            "{html}"
        );
    }

    #[test]
    fn a_private_picture_is_a_cover_until_the_page_is_asked_for_it() {
        let path = "/api/v1/apps/installed/a/pictures/scan-1";
        let card = |private: bool| Card {
            title: "Scan".into(),
            image: (!private).then(|| path.to_string()),
            picture: Some(Picture {
                id: None,
                path: Some(path.into()),
                alt: "The sheet".into(),
                private,
            }),
            ..Card::default()
        };
        let draw = |card: &Card, at: &str| {
            let asked = crate::views::Asked::of(at);
            crate::views::ASKED
                .sync_scope(asked, || with_cx(None, |cx| panel(cx, card)).into_string())
        };
        let html = draw(&card(false), "/apps");
        assert!(
            html.contains(&format!("src=\"{path}\" alt=\"The sheet\"")),
            "{html}"
        );
        let html = draw(&card(true), "/apps?a=1");
        assert!(!html.contains(path) && !html.contains("<img"), "{html}");
        assert!(html.contains("aria-label=\"Covered picture: The sheet\""));
        assert!(
            html.contains("href=\"/apps?a=1&amp;shown=a.scan-1\""),
            "{html}"
        );
        let html = draw(&card(true), "/apps?a=1&shown=a.scan-1");
        assert!(html.contains(&format!("src=\"{path}\"")), "{html}");
        assert!(html.contains("href=\"/apps?a=1\">Cover</a>"), "{html}");
        // Another one's name uncovers nothing, nor the same of another app.
        for other in ["a.scan-12", "scan-1", "b.scan-1"] {
            let html = draw(&card(true), &format!("/apps?shown={other}"));
            assert!(!html.contains("<img"), "{other}: {html}");
        }
    }

    #[test]
    fn a_search_is_a_get_that_keeps_what_its_place_already_says() {
        let mut search = Field::new("search", "Name", FieldKind::Text);
        search.value = "zelda".to_string();
        let form = Block::Form {
            title: String::new(),
            note: None,
            command: Command::Open {
                target: Box::new(Target::GameLibrary {
                    search: Some("old".to_string()),
                    platform: Some("snes & \"más\" + 1%".to_string()),
                    favourites: true,
                    playable: false,
                    offset: None,
                }),
            },
            fields: vec![search],
            submit: "Search".to_string(),
            error: None,
        };
        // Reading takes no session, so there is no token to send.
        let html = with_cx(None, |cx| block(cx, &form)).into_string();
        assert!(html.contains("method=\"get\" action=\"/games/library\""));
        assert!(!html.contains("csrf"), "{html}");
        let hidden =
            "<input type=\"hidden\" name=\"platform\" value=\"snes &amp; &quot;más&quot; + 1%\">\
                      <input type=\"hidden\" name=\"favourites\" value=\"true\">";
        assert!(html.contains(hidden), "{html}");
        assert_eq!(html.matches("name=\"search\"").count(), 1, "{html}");
        assert!(html.contains("value=\"zelda\"") && !html.contains("old"));
    }

    #[test]
    fn a_refused_form_says_why_next_to_each_field() {
        let html = with_cx(Some("token"), |cx| {
            block(cx, &sample_form(Some("Too long")))
        })
        .into_string();
        assert!(html.contains("class=\"field invalid\""));
        assert!(html.contains("aria-invalid=\"true\""));
        assert!(html.contains("aria-describedby=\"field-name-hint field-name-error\""));
        assert!(html.contains("id=\"field-name-error\" class=\"field-error\""));
        assert!(html.contains("Too long"));
        let refused = "class=\"notice-inline failed\" role=\"alert\"";
        assert!(html.contains(refused));
        // The page opens on the first field that is wrong, below that some
        // are.
        assert_eq!(html.matches(" autofocus").count(), 1, "{html}");
        let at = |html: &str, what: &str| html.find(what).expect("there");
        assert!(at(&html, refused) < at(&html, "id=\"field-name\""));

        // What is said of the whole form is read above its button.
        let mut form = sample_form(None);
        if let Block::Form { error, .. } = &mut form {
            *error = Some("Not today".to_string());
        }
        let html = with_cx(Some("token"), |cx| block(cx, &form)).into_string();
        assert!(!html.contains("autofocus"));
        let (last, said) = (at(&html, "name=\"retry\""), at(&html, "Not today"));
        assert!(last < said && said < at(&html, "form-actions"), "{html}");
    }

    #[test]
    fn a_form_without_a_session_is_a_link_to_sign_in() {
        let html = with_cx(None, |cx| block(cx, &sample_form(None))).into_string();
        assert!(!html.contains("<form"));
        assert!(html.contains("href=\"/login\""));
    }

    #[test]
    fn a_log_marks_each_stream_and_escapes_what_programs_wrote() {
        let line = |stream: Stream, text: &str| LogLine {
            stream,
            text: text.to_string(),
        };
        let html = with_cx(None, |cx| {
            block(
                cx,
                &Block::Log {
                    title: "Output".to_string(),
                    note: None,
                    lines: vec![
                        line(Stream::Output, "<script>alert(1)</script>"),
                        line(Stream::Error, "warning"),
                        line(Stream::System, "killed"),
                        line(Stream::Unknown, "newer"),
                    ],
                },
            )
        })
        .into_string();
        assert!(html.contains("<pre class=\"log\" tabindex=\"0\" aria-label=\"Output\">"));
        assert!(!html.contains("<script>"));
        assert!(html.contains("<span class=\"line err\">warning</span>"));
        assert!(html.contains("<span class=\"line sys\">killed</span>"));
        assert!(html.contains("<span class=\"line\">newer</span>"));
        let empty = with_cx(None, |cx| {
            block(
                cx,
                &Block::Log {
                    title: "Output".to_string(),
                    note: None,
                    lines: Vec::new(),
                },
            )
        })
        .into_string();
        assert!(empty.contains("class=\"nil\""));
    }

    #[test]
    fn targets_lead_to_their_pages_and_an_unknown_one_is_plain_text() {
        use paapeos_core::pool::TaskId;
        use paapeos_core::presentation::ui::Target;
        let open = |target: Target| {
            with_cx(None, |cx| {
                cell(
                    cx,
                    &Cell::Open {
                        text: "#7 build".to_string(),
                        target,
                    },
                    None,
                )
            })
            .into_string()
        };
        assert_eq!(
            open(Target::Task { task: TaskId(7) }),
            "<a href=\"/pool/tasks/7\">#7 build</a>"
        );
        assert_eq!(open(Target::Unknown), "#7 build");
        let card = |target: Option<Target>| Card {
            title: "Enrol".to_string(),
            module: Some(paapeos_core::model::Module::Pool),
            target,
            ..Card::default()
        };
        assert_eq!(
            href(&card(Some(Target::EnrolmentForm))).as_deref(),
            Some("/pool/enrol")
        );
        assert_eq!(
            href(&card(Some(Target::TaskForm))).as_deref(),
            Some("/pool/tasks/new")
        );
        assert_eq!(href(&card(Some(Target::Unknown))).as_deref(), Some("/pool"));
        assert_eq!(href(&card(None)).as_deref(), Some("/pool"));
        let mut with_url = card(Some(Target::TaskForm));
        with_url.url = Some("https://example.org/".to_string());
        assert_eq!(href(&with_url).as_deref(), Some("https://example.org/"));
    }

    #[test]
    fn pool_buttons_name_what_they_act_on_before_they_post() {
        use paapeos_core::pool::{MachineId, TaskId};
        let button = |command: Command| {
            with_cx(Some("token"), |cx| {
                cell(
                    cx,
                    &Cell::Command {
                        label: "Go".to_string(),
                        command,
                    },
                    Some("builder"),
                )
            })
            .into_string()
        };
        let cancel = button(Command::CancelTask { task: TaskId(7) });
        assert!(cancel.contains("Cancel task #7?"));
        assert!(cancel.contains("action=\"/actions/command\""));
        assert!(cancel.contains("{&quot;action&quot;:&quot;cancel_task&quot;,&quot;task&quot;:7}"));
        assert!(cancel.contains("aria-label=\"Go builder\""));
        assert!(button(Command::RetryTask { task: TaskId(7) }).contains("Run task #7 again?"));
        let drain = button(Command::DrainMachine {
            machine: MachineId(2),
            drain: true,
        });
        assert!(drain.contains("Drain builder?"));
        assert!(drain.contains("button danger small"));
        let resume = button(Command::DrainMachine {
            machine: MachineId(2),
            drain: false,
        });
        assert!(resume.contains("class=\"button small\""));
        // An action this build does not know is its label, without a button.
        assert_eq!(button(Command::Unknown), "Go");
        // Without a session there is nothing to press.
        let none = with_cx(None, |cx| {
            cell(
                cx,
                &Cell::Command {
                    label: "Go".to_string(),
                    command: Command::CancelTask { task: TaskId(7) },
                },
                None,
            )
        })
        .into_string();
        assert!(!none.contains("<form"));
    }

    #[test]
    fn code_to_copy_has_a_button_that_waits_for_the_script() {
        let html = with_cx(None, |cx| copyable(cx, "paapeos-agent join")).into_string();
        assert!(html.contains("<div class=\"code-box\"><pre><code>paapeos-agent join</code></pre>"));
        assert!(html.contains(
            "<button type=\"button\" class=\"chip copy\" data-copy data-done=\"Copied\" hidden>"
        ));
        assert!(html.contains("<span aria-live=\"polite\">Copy</span>"));
    }
}

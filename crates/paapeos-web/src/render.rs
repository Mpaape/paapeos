//! The generic renderer: draws a `Screen`, the blocks the kernel built,
//! already translated. It names no module and no service, so a new service,
//! adapter or module needs no change here.

use crate::icons::icon;
use crate::views::{hue_class, layout, meter, monogram, page_head, sparkline, usage_bar, Ctx};
use maud::{html, Markup};
use paapeos_core::model::Health;
use paapeos_core::presentation::ui::{Block, Card, CardStyle, Cell, Command, Screen, Tone};

fn status_pill(health: Health, label: &str) -> Markup {
    html! {
        span class=(format!("pill {}", health.slug())) { (label) }
    }
}

/// A command as a button that opens a confirmation, and a form inside it
/// that posts to its route with the session's CSRF token. No script: the
/// confirmation is a `<details>` element. Without a session (a token-only
/// client) there is nothing to draw.
fn command(cx: &Ctx, label: &str, command: &Command) -> Markup {
    let Some(csrf) = cx.csrf() else {
        return html! { "–" };
    };
    match command {
        Command::RestartWorkload {
            kind,
            namespace,
            name,
        } => {
            let target = format!("{namespace}/{name}");
            let question = cx.t("action.confirm").replace("{target}", &target);
            html! {
                details class="confirm" {
                    summary class="button danger small" aria-label=(format!("{label} {target}")) {
                        (icon("restart")) span { (label) }
                    }
                    div class="confirm-pop" role="group" aria-label=(question) {
                        p class="confirm-title" { (question) }
                        p class="hint" { (cx.t("action.confirm_hint")) }
                        form method="post" action="/actions/restart" {
                            input type="hidden" name="csrf" value=(csrf);
                            input type="hidden" name="kind" value=(kind.as_str());
                            input type="hidden" name="namespace" value=(namespace);
                            input type="hidden" name="name" value=(name);
                            button type="submit" class="button danger" { (cx.t("action.confirm_yes")) }
                        }
                    }
                }
            }
        }
        _ => html! { "–" },
    }
}

fn cell(cx: &Ctx, cell: &Cell) -> Markup {
    match cell {
        Cell::Text { text } => html! { (text) },
        Cell::Code { text } => html! { code { (text) } },
        Cell::Link { text, url } => html! {
            a href=(url) rel="noopener noreferrer" { (text) }
        },
        Cell::Status { health, label } => status_pill(*health, label),
        Cell::Meter { percent, .. } => usage_bar(cx, Some(*percent)),
        Cell::Tags { tags } => html! {
            span class="tags" {
                @for tag in tags { span class="tag" { (tag) } }
            }
        },
        Cell::Warning { text } => html! { span class="missing" { (icon("alert")) (text) } },
        Cell::Command {
            label,
            command: wanted,
        } => command(cx, label, wanted),
        Cell::Trend { points, label } => sparkline(points, label),
        // An empty cell, or a kind of cell this front end does not know yet.
        _ => html! { span class="nil" { "–" } },
    }
}

fn cell_class(cell: &Cell, numeric: bool) -> Option<&'static str> {
    match cell {
        Cell::Meter { .. } => Some("wide"),
        Cell::Command { .. } => Some("act"),
        _ if numeric => Some("num"),
        _ => None,
    }
}

/// Where a card leads: its own address, or the page of the module it names.
fn href(card: &Card) -> Option<String> {
    card.url.clone().or_else(|| {
        card.module
            .map(|module| crate::routes::page_path(module).to_string())
    })
}

fn poster(card: &Card) -> Markup {
    let inner = html! {
        span class="poster-mono" aria-hidden="true" { (monogram(&card.title)) }
        @if let Some(eyebrow) = &card.eyebrow { span class="poster-kind" { (eyebrow) } }
        span class="poster-name" { (card.title) }
        @if let Some(subtitle) = &card.subtitle { span class="poster-host" { (subtitle) } }
        @if let Some(status) = &card.status { (status_pill(status.health, &status.label)) }
    };
    let class = format!("poster {}", hue_class(&card.title));
    html! {
        @match &href(card) {
            Some(url) => { a class=(class) href=(url) rel="noopener noreferrer" { (inner) } },
            None => { div class=(class) { (inner) } },
        }
    }
}

fn panel(cx: &Ctx, card: &Card) -> Markup {
    html! {
        article class="card" {
            header class="card-head" {
                h3 {
                    @match &href(card) {
                        Some(url) => { a href=(url) rel="noopener noreferrer" { (card.title) } },
                        None => { (card.title) },
                    }
                }
                @if let Some(status) = &card.status { (status_pill(status.health, &status.label)) }
            }
            @if let Some(eyebrow) = &card.eyebrow { p class="card-kind" { (eyebrow) } }
            @if let Some(subtitle) = &card.subtitle { p { (subtitle) } }
            @for line in &card.lines { p { (line) } }
            @if !card.meters.is_empty() {
                div class="meters" {
                    @for item in &card.meters { (meter(cx, &item.label, item.percent)) }
                }
            }
            @if let Some(footer) = &card.footer { p class="card-foot" { (footer) } }
            @if let Some(action) = &card.action {
                p { a class="button" href=(action.url) rel="noopener noreferrer" { (action.label) } }
            }
        }
    }
}

fn alert(card: &Card) -> Markup {
    let class = match &card.status {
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
        }
    };
    html! {
        @match &href(card) {
            Some(url) => { a class=(class) href=(url) { (inner) } },
            None => { article class=(class) { (inner) } },
        }
    }
}

fn heading(title: &str) -> Markup {
    html! {
        @if !title.is_empty() { h2 { (title) } }
    }
}

fn notice(
    title: &str,
    tone: Tone,
    text: &str,
    detail: Option<&String>,
    code: Option<&String>,
) -> Markup {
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
                    @if let Some(code) = code { pre { code { (code) } } }
                }
            }
        }
    }
}

fn block(cx: &Ctx, block: &Block) -> Markup {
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
        } => html! {
            section class="shelf" {
                (heading(title))
                @if let Some(note) = note { p class="note" { (note) } }
                div class="table-wrap" {
                    table class="stack" {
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
                                        @if index == 0 {
                                            th scope="row" { (cell(cx, item)) }
                                        } @else {
                                            td class=[cell_class(item, columns.get(index).is_some_and(|column| column.numeric))]
                                                data-label=[label] { (cell(cx, item)) }
                                        }
                                    }
                                }
                            }
                        }
                    }
                }
            }
        },
        Block::Cards {
            title,
            style,
            cards,
        } => html! {
            section class="shelf" {
                (heading(title))
                div class=(match style { CardStyle::Poster => "posters", CardStyle::Alert => "alerts", _ => "grid" }) {
                    @for item in cards {
                        @match style {
                            CardStyle::Poster => { (poster(item)) },
                            CardStyle::Panel => { (panel(cx, item)) },
                            CardStyle::Alert => { (alert(item)) },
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
        } => notice(title, *tone, text, detail.as_ref(), code.as_ref()),
        // A kind of block this front end does not know yet draws nothing.
        _ => html! {},
    }
}

/// Draws any screen. A screen that opens with a hero needs no page heading.
pub fn screen(cx: &Ctx, screen: &Screen) -> Markup {
    let has_hero = matches!(screen.blocks.first(), Some(Block::Hero { .. }));
    let body = html! {
        @if !has_hero { (page_head(&screen.title, Some(screen.module))) }
        @for item in &screen.blocks { (block(cx, item)) }
    };
    layout(cx, &screen.title, body)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::auth::{AuthMode, Caller, Via};
    use crate::prefs::{Prefs, Theme};
    use paapeos_core::presentation::i18n::{I18n, Lang};
    use paapeos_core::presentation::ui::{Column, Status};

    fn with_cx<R>(csrf: Option<&str>, run: impl FnOnce(&Ctx) -> R) -> R {
        let i18n = I18n::load().unwrap();
        let caller = Caller {
            principal: None,
            via: Via::Nothing,
            csrf: csrf.map(str::to_string),
            mode: AuthMode::Open,
            machine: None,
        };
        let cx = Ctx {
            lang: Lang::En,
            i18n: &i18n,
            title: "paapeOS",
            version: "test",
            refresh_seconds: 30,
            prefs: Prefs {
                theme: Theme::Auto,
                refresh_off: false,
                reduced_motion: false,
            },
            active: None,
            caller: &caller,
        };
        run(&cx)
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
    fn text_from_services_is_escaped() {
        let html = with_cx(None, |cx| cell(cx, &Cell::text("<script>x</script>"))).into_string();
        assert!(!html.contains("<script>"));
    }

    #[test]
    fn an_alert_card_carries_its_severity_and_a_failed_notice_is_announced() {
        let html = alert(&Card {
            title: "Disk".to_string(),
            status: Some(Status {
                health: Health::Down,
                label: "critical".to_string(),
            }),
            ..Card::default()
        })
        .into_string();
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
    }

    #[test]
    fn a_restart_asks_for_confirmation_and_needs_a_session() {
        let command = Cell::Command {
            label: "Restart".to_string(),
            command: Command::RestartWorkload {
                kind: paapeos_core::model::WorkloadKind::Deployment,
                namespace: "web".to_string(),
                name: "blog".to_string(),
            },
        };
        let html = with_cx(Some("token"), |cx| cell(cx, &command)).into_string();
        assert!(html.contains("<details class=\"confirm\">"));
        assert!(html.contains("Restart web/blog?"));
        assert!(html.contains("name=\"csrf\" value=\"token\""));
        let html = with_cx(None, |cx| cell(cx, &command)).into_string();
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
}

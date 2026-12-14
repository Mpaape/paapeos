//! The generic renderer: draws a `Screen`, the blocks the kernel built,
//! already translated. It names no module and no service, so a new service,
//! adapter or module needs no change here.

use crate::views::{hue, layout, meter, monogram, page_head, usage_bar, Ctx};
use maud::{html, Markup};
use paapeos_core::model::Health;
use paapeos_core::presentation::ui::{Block, Card, CardStyle, Cell, Command, Screen, Tone};

fn status_pill(health: Health, label: &str) -> Markup {
    html! {
        span class=(format!("pill {}", health.slug())) { (label) }
    }
}

/// A command as a form that posts to its route with the session's CSRF
/// token. Without a session (a token-only client) there is nothing to draw.
fn command(label: &str, command: &Command, csrf: Option<&str>) -> Markup {
    let Some(csrf) = csrf else {
        return html! { "–" };
    };
    match command {
        Command::RestartWorkload {
            kind,
            namespace,
            name,
        } => html! {
            form method="post" action="/actions/restart" class="inline" {
                input type="hidden" name="csrf" value=(csrf);
                input type="hidden" name="kind" value=(kind.as_str());
                input type="hidden" name="namespace" value=(namespace);
                input type="hidden" name="name" value=(name);
                button type="submit" class="button danger" aria-label=(format!("{label} {namespace}/{name}")) { (label) }
            }
        },
        _ => html! { "–" },
    }
}

fn cell(cell: &Cell, csrf: Option<&str>) -> Markup {
    match cell {
        Cell::Text { text } => html! { (text) },
        Cell::Code { text } => html! { code { (text) } },
        Cell::Link { text, url } => html! {
            a href=(url) rel="noopener noreferrer" { (text) }
        },
        Cell::Status { health, label } => status_pill(*health, label),
        Cell::Meter { percent, label } => usage_bar(label, Some(*percent)),
        Cell::Tags { tags } => html! {
            span class="tags" {
                @for tag in tags { span class="tag" { (tag) } }
            }
        },
        Cell::Warning { text } => html! { span class="missing" { (text) } },
        Cell::Command {
            label,
            command: wanted,
        } => command(label, wanted, csrf),
        // An empty cell, or a kind of cell this front end does not know yet.
        _ => html! { "–" },
    }
}

fn cell_class(cell: &Cell, numeric: bool) -> Option<&'static str> {
    match cell {
        Cell::Meter { .. } => Some("wide"),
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
    let accent = format!("--hue:{}", hue(&card.title));
    html! {
        @match &href(card) {
            Some(url) => { a class="poster" href=(url) rel="noopener noreferrer" style=(accent) { (inner) } },
            None => { div class="poster" style=(accent) { (inner) } },
        }
    }
}

fn panel(card: &Card) -> Markup {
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
            @if let Some(subtitle) = &card.subtitle { p { (subtitle) } }
            @for line in &card.lines { p { (line) } }
            @if !card.meters.is_empty() {
                div class="meters" {
                    @for item in &card.meters { (meter(&item.label, item.percent)) }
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
        @if let Some(eyebrow) = &card.eyebrow { span class="attention-kind" { (eyebrow) } }
        strong { (card.title) }
        @if let Some(subtitle) = &card.subtitle { span class="attention-detail" { (subtitle) } }
        @for line in &card.lines { span class="attention-detail" { (line) } }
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

fn block(block: &Block, csrf: Option<&str>) -> Markup {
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
                        @for fact in facts { li { strong { (fact.value) } " " (fact.label) } }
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
                @if let Some(note) = note { p class="card-foot" { (note) } }
                div class="table-wrap" {
                    table {
                        thead { tr {
                            @for column in columns {
                                th scope="col" class=[column.numeric.then_some("num")] { (column.label) }
                            }
                        } }
                        tbody {
                            @for row in rows {
                                tr {
                                    @for (index, item) in row.iter().enumerate() {
                                        @if index == 0 {
                                            th scope="row" { (cell(item, csrf)) }
                                        } @else {
                                            td class=[cell_class(item, columns.get(index).is_some_and(|column| column.numeric))] { (cell(item, csrf)) }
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
                div class=(if *style == CardStyle::Poster { "posters" } else { "grid" }) {
                    @for item in cards {
                        @match style {
                            CardStyle::Poster => { (poster(item)) },
                            CardStyle::Panel => { (panel(item)) },
                            CardStyle::Alert => { (alert(item)) },
                            _ => { (panel(item)) },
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
        } => {
            let class = match tone {
                Tone::Failed => "empty failed",
                Tone::Good => "empty good",
                _ => "empty",
            };
            let strong = matches!(tone, Tone::NotConfigured | Tone::Failed);
            html! {
                section class="shelf" {
                    (heading(title))
                    div class=(class) role=[(*tone == Tone::Failed).then_some("alert")] {
                        p class=[strong.then_some("empty-title")] { (text) }
                        @if let Some(detail) = detail { p { (detail) } }
                        @if let Some(code) = code { pre { code { (code) } } }
                    }
                }
            }
        }
        // A kind of block this front end does not know yet draws nothing.
        _ => html! {},
    }
}

/// Draws any screen. A screen that opens with a hero needs no page heading.
pub fn screen(cx: &Ctx, screen: &Screen) -> Markup {
    let has_hero = matches!(screen.blocks.first(), Some(Block::Hero { .. }));
    let body = html! {
        @if !has_hero { (page_head(&screen.title)) }
        @for item in &screen.blocks { (block(item, cx.csrf())) }
    };
    layout(cx, &screen.title, body)
}

#[cfg(test)]
mod tests {
    use super::*;
    use paapeos_core::presentation::ui::{Column, Status};

    #[test]
    fn a_table_is_drawn_from_its_cells_alone() {
        let html = block(
            &Block::Table {
                title: "Things".to_string(),
                note: Some("How to read it".to_string()),
                columns: vec![Column::text("Name"), Column::number("Count")],
                rows: vec![vec![
                    Cell::link("One", Some("http://one.test")),
                    Cell::text("7"),
                ]],
            },
            None,
        )
        .into_string();
        assert!(html.contains("<h2>Things</h2>"));
        assert!(html.contains("How to read it"));
        assert!(html.contains("<a href=\"http://one.test\""));
        assert!(html.contains("<td class=\"num\">7</td>"));
    }

    #[test]
    fn text_from_services_is_escaped() {
        let html = cell(&Cell::text("<script>x</script>"), None).into_string();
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
        let html = block(
            &Block::Notice {
                title: String::new(),
                tone: Tone::Failed,
                text: "Could not load".to_string(),
                detail: None,
                code: Some("timed out".to_string()),
            },
            None,
        )
        .into_string();
        assert!(html.contains("role=\"alert\""));
        assert!(!html.contains("<h2>"));
    }
}

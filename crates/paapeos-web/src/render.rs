//! The generic renderer: draws a `Screen`, the blocks the kernel built,
//! already translated. It names no module and no service, so a new service,
//! adapter or module needs no change here.

use crate::views::{hue, layout, meter, monogram, page_head, usage_bar, Ctx};
use maud::{html, Markup};
use paapeos_core::model::Health;
use paapeos_core::ui::{Block, Card, CardStyle, Cell, Screen, Tone};

fn status_pill(health: Health, label: &str) -> Markup {
    html! {
        span class=(format!("pill {}", health.slug())) { (label) }
    }
}

fn cell(cell: &Cell) -> Markup {
    match cell {
        Cell::Text { text } => html! { (text) },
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
        Cell::Empty => html! { "–" },
    }
}

fn card(style: CardStyle, card: &Card) -> Markup {
    let inner = html! {
        @if style == CardStyle::Poster {
            span class="poster-mono" aria-hidden="true" { (monogram(&card.title)) }
            @if let Some(eyebrow) = &card.eyebrow { span class="poster-kind" { (eyebrow) } }
            span class="poster-name" { (card.title) }
            @if let Some(detail) = &card.detail { span class="poster-host" { (detail) } }
            @if let Some(status) = &card.status { (status_pill(status.health, &status.label)) }
        } @else {
            @if let Some(eyebrow) = &card.eyebrow { span class="attention-kind" { (eyebrow) } }
            span class="card-head" {
                strong { (card.title) }
                @if let Some(status) = &card.status { (status_pill(status.health, &status.label)) }
            }
            @if let Some(detail) = &card.detail { span class="attention-detail" { (detail) } }
            @if !card.meters.is_empty() {
                span class="meters" {
                    @for item in &card.meters { (meter(&item.label, item.percent)) }
                }
            }
            @if let Some(footer) = &card.footer { span class="card-foot" { (footer) } }
        }
    };
    let class = match (style, &card.status) {
        (CardStyle::Poster, _) => "poster".to_string(),
        (CardStyle::Alert, Some(status)) => format!("card attention {}", status.health.slug()),
        (CardStyle::Alert, None) => "card attention".to_string(),
        (CardStyle::Panel, _) => "card".to_string(),
    };
    let accent = format!("--hue:{}", hue(&card.title));
    html! {
        @match &card.url {
            Some(url) => { a class=(class) href=(url) rel="noopener noreferrer" style=(accent) { (inner) } },
            None => { div class=(class) style=(accent) { (inner) } },
        }
    }
}

fn block(block: &Block) -> Markup {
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
            columns,
            rows,
        } => html! {
            section class="shelf" {
                h2 { (title) }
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
                                            th scope="row" { (cell(item)) }
                                        } @else {
                                            td class=[columns.get(index).is_some_and(|column| column.numeric).then_some("num")] { (cell(item)) }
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
                h2 { (title) }
                div class=(if *style == CardStyle::Poster { "posters" } else { "grid" }) {
                    @for item in cards { (card(*style, item)) }
                }
            }
        },
        Block::Notice {
            title,
            tone,
            text,
            code,
        } => html! {
            section class="shelf" {
                h2 { (title) }
                div class=(if *tone == Tone::Failed { "empty failed" } else { "empty" }) role=[(*tone == Tone::Failed).then_some("alert")] {
                    p class="empty-title" { (text) }
                    @if let Some(code) = code { pre { code { (code) } } }
                }
            }
        },
    }
}

/// Draws any screen. A screen that opens with a hero needs no page heading.
pub fn screen(cx: &Ctx, screen: &Screen) -> Markup {
    let has_hero = matches!(screen.blocks.first(), Some(Block::Hero { .. }));
    let body = html! {
        @if !has_hero { (page_head(&screen.title)) }
        @for item in &screen.blocks { (block(item)) }
    };
    layout(cx, &screen.title, body)
}

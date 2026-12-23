//! Reading what an app sends as untrusted data (ADR 14).
//!
//! An app's answer is parsed here, never trusted: each block is read on
//! its own (one broken block becomes a notice, not a broken screen), only
//! the block types the widget declares are kept, every list and text is
//! cut to its limit, control characters are removed, any address that is
//! not `http` or `https` becomes plain text, and every command, form,
//! internal target or module link an app sends is dropped: an app shows
//! data, it never puts a button of the core on a screen.

use paapeos_core::apps::{is_web_url, BlockKind};
use paapeos_core::presentation::chart::{Chart, Words};
use paapeos_core::presentation::ui::{
    Action, Block, Card, CardStyle, Cell, ChartStyle, Column, Fact, Meter, Series, Status, Tone,
};
use serde_json::Value;

/// The most bytes of a screen read from an app.
pub const SCREEN_MAX_BYTES: usize = 256 * 1024;
/// The most blocks a screen keeps.
pub const BLOCKS_MAX: usize = 32;
/// The most rows a table keeps.
pub const ROWS_MAX: usize = 200;
/// The most columns a table keeps.
pub const COLUMNS_MAX: usize = 16;
/// The most cards a block keeps.
pub const CARDS_MAX: usize = 64;
/// The most bytes of one text.
pub const TEXT_MAX_BYTES: usize = 2048;
/// The most facts of a hero, lines or meters of a card, tags of a cell.
pub const SMALL_LIST_MAX: usize = 16;
/// The most points of a trend.
pub const POINTS_MAX: usize = 64;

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

/// As [`clean`], cut at `max` bytes.
#[must_use]
pub fn clean_to(text: &str, max: usize) -> String {
    let mut out = String::with_capacity(text.len().min(max));
    for c in text.chars() {
        // Invisible direction marks would let an app show text reversed or
        // reordered (a spoofed file name): they are dropped.
        if paapeos_core::sections::is_hidden_format(c) {
            continue;
        }
        let c = if c.is_control() { ' ' } else { c };
        if out.len() + c.len_utf8() > max.saturating_sub('…'.len_utf8()) {
            out.push('…');
            return out;
        }
        out.push(c);
    }
    out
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

fn kind_of(block: &Block) -> Option<BlockKind> {
    match block {
        Block::Hero { .. } => Some(BlockKind::Hero),
        Block::Table { .. } => Some(BlockKind::Table),
        Block::Cards { .. } => Some(BlockKind::Cards),
        Block::Notice { .. } => Some(BlockKind::Notice),
        Block::Chart { .. } => Some(BlockKind::Chart),
        _ => None,
    }
}

fn cell(cell: Cell) -> Cell {
    match cell {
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
        Cell::Meter { percent, label } => Cell::Meter {
            percent: clamp_percent(percent),
            label: clean(&label),
        },
        Cell::Tags { tags } => Cell::Tags {
            tags: tags
                .iter()
                .take(SMALL_LIST_MAX)
                .map(|tag| clean_to(tag, 128))
                .collect(),
        },
        Cell::Warning { text } => Cell::Warning { text: clean(&text) },
        // An app never puts a command of the core or a page of the core on
        // a screen: what it showed as such is read as its text.
        Cell::Open { text, .. } => Cell::Text { text: clean(&text) },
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

fn card(card: Card) -> Card {
    Card {
        title: clean(&card.title),
        eyebrow: card.eyebrow.as_deref().map(clean),
        subtitle: card.subtitle.as_deref().map(clean),
        lines: card
            .lines
            .iter()
            .take(SMALL_LIST_MAX)
            .map(|l| clean(l))
            .collect(),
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
            })
            .collect(),
        footer: card.footer.as_deref().map(clean),
        url: card.url.as_deref().and_then(web),
        module: None,
        target: None,
        action: card.action.and_then(|action| {
            web(&action.url).map(|url| Action {
                label: clean_to(&action.label, 120),
                url,
            })
        }),
        // An app has no picture served by paapeOS to point at.
        image: None,
    }
}

/// One block, cleaned; `None` when its type is not allowed.
fn block(block: Block, allowed: &[BlockKind], tx: Words<'_>) -> Option<Block> {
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
            Block::Table {
                title: clean(&title),
                note: note.as_deref().map(clean),
                rows: rows
                    .into_iter()
                    .take(ROWS_MAX)
                    .map(|row| {
                        let mut row: Vec<Cell> = row.into_iter().take(width).map(cell).collect();
                        row.resize(width, Cell::Empty);
                        row
                    })
                    .collect(),
                columns,
            }
        }
        Block::Cards {
            title,
            style,
            cards,
        } => Block::Cards {
            title: clean(&title),
            style: match style {
                CardStyle::Unknown => CardStyle::Panel,
                known => known,
            },
            cards: cards.into_iter().take(CARDS_MAX).map(card).collect(),
        },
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
        Block::Chart {
            title,
            note,
            unit,
            style,
            start,
            step,
            series,
            summary,
        } => Chart {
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
                })
                .collect(),
            summary: clean(&summary),
        }
        .block(tx),
        _ => return None,
    })
}

/// Why an app's answer could not be read at all.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Unreadable(pub String);

/// The blocks of an app's screen answer, cleaned and limited, keeping only
/// the `allowed` types. A block that cannot be read is replaced by a
/// notice saying so (`broken` is its text, in the reader's language). A
/// chart without a summary has one written with `tx`.
///
/// # Errors
///
/// [`Unreadable`] when the answer is larger than [`SCREEN_MAX_BYTES`] or is
/// not a JSON object with a list of blocks.
pub fn screen_blocks(
    bytes: &[u8],
    allowed: &[BlockKind],
    broken: &str,
    tx: Words<'_>,
) -> Result<Vec<Block>, Unreadable> {
    if bytes.len() > SCREEN_MAX_BYTES {
        return Err(Unreadable(format!(
            "the answer is larger than {SCREEN_MAX_BYTES} bytes"
        )));
    }
    let not_a_screen = |why: &str| Unreadable(format!("the answer is not a screen: {why}"));
    // Only `blocks` is read: the module, the title and anything else an app
    // sends are the core's to set.
    let value: Value =
        serde_json::from_slice(bytes).map_err(|error| not_a_screen(&error.to_string()))?;
    let Value::Object(mut object) = value else {
        return Err(not_a_screen("not a JSON object"));
    };
    let Some(Value::Array(incoming)) = object.remove("blocks") else {
        return Err(not_a_screen("no list of blocks"));
    };
    let mut blocks = Vec::new();
    for value in incoming.into_iter().take(BLOCKS_MAX) {
        match serde_json::from_value::<Block>(value) {
            Ok(parsed) => blocks.extend(block(parsed, allowed, tx)),
            Err(_) => blocks.push(Block::Notice {
                title: String::new(),
                tone: Tone::Failed,
                text: broken.to_string(),
                detail: None,
                code: None,
            }),
        }
    }
    Ok(blocks)
}

#[cfg(test)]
mod tests {
    use super::*;
    use paapeos_core::presentation::i18n::{I18n, Lang};
    use serde_json::json;

    fn parse(bytes: &[u8], allowed: &[BlockKind], broken: &str) -> Result<Vec<Block>, Unreadable> {
        let i18n = I18n::load().unwrap();
        let tx = Words {
            i18n: &i18n,
            lang: Lang::En,
        };
        screen_blocks(bytes, allowed, broken, tx)
    }

    const ALL: [BlockKind; 5] = [
        BlockKind::Hero,
        BlockKind::Table,
        BlockKind::Cards,
        BlockKind::Notice,
        BlockKind::Chart,
    ];

    fn read(value: Value, allowed: &[BlockKind]) -> Vec<Block> {
        parse(&serde_json::to_vec(&value).unwrap(), allowed, "broken").unwrap()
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
                "action": {"label": "Go", "url": "file:///etc/passwd"}}]}]});
        let blocks = read(screen, &ALL);
        let Block::Cards { cards, style, .. } = &blocks[0] else {
            panic!("cards")
        };
        assert_eq!(*style, CardStyle::Panel);
        let card = &cards[0];
        assert!(card.url.is_none() && card.module.is_none() && card.target.is_none());
        assert!(card.action.is_none());
        assert_eq!(card.meters[0].percent, Some(100.0));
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
        assert!(parse(&bytes, &ALL, "broken").is_err());
        let mut small_rows: Vec<Value> = (0..300)
            .map(|_| json!([{"type": "text", "text": "x".repeat(500)}]))
            .collect();
        small_rows[0] = json!([{"type": "text", "text": "x".repeat(3000)}]);
        let screen = json!({"blocks": [{"type": "table", "title": "\u{0007}bell", "note": null,
            "columns": [{"label": "c", "numeric": false}], "rows": small_rows}]});
        let blocks = parse(&serde_json::to_vec(&screen).unwrap(), &ALL, "broken").unwrap();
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
            matches!(&blocks[0], Block::Notice { text, tone: Tone::Failed, .. } if text == "broken")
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
            assert!(parse(junk, &ALL, "broken").is_err(), "{junk:?}");
        }
        let deep = format!("{{\"blocks\": [{}{}]}}", "[".repeat(5000), "]".repeat(5000));
        assert!(parse(deep.as_bytes(), &ALL, "broken").is_err());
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

//! The figure of a screen and its answer on the classic pages (ADR 88): drawn
//! before the blocks, which are its list, with no script.

use crate::routes::query_value;
use crate::shell::figures::{self, Words};
use maud::{html, Html};
use paapeos_core::presentation::figure::{Figure, Measure};
use paapeos_core::presentation::ui::{Block, Fact};

/// The figure of a screen (ADR 88), with what it says in words under it.
/// `said`: the sentence of the answer, which is not written twice.
fn drawing(words: &Words, summary: &str, figure: &Figure, said: Option<&str>) -> Html {
    html! {
        figure class="figure" {
            div class="figure-box" aria-hidden="true" {
                (Html::from_already_escaped(figures::still(figure, words)))
            }
            @if said != Some(summary) { figcaption { (summary) } }
            @if let Figure::Load { measure, others, .. } = figure { (measures(words, measure, others)) }
        }
    }
}

/// The measures one may see in place of `shown`, each a link to this page
/// with it.
fn measures(words: &Words, shown: &str, others: &[Measure]) -> Html {
    html! {
        @if others.len() > 1 {
            nav class="measures" aria-label=(words.t("figure.choose_measure")) {
                @for one in others {
                    a href={ "?measure=" (query_value(&one.id)) }
                        aria-current=[(one.name == shown).then_some("true")] { (one.name) }
                }
            }
        }
    }
}

/// The hero of a screen with a figure: its answer. The first two facts are
/// values, the headline the sentence and the eyebrow the note.
fn answer(eyebrow: &str, headline: &str, facts: &[Fact]) -> Html {
    let (values, more) = facts.split_at(facts.len().min(2));
    html! {
        section class="answer" {
            @if !values.is_empty() {
                div class="answer-values" {
                    @for fact in values { p { strong { (fact.value) } " " span { (fact.label) } } }
                }
            }
            h2 { (headline) }
            @if !eyebrow.is_empty() { p class="note" { (eyebrow) } }
            @if !more.is_empty() {
                ul class="facts" {
                    @for fact in more { li { strong { (fact.value) } " " span { (fact.label) } } }
                }
            }
        }
    }
}

/// The figure of `blocks` and its answer, which stand before the rest, and
/// the rest; `None` for a screen without a figure this build knows.
pub(crate) fn figured<'a>(words: &Words, blocks: &'a [Block]) -> Option<(Html, Vec<&'a Block>)> {
    let said = blocks.iter().find_map(|block| match block {
        Block::Hero { headline, .. } => Some(headline.as_str()),
        _ => None,
    });
    let drawn = blocks.iter().find_map(|block| match block {
        Block::Figure {
            figure: Figure::Unknown,
            ..
        } => None,
        Block::Figure { summary, figure } => Some(drawing(words, summary, figure, said)),
        _ => None,
    })?;
    let hero = blocks.iter().find_map(|block| match block {
        Block::Hero {
            eyebrow,
            headline,
            facts,
            ..
        } => Some((block, answer(eyebrow, headline, facts))),
        _ => None,
    });
    let rest = blocks.iter().filter(|block| {
        !matches!(block, Block::Figure { .. })
            && !hero
                .as_ref()
                .is_some_and(|(hero, _)| std::ptr::eq(*hero, *block))
    });
    let rest = rest.collect();
    let answer = hero.map(|(_, answer)| answer);
    Some((
        html! { (drawn) @if let Some(answer) = answer { (answer) } },
        rest,
    ))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::shell::figures::tests::words;

    fn blocks(value: serde_json::Value) -> Vec<Block> {
        serde_json::from_value(value).unwrap()
    }

    fn figure() -> serde_json::Value {
        serde_json::json!({ "type": "figure", "summary": "All in order.",
            "figure": { "kind": "decks", "decks": [] } })
    }

    #[test]
    fn the_hero_is_the_answer() {
        let hero = serde_json::json!({ "type": "hero", "eyebrow": "<b>", "headline": "DNS 2 is down",
            "health": "down", "facts": [
                { "value": "57 MB/s", "label": "received" }, { "value": "6.4 MB/s", "label": "sent" },
                { "value": "9 ms", "label": "to answer" } ] });
        let blocks = blocks(serde_json::json!([figure(), hero]));
        let (head, rest) = figured(&words(), &blocks).unwrap();
        let head = head.into_string();
        assert!(rest.is_empty(), "the hero is not drawn twice");
        // Two values, the sentence, the note, and what else it counts.
        let (values, words) = head.split_once("<h2>").unwrap();
        assert_eq!(values.matches("<strong>").count(), 2, "{head}");
        assert!(words.starts_with("DNS 2 is down</h2><p class=\"note\">&lt;b&gt;</p>"));
        assert!(words.contains("<strong>9 ms</strong> <span>to answer</span>"));
        // A state is in the words, never a colour of the whole answer.
        assert!(!head.contains("down\""), "{head}");
    }

    #[test]
    fn the_list_is_one_step_behind() {
        let notice = serde_json::json!({ "type": "notice", "tone": "good", "title": "", "text": "a",
            "detail": null, "code": null });
        let hero = serde_json::json!({ "type": "hero", "eyebrow": "", "headline": "h",
            "health": "up", "facts": [] });
        // Every other block, in its order, a second hero too.
        let all = blocks(serde_json::json!([notice, figure(), hero, notice, hero]));
        let (_, rest) = figured(&words(), &all).unwrap();
        assert_eq!(rest, [&all[0], &all[3], &all[4]]);
        // No figure, or one of a newer server: the blocks are the screen.
        let newer =
            serde_json::json!({ "type": "figure", "summary": "", "figure": { "kind": "new" } });
        assert!(figured(&words(), &blocks(serde_json::json!([hero, notice]))).is_none());
        assert!(figured(&words(), &blocks(serde_json::json!([newer, hero]))).is_none());
    }
}

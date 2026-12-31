//! `paapeos study`: your own decks, adding cards, and reviewing them in the
//! terminal with SM-2 (ADR 26).

use crate::args::StudyCommand as Cli;
use crate::commands::Ctx;
use crate::render::{self, Line, Role};
use crate::text::clean;
use crate::CliError;
use paapeos_client::Client;
use paapeos_core::model::time;
use paapeos_core::presentation::format;
use paapeos_core::study::{review, CardId, DeckId, Grade};
use std::io::{IsTerminal, Write};

fn json<T: serde::Serialize>(value: &T) -> serde_json::Value {
    serde_json::to_value(value).unwrap_or_default()
}

/// A grade as typed: a word or its number.
pub(crate) fn parse_grade(text: &str) -> Option<Grade> {
    match text.trim().to_lowercase().as_str() {
        "1" | "again" => Some(Grade::Again),
        "2" | "hard" => Some(Grade::Hard),
        "3" | "good" => Some(Grade::Good),
        "4" | "easy" => Some(Grade::Easy),
        _ => None,
    }
}

fn prompt(text: &str) -> Result<String, CliError> {
    eprint!("{text}");
    std::io::stderr().flush()?;
    let mut line = String::new();
    std::io::stdin().read_line(&mut line)?;
    Ok(line)
}

/// Runs `paapeos study ...`.
pub(crate) async fn run(
    client: &Client,
    command: Option<&Cli>,
    ctx: &mut Ctx<'_>,
) -> Result<(), CliError> {
    match command {
        None => {
            if ctx.json {
                return ctx.json_value(&json(&client.study().await?));
            }
            let screen = client.study_screen().await?;
            ctx.lines(&render::screen(&screen))
        }
        Some(Cli::New { name }) => {
            let deck = client.create_deck(name).await?;
            if ctx.json {
                return ctx.json_value(&json(&deck));
            }
            let line = ctx
                .t("cli.study.deck_made")
                .replace("{id}", &deck.id.0.to_string());
            ctx.lines(&[Line::of(line, Role::Good)])
        }
        Some(Cli::Add { deck, front, back }) => {
            let card = client.add_card(DeckId(*deck), front, back).await?;
            if ctx.json {
                return ctx.json_value(&json(&card));
            }
            ctx.lines(&[Line::of(ctx.t("cli.study.card_added"), Role::Good)])
        }
        Some(Cli::Cards { deck }) => {
            let cards = client.deck_cards(DeckId(*deck)).await?;
            if ctx.json {
                return ctx.json_value(&json(&cards));
            }
            let lines: Vec<Line> = cards
                .iter()
                .map(|card| {
                    Line::of(
                        format!(
                            "{:>6}  {}  →  {}",
                            card.id.0,
                            clean(&card.front),
                            clean(&card.back)
                        ),
                        Role::Plain,
                    )
                })
                .collect();
            ctx.lines(&lines)
        }
        Some(Cli::Due { deck }) => {
            if ctx.json {
                return ctx.json_value(&json(&client.due_cards(DeckId(*deck)).await?));
            }
            let screen = client.due_screen(DeckId(*deck)).await?;
            ctx.lines(&render::screen(&screen))
        }
        Some(Cli::Answer { card, grade }) => {
            let grade =
                parse_grade(grade).ok_or_else(|| CliError::Usage(ctx.t("cli.study.grades")))?;
            let card = client.review_card(CardId(*card), grade).await?;
            if ctx.json {
                return ctx.json_value(&json(&card));
            }
            let when = format::near_day(ctx.texts.lang, time::now_unix(), card.schedule.due);
            let line = ctx.t("study.next_due").replace("{when}", &when);
            ctx.lines(&[Line::of(line, Role::Good)])
        }
        Some(Cli::Review { deck }) => {
            if !std::io::stdin().is_terminal() {
                return Err(CliError::Usage(ctx.t("cli.study.needs_tty")));
            }
            let cards = client.due_cards(DeckId(*deck)).await?;
            if cards.is_empty() {
                return ctx.lines(&[Line::of(ctx.t("study.nothing_due"), Role::Muted)]);
            }
            let total = cards.len();
            for (index, card) in cards.into_iter().enumerate() {
                let left = (total - index) as u64;
                ctx.lines(&[
                    Line::blank(),
                    Line::of(ctx.texts.count("study.due", left), Role::Muted),
                    Line::of(clean(&card.front), Role::Heading),
                ])?;
                prompt(&format!("{} ", ctx.t("study.show_answer")))?;
                ctx.lines(&[Line::of(clean(&card.back), Role::Plain)])?;
                let now = time::now_unix();
                let mut grades = Vec::new();
                for (number, grade, key) in [
                    ("1", Grade::Again, "study.grade.again"),
                    ("2", Grade::Hard, "study.grade.hard"),
                    ("3", Grade::Good, "study.grade.good"),
                    ("4", Grade::Easy, "study.grade.easy"),
                ] {
                    let due = review(&card.schedule, grade, now).due;
                    let when = format::near_day(ctx.texts.lang, now, due);
                    grades.push(Line::of(
                        format!("{number} {} · {when}", ctx.t(key)),
                        Role::Plain,
                    ));
                }
                ctx.lines(&grades)?;
                let grade = loop {
                    let typed = prompt(&format!("{} ", ctx.t("study.grade_note")))?;
                    if typed.trim().eq_ignore_ascii_case("q") {
                        return Ok(());
                    }
                    if let Some(grade) = parse_grade(&typed) {
                        break grade;
                    }
                };
                let answered = client.review_card(card.id, grade).await?;
                let when =
                    format::near_day(ctx.texts.lang, time::now_unix(), answered.schedule.due);
                let line = ctx.t("study.next_due").replace("{when}", &when);
                ctx.lines(&[Line::of(line, Role::Muted)])?;
            }
            ctx.lines(&[Line::of(ctx.t("study.done_for_now"), Role::Good)])
        }
        Some(Cli::UpdateCard { card, front, back }) => {
            let card = client.update_card(CardId(*card), front, back).await?;
            if ctx.json {
                return ctx.json_value(&json(&card));
            }
            ctx.lines(&[Line::of(ctx.t("cli.study.card_updated"), Role::Good)])
        }
        Some(Cli::DeleteDeck { deck, yes }) => {
            crate::apps::ask(ctx, *yes, ctx.t("cli.confirm.delete_deck"))?;
            client.delete_deck(DeckId(*deck)).await?;
            ctx.lines(&[Line::of(ctx.t("cli.study.deleted"), Role::Good)])
        }
        Some(Cli::DeleteCard { card, yes }) => {
            crate::apps::ask(ctx, *yes, ctx.t("cli.confirm.delete_card"))?;
            client.delete_card(CardId(*card)).await?;
            ctx.lines(&[Line::of(ctx.t("cli.study.deleted"), Role::Good)])
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn grades_read_as_words_or_numbers() {
        assert_eq!(parse_grade("3"), Some(Grade::Good));
        assert_eq!(parse_grade(" Easy\n"), Some(Grade::Easy));
        assert_eq!(parse_grade("5"), None);
    }
}

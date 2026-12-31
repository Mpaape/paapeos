//! What needs a person on the home of the television: the same reading, the
//! same count and the same words as the shell, the command line and the
//! overview (ADR 63).

use crate::draw::Band;
use crate::page::{Item, Leads, Part, Row, Shape};
use paapeos_core::api::Attention;
use paapeos_core::attention::{lines as attention_lines, Counts};
use paapeos_core::presentation::format::timestamp;
use paapeos_core::presentation::i18n::{I18n, Lang};
use serde::Deserialize;

/// The answer of `GET /api/v1/overview`, as far as the home needs it.
#[derive(Debug, Clone, Default, PartialEq, Deserialize)]
pub struct Answer {
    /// What needs a person, grouped as the server sends it.
    #[serde(default)]
    pub attention: Vec<Attention>,
}

/// The row of the home screen with what needs a person, what stopped first,
/// each line with its count and since when; `None` when all is in order.
#[must_use]
pub fn home_row(answer: &Answer, lang: Lang) -> Option<Band> {
    if answer.attention.is_empty() {
        return None;
    }
    let i18n = I18n::load().expect("the built-in locale files are valid");
    let lines = attention_lines(&answer.attention);
    let total = Counts::of(&answer.attention).total();
    let title = i18n.count(lang, "figure.state_attention", total as u64);
    let items = lines
        .iter()
        .map(|line| {
            let since = line.since().map_or_else(
                || i18n.t(lang, "attention.when_unknown").to_string(),
                |at| {
                    i18n.t(lang, "attention.since_when")
                        .replace("{when}", &timestamp(at))
                },
            );
            Item {
                title: format!("{}{}", line.text(&i18n, lang), since),
                leads: Leads::Nowhere,
                ..Item::default()
            }
        })
        .collect();
    Some(Band::Part(Part::Row(Row {
        title,
        note: None,
        shape: Shape::Line,
        items,
    })))
}

#[cfg(test)]
mod tests {
    use super::*;
    use paapeos_core::api::AttentionKind;
    use paapeos_core::model::{time, Health, Module};

    fn item(kind: AttentionKind, title: &str, severity: Health, since: Option<u64>) -> Attention {
        Attention {
            kind,
            severity,
            title: title.into(),
            detail: "https://example.org".into(),
            module: Module::Overview,
            suggestion: None,
            source: None,
            id: String::new(),
            since: since.map(time::rfc3339),
            known_until: None,
            told_by: Vec::new(),
            affects: Vec::new(),
            symptoms: Vec::new(),
        }
    }

    #[test]
    fn the_home_says_the_count_and_each_line_with_its_time() {
        let answer = Answer {
            attention: vec![
                item(AttentionKind::App, "Plex", Health::Degraded, Some(100)),
                item(AttentionKind::App, "Sonarr", Health::Degraded, Some(200)),
                item(AttentionKind::Job, "backup/night", Health::Down, Some(150)),
            ],
        };
        let Band::Part(Part::Row(row)) = home_row(&answer, Lang::Pt).expect("a row") else {
            panic!("a row");
        };
        assert_eq!(row.title, "3 pedem atenção");
        assert_eq!(row.items.len(), 2);
        assert!(row.items[0]
            .title
            .contains("A tarefa agendada backup/night falhou"));
        assert!(row.items[1].title.contains("2 aplicativos não respondem"));
        assert!(!row.items[0].title.contains("://"));
        assert_eq!(home_row(&Answer::default(), Lang::Pt), None);
    }
}

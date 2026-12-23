//! A game somebody sent to this television from a telephone or a computer
//! (ADR 50): the question on the screen, and what a yes plays. Nothing opens
//! by itself, and what is opened is what the server read where the game is.

use crate::draw::Band;
use crate::games::{Computer, Play, Power, Title};
use crate::page::{Item, Leads};
use crate::words::Tr;
use paapeos_core::games::{SentGame, SentWhat};

/// Milliseconds between two looks at what was sent.
pub const LOOK_MS: i32 = 5_000;

/// The same, for a house that has nothing to send here: one older than
/// this, or that shows no games to who is signed in.
pub const SELDOM_MS: i32 = 60_000;

/// What choosing to play it plays; `None` for a kind this build does not
/// know. A computer is asked about before it is played on.
#[must_use]
pub fn play(sent: &SentGame) -> Option<Play> {
    match &sent.what {
        SentWhat::Computer { id, name, .. } => Some(Play::Computer(Computer {
            id: id.clone(),
            name: name.clone(),
            power: Power::Unknown,
            may_wake: false,
            game: None,
        })),
        SentWhat::Title { name, address } => Some(Play::Title(Title {
            name: name.clone(),
            address: address.clone(),
        })),
        _ => None,
    }
}

/// The question over what is on the screen. Focus starts at not now, so that
/// a key pressed for what was there before opens nothing.
#[must_use]
pub fn question(sent: &SentGame, tr: Tr) -> Band {
    let game = match &sent.what {
        SentWhat::Computer {
            name,
            app: Some(app),
            ..
        } => format!("{app} ({name})"),
        SentWhat::Computer { name, .. } | SentWhat::Title { name, .. } => name.clone(),
        _ => String::new(),
    };
    let who = if sent.from.is_empty() {
        tr.somebody
    } else {
        &sent.from
    };
    let answer = |title: &str, leads| Item {
        title: title.to_owned(),
        leads,
        ..Item::default()
    };
    Band::Question {
        title: tr
            .person_sends_game
            .replace("{person}", who)
            .replace("{game}", &game),
        text: tr.play_it_here.to_owned(),
        answers: vec![
            answer(tr.not_now, Leads::Back),
            answer(tr.play, Leads::Sent),
        ],
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use paapeos_core::presentation::i18n::Lang;
    use serde_json::json;

    fn sent(what: serde_json::Value) -> SentGame {
        serde_json::from_value(json!({"id": "op-1", "from": "Ana", "what": what})).unwrap()
    }

    #[test]
    fn the_question_names_who_and_what_and_starts_at_not_now() {
        let en = crate::words::words(Lang::En);
        let steam = json!({"kind": "computer", "id": "tower", "name": "Tower", "app": "Steam"});
        let steam = sent(steam);
        let band = question(&steam, en);
        let Band::Question { title, answers, .. } = &band else {
            panic!("a question");
        };
        assert_eq!(title, "Ana sends Steam (Tower).");
        assert_eq!(band.start(), 0);
        assert_eq!(answers[0].leads, Leads::Back);
        assert_eq!(answers[1].leads, Leads::Sent);
        assert!(matches!(
            play(&steam),
            Some(Play::Computer(Computer { id, power: Power::Unknown, .. })) if id == "tower"
        ));

        let mut title = sent(json!({"kind": "title", "name": "<b>Glass</b>",
                                    "address": "https://games.example.org/rom/7"}));
        assert!(matches!(
            play(&title),
            Some(Play::Title(Title {
                address: Some(_),
                ..
            }))
        ));
        title.from.clear();
        let html = crate::draw::html(&[question(&title, en)]);
        assert!(
            html.contains("Somebody sends &lt;b&gt;Glass&lt;/b&gt;."),
            "{html}"
        );
        // What a newer server may send is asked about by nobody.
        assert_eq!(play(&sent(json!({"kind": "future"}))), None);
    }
}

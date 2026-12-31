//! Settings, "Sign-in for applications" (ADR 85): how each application of
//! `[forward_auth.apps]` stands, drawn, and the lines each proxy needs.

use super::screen;
use crate::screens::Texts;
use crate::sign_in::{Of, SignIn};
use paapeos_core::exposure::reach::SignInState;
use paapeos_core::model::{Health, Module};
use paapeos_core::presentation::ui::{Block, Card, CardStyle, Fact, Screen, Status, Tone};
use paapeos_core::settings::SettingsPart;
use std::collections::BTreeMap;

/// The applications a reverse proxy asks this server about, how each
/// stands, and the lines each proxy needs. Nothing here changes anything:
/// the entries are written in the configuration file.
#[must_use]
pub fn sign_in(
    tx: &Texts<'_>,
    entries: &[SignIn],
    granted: &BTreeMap<String, u64>,
    lines: &[(String, String)],
    address_told: bool,
) -> Screen {
    let mut blocks = Vec::new();
    if entries.is_empty() {
        blocks.push(Block::Notice {
            title: String::new(),
            tone: Tone::NotConfigured,
            text: tx.t("settings.forward.empty"),
            detail: None,
            code: None,
        });
    } else {
        blocks.push(standing(tx, entries));
        // What asks for somebody comes first.
        let mut shown: Vec<&SignIn> = entries.iter().collect();
        shown.sort_by_key(|entry| match entry.state {
            SignInState::Beside => 0,
            SignInState::Required => 2,
            _ => 1,
        });
        blocks.push(Block::Cards {
            title: String::new(),
            style: CardStyle::Row,
            cards: shown
                .into_iter()
                .map(|entry| sign_in_row(tx, entry, granted.get(&entry.id).copied()))
                .collect(),
        });
    }
    if !lines.is_empty() {
        let hint = if address_told {
            "settings.forward.asked_at"
        } else {
            "settings.forward.ask_hint"
        };
        blocks.push(Block::Notice {
            title: tx.t("settings.forward.proxy"),
            tone: Tone::Empty,
            text: tx.t(hint),
            detail: None,
            code: None,
        });
        for (name, text) in lines {
            blocks.push(Block::Notice {
                title: name.clone(),
                tone: Tone::Empty,
                text: tx.t("settings.forward.copy"),
                detail: None,
                code: Some(text.clone()),
            });
        }
    }
    screen(tx, Module::Overview, Some(SettingsPart::SignIn), blocks)
}

/// How the applications stand as a whole: the sentence is of the worst.
fn standing(tx: &Texts<'_>, entries: &[SignIn]) -> Block {
    let states = [
        SignInState::Beside,
        SignInState::Unknown,
        SignInState::Required,
    ];
    let counted: Vec<(SignInState, usize)> = states
        .into_iter()
        .map(|state| (state, entries.iter().filter(|e| e.state == state).count()))
        .filter(|(_, count)| *count > 0)
        .collect();
    let (worst, count) = counted
        .first()
        .copied()
        .unwrap_or((SignInState::Unknown, entries.len()));
    let headline = format!("settings.forward.count.{}", worst.slug());
    Block::Hero {
        eyebrow: tx.t("settings.part.sign_in"),
        headline: tx.count(&headline, u64::try_from(count).unwrap_or(u64::MAX)),
        health: sign_in_health(worst),
        facts: counted
            .iter()
            .map(|(state, count)| Fact {
                value: count.to_string(),
                label: tx.t(&format!("forward.state.{}", state.slug())),
            })
            .collect(),
    }
}

/// One application: its way in drawn at its side, and what is so in words.
fn sign_in_row(tx: &Texts<'_>, entry: &SignIn, granted: Option<u64>) -> Card {
    let (state, sentence) = crate::sign_in::words(tx.i18n, tx.lang, &entry.mark());
    let (rule, id) = match &entry.of {
        Of::Link(slug) => ("forward.of.link", slug),
        Of::Service(id) => ("forward.of.service", id),
        Of::App(id) => ("forward.of.app", id),
    };
    let rule = tx.t(rule).replace("{id}", id);
    let inside = entry
        .inside
        .as_ref()
        .map(|own| crate::screens::security::in_cluster(tx, &own.address, own.alone));
    let users = granted.map(|count| tx.count("settings.forward.granted", count));
    let icon = paapeos_core::presentation::icons::icon_name(id).map(str::to_string);
    let headers = entry
        .identity_headers
        .then(|| tx.t("settings.forward.headers"));
    let skip = (!entry.skip.is_empty()).then(|| {
        tx.t("settings.forward.skip")
            .replace("{paths}", &entry.skip.join(", "))
    });
    Card {
        title: entry.name.clone(),
        subtitle: entry.host.clone(),
        status: Some(Status {
            health: sign_in_health(entry.state),
            label: state,
        }),
        lines: [sentence, inside, users, headers, skip]
            .into_iter()
            .flatten()
            .collect(),
        footer: Some(rule),
        icon,
        image: Some(format!("/assets/sign-in-{}.svg", entry.state.slug())),
        ..Card::default()
    }
}

/// Open on the network asks for attention; nothing has stopped.
fn sign_in_health(state: SignInState) -> Health {
    match state {
        SignInState::Required => Health::Up,
        SignInState::Beside => Health::Degraded,
        _ => Health::Unknown,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use paapeos_core::presentation::i18n::{I18n, Lang};

    fn entry(id: &str, state: SignInState) -> SignIn {
        let open = state == SignInState::Beside;
        SignIn {
            id: id.into(),
            name: id.to_uppercase(),
            host: Some(format!("{id}.home.example.org")),
            state,
            address: open.then(|| "http://192.0.2.21:8080".to_string()),
            by_route: false,
            asked: true,
            direct: false,
            inside: None,
            identity_headers: open,
            skip: if open {
                vec!["/api".into()]
            } else {
                Vec::new()
            },
            of: Of::Link(id.into()),
            to_act_on: true,
        }
    }

    fn blocks(entries: &[SignIn]) -> Vec<Block> {
        let i18n = I18n::load().unwrap();
        let tx = Texts {
            i18n: &i18n,
            lang: Lang::En,
            site: "Lab",
            adapters: &[],
            caller: None,
            asker: &paapeos_core::people::NOBODY,
        };
        let granted = BTreeMap::from([("notes".to_string(), 2)]);
        sign_in(&tx, entries, &granted, &[], false).blocks
    }

    /// The worst is the answer and comes first, each application with the
    /// drawing of its own state.
    #[test]
    fn what_is_open_is_said_first_and_drawn() {
        let shown = blocks(&[
            entry("wiki", SignInState::Required),
            entry("journal", SignInState::Unknown),
            entry("notes", SignInState::Beside),
        ]);
        let [Block::Hero {
            headline,
            health,
            facts,
            ..
        }, Block::Cards { style, cards, .. }] = &shown[..]
        else {
            panic!("{shown:?}");
        };
        assert_eq!(headline, "1 application is open on the network");
        assert_eq!(*health, Health::Degraded);
        assert_eq!(facts.len(), 3);
        assert_eq!(*style, CardStyle::Row);
        let drawn: Vec<_> = cards.iter().filter_map(Card::own_image).collect();
        assert_eq!(
            drawn,
            [
                "/assets/sign-in-beside.svg",
                "/assets/sign-in-unknown.svg",
                "/assets/sign-in-required.svg"
            ]
        );
        assert_eq!(
            cards[0].lines,
            [
                "http://192.0.2.21:8080 answers without sign-in.",
                "2 users may open it",
                "Sends the user's name to the application",
                "Without sign-in: /api"
            ]
        );
        assert!(cards[2].lines.is_empty(), "{:?}", cards[2]);
    }

    #[test]
    fn nothing_open_and_nothing_unseen_is_in_order() {
        let shown = blocks(&[entry("wiki", SignInState::Required)]);
        let Block::Hero {
            headline, health, ..
        } = &shown[0]
        else {
            panic!("{shown:?}");
        };
        assert_eq!(headline, "1 application requires sign-in");
        assert_eq!(*health, Health::Up);
    }
}

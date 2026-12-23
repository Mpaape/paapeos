//! This television: who is signed in, the address of the house, the version,
//! and signing out. It is the one place that shows the address.
//!
//! The half that asks the server is `web/this_tv.rs`.

use crate::catalog::Tr;
use crate::draw::{Band, Facts};
use crate::nav::Whoami;
use crate::page::{Item, Leads, Part, Row, Shape};
use paapeos_core::credentials::holder;
use paapeos_core::model::Role;
use paapeos_core::session::SessionList;
use paapeos_core::Section;

/// What the television knows of itself.
#[derive(Debug, Clone, Copy, Default)]
pub struct About<'a> {
    /// Who the server says is signed in, once it did.
    pub who: Option<&'a Whoami>,
    /// Whether the television holds a credential, which it can give up.
    pub signed_in: bool,
    /// The address of the house.
    pub house: Option<&'a str>,
    /// The version of the application.
    pub version: &'a str,
}

fn button(title: &str, leads: Leads) -> Item {
    Item {
        title: title.to_owned(),
        leads,
        ..Item::default()
    }
}

/// The place; with the question over it once signing out was chosen
/// (`asking`), whose first answer is to stay.
#[must_use]
pub fn place(tv: &About<'_>, asking: bool, tr: Tr) -> Vec<Band> {
    let mut card = Facts::default();
    let person = tv.who.filter(|who| who.signed_in);
    if let Some((who, name)) = person.and_then(|who| Some((who, who.name.as_deref()?))) {
        // An approved device signs in as `person/device`.
        card.name = holder(name).to_owned();
        card.note = if who.role == Some(Role::Operator) {
            tr(
                "Signed in on this television, and looks after the house",
                "Entrou nesta TV e cuida da casa",
            )
        } else {
            tr("Signed in on this television", "Entrou nesta TV")
        }
        .to_owned();
    }
    if let Some(house) = tv.house {
        let name = tr("The house's address", "Endereço da casa");
        card.facts.push((name.to_owned(), house.to_owned()));
    }
    let version = format!("paapeOS {}", tv.version);
    card.facts
        .push((tr("Version", "Versão").to_owned(), version));

    let out = tr("Sign out of this television", "Sair desta TV");
    if !tv.signed_in {
        return vec![Band::Facts(card)];
    }
    if !asking {
        let row = Row {
            title: String::new(),
            note: None,
            shape: Shape::Panel,
            items: vec![button(out, Leads::SignOut)],
        };
        return vec![Band::Facts(card), Band::Part(Part::Row(row))];
    }
    card.chosen = Some(out.to_owned());
    let question = Band::Question {
        title: tr("Sign out of this television?", "Sair desta TV?").to_owned(),
        text: tr(
            "To use paapeOS here again, somebody of the house will have to approve this \
             television from a phone.",
            "Para usar o paapeOS aqui de novo, alguém da casa vai precisar aprovar esta TV \
             pelo celular.",
        )
        .to_owned(),
        answers: vec![
            button(tr("Stay", "Ficar"), Leads::Back),
            button(tr("Sign out", "Sair"), Leads::SignOut),
        ],
    };
    vec![Band::Facts(card), question]
}

/// Which of the sessions the server lists is this television's own.
#[must_use]
pub fn own_session(list: &SessionList) -> Option<&str> {
    let Section::Ready(sessions) = &list.sessions else {
        return None;
    };
    sessions
        .iter()
        .find(|session| session.current)
        .map(|session| session.id.as_str())
}

/// What is said once the television forgot its credential; `ended` when the
/// house ended the session too.
#[must_use]
pub fn signed_out(ended: bool, tr: Tr) -> &'static str {
    if ended {
        tr("This television is signed out.", "Esta TV saiu do paapeOS.")
    } else {
        tr(
            "This television is signed out, but the house could not be told. Whoever looks \
             after it can remove this television under Devices.",
            "Esta TV saiu, mas não deu para avisar a casa. Quem cuida dela pode remover esta \
             TV em Dispositivos.",
        )
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::draw::lengths;

    fn en(en: &'static str, _: &'static str) -> &'static str {
        en
    }

    fn who(role: Role) -> Whoami {
        Whoami {
            signed_in: true,
            name: Some("ana/paapeOS television".into()),
            role: Some(role),
        }
    }

    fn about(who: Option<&Whoami>) -> About<'_> {
        About {
            who,
            signed_in: true,
            house: Some("https://paapeos.example.org"),
            version: "1.2.3",
        }
    }

    fn card(bands: &[Band]) -> &Facts {
        match &bands[0] {
            Band::Facts(facts) => facts,
            other => panic!("{other:?}"),
        }
    }

    #[test]
    fn it_says_who_where_and_which_version() {
        let operator = who(Role::Operator);
        let bands = place(&about(Some(&operator)), false, en);
        let facts = card(&bands);
        assert_eq!(facts.name, "ana", "the person, not the device");
        assert!(facts.note.contains("looks after the house"));
        assert_eq!(
            facts.facts,
            [
                (
                    "The house's address".to_owned(),
                    "https://paapeos.example.org".to_owned()
                ),
                ("Version".to_owned(), "paapeOS 1.2.3".to_owned()),
            ]
        );
        assert_eq!(lengths(&bands), [0, 1]);
        let member = who(Role::Member);
        let bands = place(&about(Some(&member)), false, en);
        assert_eq!(card(&bands).note, "Signed in on this television");
    }

    #[test]
    fn signing_out_is_a_question_that_starts_at_staying() {
        let bands = place(&about(None), true, en);
        assert_eq!(lengths(&bands), [0, 2]);
        assert!(card(&bands).chosen.is_some());
        let Band::Question { answers, .. } = &bands[1] else {
            panic!("{bands:?}");
        };
        assert_eq!(answers[0].leads, Leads::Back);
        assert_eq!(answers[1].leads, Leads::SignOut);
    }

    #[test]
    fn nobody_signed_in_is_no_name_and_nothing_to_sign_out_of() {
        let open = Whoami::default();
        let tv = About {
            who: Some(&open),
            version: "1.2.3",
            ..About::default()
        };
        for asking in [false, true] {
            let bands = place(&tv, asking, en);
            assert_eq!(bands.len(), 1, "{bands:?}");
            assert_eq!(card(&bands).name, "");
            assert_eq!(card(&bands).facts.len(), 1, "no house is no address");
        }
    }

    #[test]
    fn its_own_session_is_the_one_marked_current() {
        let list = |current: bool| -> SessionList {
            serde_json::from_value(serde_json::json!({
                "persistent": true,
                "sessions": {"state": "ready", "data": [
                    {"id": "aa", "name": "ana", "role": "viewer", "kind": "browser",
                     "device": "Phone", "approved_from": null, "reads": [], "remember": true,
                     "created_at": "2026-12-14T18:00:00Z",
                     "last_used_at": "2026-12-15T08:10:00Z",
                     "expires_at": "2027-01-14T08:10:00Z", "current": false},
                    {"id": "bb", "name": "ana", "role": "viewer", "kind": "device",
                     "device": "Television", "approved_from": null, "reads": [],
                     "remember": true, "created_at": "2026-12-14T18:00:00Z",
                     "last_used_at": "2026-12-15T08:10:00Z",
                     "expires_at": "2027-01-14T08:10:00Z", "current": current}]}
            }))
            .expect("the answer")
        };
        assert_eq!(own_session(&list(true)), Some("bb"));
        assert_eq!(own_session(&list(false)), None);
        assert_ne!(signed_out(true, en), signed_out(false, en));
    }
}

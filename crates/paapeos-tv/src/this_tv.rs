//! This television: who is signed in and under which name it is, the address
//! of the house, the language, the version, and signing out. It is the one
//! place that shows the address.
//!
//! The half that asks the server is `web/this_tv.rs`.

use crate::draw::{Band, Facts};
use crate::nav::Whoami;
use crate::page::{Item, Leads, Part, Row, Shape};
use crate::words::Tr;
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
    /// Whether that address was written on this television, and so can be
    /// changed here.
    pub chosen_here: bool,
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
    // Said only once the server did: until then nothing is known.
    let nobody = !tv.signed_in && tv.who.is_some_and(Whoami::nobody);
    if let Some((who, name)) = person.and_then(|who| Some((who, who.name.as_deref()?))) {
        // An approved device signs in as `person/device`.
        card.lead = tr.who_is_signed_in.to_owned();
        card.name = holder(name).to_owned();
        card.note = match who.role {
            Some(Role::Operator) => tr.looks_after_the_house,
            Some(Role::Member) => tr.lives_in_the_house,
            Some(Role::Viewer) => tr.only_watches_along,
            _ => "",
        }
        .to_owned();
        if let Some((_, called)) = name.split_once('/') {
            card.called = tr.this_tv_is_called.replace("{name}", called);
        }
    }
    card.quiet.extend(tv.house.map(str::to_owned));
    card.quiet.push(tr.own_language.to_owned());
    card.quiet.push(format!("paapeOS {}", tv.version));

    let out = tr.sign_out_of_this_television;
    let with = |card: Facts, action: Option<Item>| {
        let change = button(tr.change_the_address, Leads::House);
        let items: Vec<Item> = action
            .into_iter()
            .chain(tv.chosen_here.then_some(change))
            .collect();
        let mut bands = vec![Band::Facts(card)];
        if !items.is_empty() {
            bands.push(Band::Part(Part::Row(Row {
                title: String::new(),
                note: None,
                shape: Shape::Panel,
                items,
            })));
        }
        bands
    };
    if nobody && tv.house.is_some() {
        card.note = tr.nobody_signed_in.to_owned();
        return with(card, Some(button(tr.sign_in, Leads::SignIn)));
    }
    if !tv.signed_in {
        return with(card, None);
    }
    if !asking {
        return with(card, Some(button(out, Leads::SignOut)));
    }
    card.chosen = Some(out.to_owned());
    let question = Band::Question {
        title: tr.sign_out_of_this_television_too.to_owned(),
        text: tr.to_use_paapeos_here_again_somebody.to_owned(),
        answers: vec![
            button(tr.stay, Leads::Back),
            button(tr.sign_out, Leads::SignOut),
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
        tr.signed_out
    } else {
        tr.signed_out_untold
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::draw::lengths;
    use paapeos_core::presentation::i18n::Lang;

    #[allow(non_upper_case_globals)]
    const en: Tr = crate::words::words(Lang::En);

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
            chosen_here: false,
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
    fn it_says_who_in_words_under_which_name_and_where() {
        let operator = who(Role::Operator);
        let bands = place(&about(Some(&operator)), false, en);
        let facts = card(&bands);
        assert_eq!(facts.lead, "Who is signed in on this TV");
        assert_eq!(facts.name, "ana", "the person, not the device");
        assert_eq!(facts.note, "Looks after the house");
        assert_eq!(facts.called, "Name of this TV: paapeOS television");
        assert_eq!(
            facts.quiet,
            ["https://paapeos.example.org", "English", "paapeOS 1.2.3"]
        );
        assert_eq!(lengths(&bands), [0, 1]);
        for (role, words) in [
            (Role::Member, "Lives in the house"),
            (Role::Viewer, "Only watches along"),
        ] {
            let who = who(role);
            assert_eq!(card(&place(&about(Some(&who)), false, en)).note, words);
        }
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
            assert_eq!(card(&bands).quiet.len(), 2, "no house is no address");
        }
    }

    #[test]
    fn nobody_signed_in_is_said_with_the_way_in_once_the_server_says_so() {
        let open = Whoami::default();
        let tv = |who| About {
            signed_in: false,
            ..about(who)
        };
        let bands = place(&tv(Some(&open)), false, en);
        assert_eq!(card(&bands).note, "Nobody is signed in on this television");
        assert_eq!(card(&bands).name, "");
        assert_eq!(bands[1].items()[0].leads, Leads::SignIn);
        // Not known yet, or the house does not answer.
        assert_eq!(place(&tv(None), false, en).len(), 1);
        // Somebody the house knows without a credential of the television's.
        let ana = who(Role::Operator);
        let bands = place(&tv(Some(&ana)), false, en);
        assert_eq!((card(&bands).name.as_str(), bands.len()), ("ana", 1));
    }

    #[test]
    fn an_address_written_here_can_be_changed_here_even_when_nobody_answers() {
        let operator = who(Role::Operator);
        let open = Whoami::default();
        for (who, signed_in, before) in [
            (Some(&operator), true, 1),
            (Some(&open), false, 1),
            (None, false, 0),
        ] {
            let tv = About {
                signed_in,
                chosen_here: true,
                ..about(who)
            };
            let bands = place(&tv, false, en);
            let actions = bands[1].items();
            assert_eq!(actions.len(), before + 1, "{actions:?}");
            assert_eq!(actions[before].leads, Leads::House);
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

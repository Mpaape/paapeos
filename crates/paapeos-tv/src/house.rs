//! The address of the house, written on the television itself: a package made
//! with no server in it asks for one when it starts, and **This television**
//! changes it later. The half that asks the server and keeps the address is
//! `web/house.rs`.

use crate::draw::Band;
use crate::nav::Whoami;
use crate::page::{Item, Leads, Part, Row, Shape};
use crate::settings::server;
use crate::words::Tr;

/// What an address starts with here: a person writes only the rest.
pub const SECURE: &str = "https://";

/// The longest address: a host name is at most 253 characters.
const LONGEST: usize = 270;

/// The letters, six to a row as in the search, and what an address needs
/// beside them.
const KEYS: [&str; 7] = [
    "abcdef", "ghijkl", "mnopqr", "stuvwx", "yz0123", "456789", ".-:/",
];

/// What the place knows of the television.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Kind {
    /// A Samsung television. Its web engine reaches only what the package
    /// names, so the package's own TLS worker connects, with the public
    /// authorities (ADR 47).
    Tizen,
    /// An Android television.
    Android,
    /// A browser.
    Browser,
}

/// Why the address that was written is not used.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Refusal {
    /// It is no address.
    NoAddress,
    /// Nothing answered there.
    NoAnswer,
    /// What answered is not paapeOS.
    NotPaapeos,
}

/// The address somebody wrote, as the rest of the application uses it:
/// `https://` when no scheme was written, in small letters, without the last
/// `/`.
///
/// # Examples
///
/// ```
/// use paapeos_tv::house::written;
///
/// assert_eq!(written(" Paapeos.example.org/ ").as_deref(), Some("https://paapeos.example.org"));
/// assert_eq!(written("http://192.0.2.10:8080").as_deref(), Some("http://192.0.2.10:8080"));
/// assert_eq!(written("https://"), None);
/// ```
#[must_use]
pub fn written(text: &str) -> Option<String> {
    let text = text.trim().to_ascii_lowercase();
    let whole = if text.contains("://") {
        text
    } else {
        format!("{SECURE}{text}")
    };
    // A host as it is dialled: letters, digits and what separates them.
    let plain = |byte: u8| byte.is_ascii_alphanumeric() || b".-_:[]/".contains(&byte);
    server(&whole)
        .ok()
        .filter(|address| address.len() <= LONGEST && address.bytes().all(plain))
}

/// Whether this is what `GET /healthz` of a paapeOS answers.
#[must_use]
pub fn alive(status: u16, body: &str) -> bool {
    (200..300).contains(&status) && body.trim() == "ok"
}

/// Who is signed in, when `GET /api/v1/whoami` was answered by a paapeOS. A
/// house that lets nobody in without a credential refuses the question, and
/// is a house all the same: nobody is signed in there yet.
///
/// # Examples
///
/// ```
/// use paapeos_tv::house::recognised;
///
/// let refused = recognised(401, r#"{"error":"sign in"}"#).expect("a house");
/// assert!(refused.nobody());
/// assert_eq!(recognised(404, "not found"), None);
/// ```
#[must_use]
pub fn recognised(status: u16, body: &str) -> Option<Whoami> {
    match status {
        200..=299 => serde_json::from_str(body).ok(),
        401 => serde_json::from_str::<serde_json::Value>(body)
            .ok()?
            .get("error")?
            .is_string()
            .then(Whoami::default),
        _ => None,
    }
}

/// What the field holds after a key of the place; `None` for anything else.
#[must_use]
pub fn typed(address: &str, key: &Leads) -> Option<String> {
    let mut address = address.to_owned();
    match key {
        Leads::Type(letter) => {
            if address.chars().count() < LONGEST {
                address.push(*letter);
            }
        }
        Leads::Erase => {
            address.pop();
        }
        Leads::Clear => SECURE.clone_into(&mut address),
        _ => return None,
    }
    Some(address)
}

fn keys(shape: Shape, items: Vec<Item>) -> Band {
    Band::Part(Part::Row(Row {
        title: String::new(),
        note: None,
        shape,
        items,
    }))
}

/// What is said beside the letters: what to do, or why the address written
/// is not used, and the way that needs no letters.
#[must_use]
pub fn said(kind: Kind, refused: Option<(Refusal, &str)>, tr: Tr) -> Band {
    let text = match refused {
        None => tr.write_the_address.to_owned(),
        Some((why, address)) => match why {
            Refusal::NoAddress => tr.that_is_no_address,
            Refusal::NoAnswer => tr.nothing_answers_there,
            Refusal::NotPaapeos => tr.that_is_not_paapeos,
        }
        .replace("{address}", address),
    };
    let command = match kind {
        Kind::Android => "paapeos tv pack-android --server",
        Kind::Tizen | Kind::Browser => "paapeos tv pack --server",
    };
    let mut detail = tr.the_address_can_come_inside.replace("{command}", command);
    if kind == Kind::Tizen {
        detail = format!("{} {detail}", tr.only_a_public_certificate);
    }
    Band::Message {
        title: tr.where_is_your_house.to_owned(),
        text,
        detail: Some(detail),
        wrong: refused.is_some(),
    }
}

/// The place: the field, the letters, the key that goes on, and beside them
/// what is [`said`].
#[must_use]
pub fn place(kind: Kind, refused: Option<(Refusal, &str)>, tr: Tr) -> Vec<Band> {
    let key = |title: &str, leads| Item {
        title: title.to_owned(),
        leads,
        ..Item::default()
    };
    let mut bands = vec![keys(Shape::Field, vec![key("", Leads::Search)])];
    for row in KEYS {
        let row = row
            .chars()
            .map(|letter| key(&letter.to_string(), Leads::Type(letter)))
            .collect();
        bands.push(keys(Shape::Letters, row));
    }
    let words = vec![key(tr.delete, Leads::Erase), key(tr.clear, Leads::Clear)];
    bands.push(keys(Shape::Words, words));
    bands.push(keys(Shape::Words, vec![key(tr.connect, Leads::Connect)]));
    bands.push(said(kind, refused, tr));
    bands
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::draw::lengths;
    use paapeos_core::presentation::i18n::Lang;

    #[allow(non_upper_case_globals)]
    const en: Tr = crate::words::words(Lang::En);

    fn message(band: &Band) -> (&str, &str, bool) {
        let Band::Message {
            text,
            detail,
            wrong,
            ..
        } = band
        else {
            panic!("{band:?}");
        };
        (text, detail.as_deref().unwrap_or_default(), *wrong)
    }

    #[test]
    fn an_address_is_written_as_people_write_them() {
        for (text, address) in [
            ("https://paapeos.example.org", "https://paapeos.example.org"),
            (
                "paapeos.example.org:8443",
                "https://paapeos.example.org:8443",
            ),
            ("http://192.0.2.10:8080/", "http://192.0.2.10:8080"),
            ("https://[2001:db8::1]:8443", "https://[2001:db8::1]:8443"),
        ] {
            assert_eq!(written(text).as_deref(), Some(address), "{text}");
        }
        for text in [
            "",
            "https://",
            "https:///",
            "ftp://example.org",
            "https://example.org/tv",
            "https://ana@example.org",
            "https://example.org?x",
            "https://exam ple.org",
            "https://example.org\\x",
            "https://https://example.org",
            "\"example.org\"",
        ] {
            assert_eq!(written(text), None, "{text:?}");
        }
    }

    #[test]
    fn the_keys_write_and_clearing_leaves_what_every_address_starts_with() {
        let mut address = SECURE.to_owned();
        for letter in "tv.lab".chars() {
            address = typed(&address, &Leads::Type(letter)).expect("a letter");
        }
        assert_eq!(address, "https://tv.lab");
        address = typed(&address, &Leads::Erase).expect("one less");
        assert_eq!(address, "https://tv.la");
        assert_eq!(typed(&address, &Leads::Clear).as_deref(), Some(SECURE));
        assert_eq!(typed(&address, &Leads::Connect), None);
        let long = "a".repeat(LONGEST);
        assert_eq!(typed(&long, &Leads::Type('b')), Some(long));
        // Every character an address is made of has its key.
        let all = KEYS.concat();
        for letter in "https://paapeos-2.example.org:8443".chars() {
            assert!(all.contains(letter), "{letter}");
        }
    }

    #[test]
    fn beside_the_letters_is_what_to_do_and_the_way_without_them() {
        let bands = place(Kind::Browser, None, en);
        assert_eq!(lengths(&bands), [1, 6, 6, 6, 6, 6, 6, 4, 2, 1, 0]);
        let (text, detail, wrong) = message(bands.last().expect("a sentence"));
        assert!(text.contains("paapeos.example.org") && !wrong, "{text}");
        assert!(detail.contains("paapeos tv pack --server"), "{detail}");
        assert!(!detail.contains("certificate"), "{detail}");
    }

    #[test]
    fn a_samsung_television_says_which_houses_it_reaches() {
        let band = said(Kind::Tizen, None, en);
        assert!(message(&band).1.contains("public certificate"));
        let band = said(Kind::Android, None, en);
        let (_, detail, _) = message(&band);
        assert!(detail.contains("paapeos tv pack-android --server"));
        assert!(!detail.contains("certificate"), "{detail}");
    }

    #[test]
    fn a_house_that_lets_nobody_in_is_a_house_all_the_same() {
        assert!(alive(200, "ok") && !alive(200, "<html>") && !alive(404, "ok"));
        let ana = r#"{"mode":"token","signed_in":true,"name":"Ana/Television","role":"operator"}"#;
        assert!(!recognised(200, ana).expect("somebody").nobody());
        for (status, body) in [
            (200, r#"{"mode":"open","signed_in":false}"#),
            // A house with tokens, asked with none or with one that ended.
            (401, r#"{"error":"sign in: send an API token"}"#),
        ] {
            assert!(recognised(status, body).expect("a house").nobody());
        }
        for (status, body) in [
            (200, "<html>"),
            (200, r#"{"error":"none"}"#),
            (401, "<html>sign in</html>"),
            (401, "{}"),
            (403, r#"{"error":"no"}"#),
            (404, r#"{"error":"no"}"#),
        ] {
            assert_eq!(recognised(status, body), None, "{status} {body}");
        }
    }

    #[test]
    fn each_refusal_has_its_sentence() {
        let address = "https://tv.example.org";
        for (why, says) in [
            (Refusal::NoAddress, "is not an address"),
            (
                Refusal::NoAnswer,
                "Nothing answers at https://tv.example.org",
            ),
            (Refusal::NotPaapeos, "it is not paapeOS"),
        ] {
            let band = said(Kind::Browser, Some((why, address)), en);
            let (text, _, wrong) = message(&band);
            assert!(wrong && text.contains(says), "{text}");
            assert!(!text.contains('{'), "{text}");
        }
    }
}

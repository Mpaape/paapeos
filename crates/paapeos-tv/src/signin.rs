//! The sign-in place: the digits whoever approves compares, the code as a
//! picture for a telephone's camera, and the address as the second way
//! (ADR 12, ADR 86). The server draws the picture; this says how large it is
//! shown and what stands beside it.

use crate::page::{Item, Leads};
use crate::words::Tr;
use paapeos_core::session::DeviceAuthorization;
use std::fmt::Write;

/// The picture of the code, as an image of the page.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Picture {
    /// The image as a `data:` address: never markup of the page.
    pub src: String,
    /// Its side in pixels, on a screen 1920 wide.
    pub side: u32,
}

/// A line of a sheet, with the part of it that stands out.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Line {
    /// Before what stands out, or all of the line.
    pub before: String,
    /// What stands out: a code.
    pub strong: String,
    /// After it.
    pub after: String,
}

impl Line {
    /// `sentence` with `code` in the place of its `{code}`.
    fn with(sentence: &str, code: &str) -> Line {
        let (before, after) = sentence.split_once("{code}").unwrap_or((sentence, ""));
        Line {
            before: before.to_owned(),
            strong: if before.len() == sentence.len() {
                ""
            } else {
                code
            }
            .to_owned(),
            after: after.to_owned(),
        }
    }
}

/// The sheet of the sign-in place, and the digits over it.
#[derive(Debug, Clone, PartialEq)]
pub struct Pairing {
    /// The verification code, as a person reads it, and its name for who
    /// hears the page instead.
    pub digits: Option<(String, String)>,
    /// The name of the sheet.
    pub title: String,
    /// What to do, or what happened.
    pub lines: Vec<Line>,
    /// The code as a picture; a server may send none.
    pub picture: Option<Picture>,
    /// The name of the address, and the address where a person approves.
    pub address: Option<(String, String)>,
    /// What can be done here: it holds the focus.
    pub actions: Vec<Item>,
}

/// The largest side of the picture, in pixels. Its place has 240 and is white
/// too: what goes past it is the picture's own white edge, of which more than
/// three squares stay, and the squares are larger from the sofa.
const LARGEST: u32 = 246;

/// How many times a request that nobody answered is asked again without
/// anybody at the television: five minutes each, so for an hour. Each of
/// them tells the administrators, and a television may stay on all night.
pub const RENEWALS: u32 = 12;

/// The picture of an SVG image the server drew, each of its squares a whole
/// number of pixels wide so that none is blurred. `None` for anything that
/// does not say its size.
#[must_use]
pub fn picture(svg: &str) -> Option<Picture> {
    let squares = svg.split_once("viewBox=\"0 0 ")?.1;
    let squares = squares.split_once(' ')?.0.parse::<u32>().ok()?;
    let module = LARGEST.checked_div(squares).filter(|module| *module > 0)?;
    // Everything but letters and digits escaped: no crate is worth its
    // weight in the module for this.
    let mut src = String::from("data:image/svg+xml,");
    for byte in svg.bytes() {
        if byte.is_ascii_alphanumeric() {
            src.push(char::from(byte));
        } else {
            let _ = write!(src, "%{byte:02X}");
        }
    }
    Some(Picture {
        src,
        side: squares * module,
    })
}

/// What this television asks to be approved as, and is listed as among the
/// devices: the room its package was made for, else its model. Never the name
/// of a platform it may not be.
#[must_use]
pub fn device_name(model: Option<&str>, room: Option<&str>, tr: Tr) -> String {
    let given = |text: Option<&str>| {
        text.map(str::trim)
            .filter(|text| !text.is_empty())
            .map(str::to_owned)
    };
    given(room).unwrap_or_else(|| match given(model) {
        Some(model) => tr.television_model.replace("{model}", &model),
        None => tr.television.to_owned(),
    })
}

/// Asks the server for another code.
fn again(title: &str) -> Vec<Item> {
    vec![Item {
        title: title.to_owned(),
        leads: Leads::SignIn,
        ..Item::default()
    }]
}

/// The sheet before there is a code, and while the server gives none:
/// `lines` says why.
#[must_use]
pub fn asking(lines: &[&str], tr: Tr) -> Pairing {
    Pairing {
        digits: None,
        title: tr.sign_in.to_owned(),
        lines: lines.iter().map(|line| Line::with(line, "")).collect(),
        picture: None,
        address: None,
        actions: again(tr.new_code),
    }
}

/// `uri` as a person types it: without the scheme, and without `/device`
/// when the page the address opens leads there.
fn typed(uri: &str, whole: bool) -> &str {
    let address = uri.split_once("://").map_or(uri, |(_, rest)| rest);
    let address = address.trim_end_matches('/');
    if whole {
        address
    } else {
        address.strip_suffix("/device").unwrap_or(address)
    }
}

/// The sheet while a code waits for approval.
#[must_use]
pub fn pairing(grant: &DeviceAuthorization, tr: Tr) -> Pairing {
    let picture = grant.qr_svg.as_deref().and_then(picture);
    let digits = grant.verification();
    // A server older than the verification code opens the request by the
    // short one, on the page that asks for it.
    let code = digits.as_deref().unwrap_or(&grant.user_code);
    let mut lines = Vec::new();
    if picture.is_some() {
        lines.push(Line::with(tr.read_the_qr_code, ""));
        lines.push(Line::with(tr.or_open_the_address, code));
    } else {
        lines.push(Line::with(tr.open_the_address, code));
    }
    Pairing {
        title: tr.waiting_for_approval.to_owned(),
        lines,
        picture,
        address: Some((
            tr.server.to_owned(),
            typed(&grant.verification_uri, digits.is_none()).to_owned(),
        )),
        actions: again(tr.new_code),
        digits: digits.map(|digits| {
            let name = tr.verification_code.replace("{code}", &digits);
            (digits, name)
        }),
    }
}

/// How a request ended without anybody let in.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Ended {
    /// An administrator refused it.
    Refused,
    /// Whoever approves gave another verification code.
    Mismatch,
    /// Nobody answered it in this many seconds.
    Expired(u64),
    /// The server does not take this television.
    NotTaken,
}

/// The sheet of a request that is over, with the way to ask again.
#[must_use]
pub fn ended(how: Ended, tr: Tr) -> Pairing {
    let (title, line) = match how {
        Ended::Refused => (tr.access_refused, tr.the_administrator_refused.to_owned()),
        Ended::Mismatch => (tr.access_refused, tr.the_code_does_not_match.to_owned()),
        Ended::Expired(seconds) => (
            tr.request_expired,
            tr.no_approval_in
                .replace("{minutes}", &seconds.div_ceil(60).max(1).to_string()),
        ),
        Ended::NotTaken => (
            tr.not_signed_in_yet,
            tr.the_house_did_not_accept_this.to_owned(),
        ),
    };
    Pairing {
        title: title.to_owned(),
        actions: again(tr.request_again),
        ..asking(&[&line], tr)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use paapeos_core::presentation::i18n::Lang;

    #[allow(non_upper_case_globals)]
    const en: Tr = crate::words::words(Lang::En);
    #[allow(non_upper_case_globals)]
    const pt: Tr = crate::words::words(Lang::Pt);

    fn svg(squares: u32) -> String {
        format!(r#"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 {squares} {squares}"/>"#)
    }

    fn grant(qr_svg: Option<String>) -> DeviceAuthorization {
        DeviceAuthorization {
            device_code: "secret".to_owned(),
            user_code: "BCDF-GHJK".to_owned(),
            verification_uri: "https://paapeos.example.org/device".to_owned(),
            verification_uri_complete: "https://paapeos.example.org/device?code=BCDF-GHJK"
                .to_owned(),
            expires_in: 540,
            interval: 5,
            qr_svg,
            verification_code: None,
        }
    }

    #[test]
    fn a_television_is_called_by_its_room_else_its_model() {
        let room = device_name(Some("QN55"), Some(" Living room "), en);
        assert_eq!(room, "Living room");
        assert_eq!(device_name(Some("QN55"), None, en), "Television QN55");
        assert_eq!(device_name(Some("QN55"), Some(""), pt), "Televisão QN55");
        assert_eq!(device_name(None, None, en), "Television");
        assert_eq!(device_name(Some(" "), None, pt), "Televisão");
    }

    #[test]
    fn every_square_of_the_picture_is_a_whole_number_of_pixels() {
        for (squares, side) in [(41, 246), (45, 225), (49, 245), (53, 212), (185, 185)] {
            let picture = picture(&svg(squares)).expect("a picture");
            assert_eq!(picture.side, side, "{squares}");
            assert!(picture.src.starts_with("data:image/svg+xml,%3Csvg%20xmlns"));
            assert!(
                !picture.src.contains(['<', '"', '#', ' ']),
                "{}",
                picture.src
            );
        }
        for wrong in ["", "<svg/>", &svg(0), &svg(247)] {
            assert_eq!(picture(wrong), None, "{wrong}");
        }
    }

    /// A line of a sheet, as it is read.
    fn read(line: &Line) -> String {
        format!("{}{}{}", line.before, line.strong, line.after)
    }

    #[test]
    fn the_sheet_says_the_verification_code_and_the_address_of_the_server() {
        let mut asked = grant(Some(svg(41)));
        asked.verification_code = Some("47".to_owned());
        let sheet = pairing(&asked, pt);
        assert_eq!(sheet.title, "Aguardando aprovação");
        let (digits, name) = sheet.digits.as_ref().expect("the digits");
        assert_eq!(
            (digits.as_str(), name.as_str()),
            ("47", "Código de verificação 47")
        );
        assert_eq!(
            sheet.lines.iter().map(read).collect::<Vec<_>>(),
            [
                "Leia o código QR com um celular conectado.",
                "Ou abra o endereço e informe o código 47."
            ]
        );
        assert_eq!(sheet.lines[1].strong, "47");
        let (label, address) = sheet.address.as_ref().expect("the address");
        assert_eq!(
            (label.as_str(), address.as_str()),
            ("Servidor", "paapeos.example.org")
        );
        assert_eq!(sheet.actions.len(), 1);
        assert_eq!(sheet.actions[0].title, "Gerar outro código");
        assert_eq!(sheet.actions[0].leads, Leads::SignIn);
        // Six digits, from outside the local network, are read in two groups.
        asked.verification_code = Some("482913".to_owned());
        assert_eq!(pairing(&asked, en).lines[1].strong, "482 913");
        // The secret that collects the credential is on no part of it.
        assert!(!format!("{sheet:?}").contains("secret"));
    }

    #[test]
    fn a_server_without_a_verification_code_is_signed_in_to_by_the_short_one() {
        let without = pairing(&grant(None), en);
        assert_eq!(without.digits, None);
        assert_eq!(without.picture, None);
        assert_eq!(
            without.lines.iter().map(read).collect::<Vec<_>>(),
            ["Open the address and give the code BCDF-GHJK."]
        );
        let (_, address) = without.address.expect("the address");
        assert_eq!(address, "paapeos.example.org/device");
    }

    #[test]
    fn a_request_that_ended_says_how_and_offers_another() {
        for (how, title, line) in [
            (
                Ended::Refused,
                "Acesso recusado",
                "O administrador recusou a solicitação.",
            ),
            (
                Ended::Mismatch,
                "Acesso recusado",
                "O código informado não confere.",
            ),
            (
                Ended::Expired(300),
                "Solicitação expirada",
                "Nenhuma aprovação em 5 minutos.",
            ),
        ] {
            let sheet = ended(how, pt);
            assert_eq!(sheet.title, title);
            assert_eq!(read(&sheet.lines[0]), line);
            assert_eq!(sheet.actions[0].title, "Solicitar novamente");
            assert_eq!(sheet.actions[0].leads, Leads::SignIn);
            assert!(sheet.digits.is_none() && sheet.picture.is_none());
        }
    }

    /// A television left on overnight stops telling the administrators.
    #[test]
    fn what_nobody_answers_is_asked_again_for_an_hour() {
        assert_eq!(RENEWALS * 5, 60);
    }
}

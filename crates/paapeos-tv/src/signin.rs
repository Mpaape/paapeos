//! The sign-in place: the code as a picture for a telephone's camera, and the
//! address and short code as the second way (ADR 12). The server draws the
//! picture; this says how large it is shown and what stands beside it.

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

/// Everything the sign-in place says while a code waits for approval.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Pairing {
    /// The name of the place.
    pub title: String,
    /// What to do with the picture; empty without one.
    pub point: String,
    /// The picture; a server may send none.
    pub picture: Option<Picture>,
    /// Over the address.
    pub open: String,
    /// Where a signed-in person approves.
    pub address: String,
    /// Between the address and the code.
    pub then: String,
    /// The short code.
    pub code: String,
    /// How long the code is good for.
    pub lasts: String,
    /// How to leave this place; empty where Return only goes back.
    pub leave: String,
}

/// The largest the picture is shown, in pixels.
const LARGEST: u32 = 500;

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

/// "Good for 9 more minutes", from the seconds the code has left.
#[must_use]
pub fn lasts(seconds: u64, tr: Tr) -> String {
    match seconds.div_ceil(60) {
        0 | 1 => tr.good_for_one_minute.to_owned(),
        minutes => tr.good_for_minutes.replace("{n}", &minutes.to_string()),
    }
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

/// What the place shows for a code, which has `grant.expires_in` seconds
/// left. `leaves` says whether Return leaves the application from there, and
/// not to the place that opened it.
#[must_use]
pub fn pairing(grant: &DeviceAuthorization, leaves: bool, tr: Tr) -> Pairing {
    let picture = grant.qr_svg.as_deref().and_then(picture);
    let (point, open) = if picture.is_some() {
        (tr.point_a_phone_camera, tr.or_open_on_the_phone)
    } else {
        ("", tr.open_on_a_phone)
    };
    Pairing {
        title: tr.sign_in_on_this_tv.to_owned(),
        point: point.to_owned(),
        picture,
        open: open.to_owned(),
        address: grant.verification_uri.clone(),
        then: tr.and_type.to_owned(),
        code: grant.user_code.clone(),
        lasts: lasts(grant.expires_in, tr),
        leave: if leaves { tr.to_leave_press_twice } else { "" }.to_owned(),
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
            verification_code: Some("47".to_owned()),
            verification_uri: "https://paapeos.example.org/device".to_owned(),
            verification_uri_complete: "https://paapeos.example.org/device?code=BCDF-GHJK"
                .to_owned(),
            expires_in: 540,
            interval: 5,
            qr_svg,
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
        for (squares, side) in [(41, 492), (45, 495), (49, 490), (53, 477), (185, 370)] {
            let picture = picture(&svg(squares)).expect("a picture");
            assert_eq!(picture.side, side, "{squares}");
            assert!(picture.src.starts_with("data:image/svg+xml,%3Csvg%20xmlns"));
            assert!(
                !picture.src.contains(['<', '"', '#', ' ']),
                "{}",
                picture.src
            );
        }
        for wrong in ["", "<svg/>", &svg(0), &svg(501)] {
            assert_eq!(picture(wrong), None, "{wrong}");
        }
    }

    #[test]
    fn the_minutes_are_what_the_code_has_left() {
        assert!(lasts(540, pt).starts_with("Vale por mais 9 minutos."));
        assert!(lasts(481, en).starts_with("Good for 9 more minutes."));
        assert!(lasts(60, en).starts_with("Good for 1 more minute."));
        assert!(lasts(5, pt).starts_with("Vale por mais 1 minuto."));
    }

    #[test]
    fn without_a_picture_the_address_and_the_code_are_the_way() {
        let with = pairing(&grant(Some(svg(41))), true, pt);
        assert_eq!(with.point, "Aponte a câmera do celular para o código.");
        assert_eq!(with.open, "Ou abra no celular");
        assert!(with.picture.is_some());
        assert_eq!(with.leave, "Para sair, aperte Voltar duas vezes.");
        let without = pairing(&grant(None), false, en);
        assert_eq!(without.picture, None);
        assert_eq!(without.point, "");
        assert_eq!(without.leave, "");
        assert_eq!(without.open, "Open on a phone");
        assert_eq!(without.code, "BCDF-GHJK");
    }
}

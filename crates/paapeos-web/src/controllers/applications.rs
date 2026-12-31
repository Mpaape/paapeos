//! The applications, for whoever reaches the server (ADR 59, ADR 86): the
//! page `/get`, what each kind of device does with its file, and the files
//! of the project's own clients. They are public releases, so nobody signs
//! in to take the way in. What else is kept is shown to who signed in.

use super::device::{base_url, is_this_computer, place_of, reader};
use crate::auth::Caller;
use crate::reach::{download, is_secure, Arrival};
use crate::reach_view::{self, certificate_row, Applications, File, Own, Row};
use crate::views::Ctx;
use crate::{page, views, Shared};
use axum::extract::{ConnectInfo, Path, Query, State};
use axum::http::{header, HeaderMap, StatusCode};
use axum::response::{IntoResponse, Redirect, Response};
use axum::Extension;
use paapeos_app::screens::programs::{release_file, Reader, ANDROID_KEY, CLIENTS};
use paapeos_core::presentation::format;
use paapeos_core::updates::index::{Offer, Offers, PROJECT};
use serde::Deserialize;
use std::net::SocketAddr;

/// The page.
pub(crate) const PATH: &str = "/get";
/// Where every release of the project is, over https.
const RELEASES: &str = concat!(env!("CARGO_PKG_REPOSITORY"), "/releases/download");
/// The file of almost every Android phone.
const PHONE: &str = "android-arm64";

/// Where a client's file is taken from, for this reader.
struct Shelf<'a> {
    cx: &'a Ctx<'a>,
    /// The project's clients kept here.
    kept: Offers,
    /// Whether what this server sends arrives as it was sent.
    secure: bool,
    /// Whether the server could not reach the project's releases.
    away: bool,
    signed_in: bool,
}

impl Shelf<'_> {
    async fn of<'a>(
        state: &Shared,
        cx: &'a Ctx<'a>,
        caller: &Caller,
        headers: &HeaderMap,
        arrived: Arrival,
    ) -> Shelf<'a> {
        Shelf {
            cx,
            kept: state.service.own_clients().await.unwrap_or_default(),
            secure: is_secure(arrived, headers),
            away: state
                .service
                .programs()
                .is_some_and(|programs| programs.releases_away()),
            signed_in: caller.principal.is_some(),
        }
    }

    /// The file of the client `key` for `platform`: the server's own copy
    /// where nobody on the way can change it, else the project's release;
    /// none when the server knows that there is no way to it.
    fn file(&self, key: &str, platform: &str) -> Option<File> {
        let offer = self.kept.programs.iter().find(|offer| offer.key == key);
        let kept = offer
            .filter(|_| self.secure)
            .and_then(|offer| Some((offer, offer.files.iter().find(|f| f.platform == platform)?)));
        if let Some((offer, file)) = kept {
            return Some(File {
                name: file.name.clone(),
                version: offer.version.to_string(),
                size: Some(format::bytes(self.cx.lang, file.size)),
                href: if self.signed_in {
                    file.url.clone()
                } else {
                    format!("{PATH}/{key}/{platform}")
                },
            });
        }
        if self.away {
            return None;
        }
        let version = self.cx.version;
        if not_released(offer, version, platform) {
            return None;
        }
        let name = release_file(key, platform, version)?;
        Some(File {
            href: format!("{RELEASES}/v{version}/{name}"),
            version: version.to_string(),
            size: None,
            name,
        })
    }

    /// A line that downloads that file, when there is one.
    fn row<'a>(
        &self,
        icon: &'a str,
        title: &'a str,
        text: &str,
        key: &str,
        platform: &str,
    ) -> Option<Row<'a>> {
        self.file(key, platform).map(|file| Row {
            icon,
            title,
            text: match (&file.size, text.is_empty()) {
                (Some(size), true) => size.clone(),
                (Some(size), false) => format!("{text} · {size}"),
                (None, _) => text.to_string(),
            },
            href: file.href,
            file: true,
        })
    }
}

/// The version of the Android client that [`device`] hands to this reader, if
/// it has one.
pub(crate) async fn for_android(
    state: &Shared,
    caller: &Caller,
    headers: &HeaderMap,
    arrived: Arrival,
) -> Option<String> {
    let cx = state.ctx(headers, caller, None);
    let shelf = Shelf::of(state, &cx, caller, headers, arrived).await;
    shelf.file(ANDROID_KEY, PHONE).map(|file| file.version)
}

/// Whether the server knows that the release `version` has no such file: it
/// keeps that very version of the client, without it. A release does not wait
/// for the programs of macOS, so it may have none.
fn not_released(offer: Option<&Offer>, version: &str, platform: &str) -> bool {
    offer.is_some_and(|offer| {
        offer.version.to_string() == version
            && offer.files.iter().all(|file| file.platform != platform)
    })
}

/// A line that leads to a page of this one.
fn onward<'a>(icon: &'a str, title: &'a str, text: &str, to: &str) -> Row<'a> {
    Row {
        icon,
        title,
        text: text.to_string(),
        href: format!("{PATH}/{to}"),
        file: false,
    }
}

/// The query of the page.
#[derive(Default, Deserialize)]
#[serde(default)]
pub(crate) struct Asked {
    /// `1` where "Download the application" led here: a phone with Android
    /// goes on at once.
    now: String,
}

/// `GET /get`: the project's application for the reader's own device, then
/// the others. On a computer it adds its own address as a QR code, to go on
/// with the phone. Whoever signed in finds what else is kept below.
pub(crate) async fn applications(
    State(state): State<Shared>,
    Extension(caller): Extension<Caller>,
    Extension(arrived): Extension<Arrival>,
    Query(asked): Query<Asked>,
    headers: HeaderMap,
) -> Response {
    let cx = state.ctx(&headers, &caller, None);
    let shelf = Shelf::of(&state, &cx, &caller, &headers, arrived).await;
    let reader = reader(&headers);
    let own_file = match reader {
        Some(Reader::Android) => shelf.file(ANDROID_KEY, PHONE),
        Some(Reader::Windows) => shelf.file("desktop", "windows-x86_64"),
        Some(Reader::Linux) => shelf.file("desktop", "linux-x86_64"),
        _ => None,
    };
    if asked.now == "1" && reader == Some(Reader::Android) && own_file.is_some() {
        return Redirect::to("/get/android?start=1").into_response();
    }
    let taken = |device, to: Option<&str>| {
        let own = match &own_file {
            Some(file) => Own::File(file, to.unwrap_or(&file.href).to_string()),
            None => Own::Nothing,
        };
        Some((device, own))
    };
    let choose = |text| Own::Steps {
        text: cx.t(text),
        label: cx.t("auth.get_app"),
        href: "/get/computer".to_string(),
    };
    let apple = cx.t("programs.apple_devices");
    let own = match reader {
        Some(Reader::Android) => taken("Android", Some("/get/android?start=1")),
        Some(Reader::Windows) => taken("Windows", None),
        Some(Reader::Linux) => taken("Linux", None),
        Some(Reader::LinuxArm) => Some(("Linux", choose("programs.command"))),
        Some(Reader::Mac) => Some(("Mac", choose("programs.mac_kinds"))),
        Some(Reader::IPhone | Reader::IPad) => Some((
            apple,
            Own::Steps {
                text: cx.t("programs.by_browser"),
                label: cx.t("install.title"),
                href: "/get/iphone".to_string(),
            },
        )),
        None => None,
    };
    let authority = state.service.house_authority().await.is_some();
    let handheld = reader.is_some_and(Reader::is_handheld);
    let iphone = onward("phone", apple, cx.t("programs.by_browser"), "iphone");
    let mut others = Vec::new();
    if handheld {
        others.push(if reader == Some(Reader::Android) {
            iphone
        } else {
            onward("phone", "Android", cx.t("programs.phone"), "android")
        });
        let (tv, kinds) = (cx.t("programs.tv"), cx.t("programs.tv_kinds"));
        others.push(onward("tv", tv, kinds, "tv"));
        let (computer, kinds) = (cx.t("programs.computer"), cx.t("programs.computer_kinds"));
        others.push(onward("screen", computer, kinds, "computer"));
    } else {
        let phone = cx.t("programs.phone");
        others.extend(shelf.row("phone", "Android", phone, ANDROID_KEY, PHONE));
        others.push(iphone);
        others.push(onward("tv", "Android TV", cx.t("programs.by_tv"), "tv"));
        others.push(onward("tv", "Tizen", cx.t("programs.by_computer"), "tv"));
        let computers = match reader {
            Some(Reader::Windows) => "Linux, macOS",
            Some(Reader::Linux | Reader::LinuxArm) => "Windows, macOS",
            Some(Reader::Mac) => "Windows, Linux",
            _ => "Windows, macOS, Linux",
        };
        let kinds = cx.t("programs.linux_kinds");
        others.push(onward("screen", computers, kinds, "computer"));
        if authority {
            others.push(certificate_row(&cx));
        }
    }
    let base = base_url(&state, &headers);
    // This computer's own name for itself leads a phone nowhere.
    let qr = (!handheld && !is_this_computer(&base))
        .then(|| crate::qr::svg(&format!("{base}{PATH}?now=1"), cx.t("programs.qr")))
        .flatten();
    let home = caller
        .principal
        .is_some()
        .then(|| crate::home_of(&state, &caller));
    let offers = match &caller.principal {
        Some(principal) => state.service.program_offers(Some(principal)).await,
        None => Ok(Offers::default()),
    };
    let operator = caller
        .principal
        .as_ref()
        .is_some_and(|principal| principal.role.may_act());
    let wrong = match &offers {
        Err(refusal) => Some(refusal.message.as_str()),
        Ok(_) if !state.server.shell => Some(cx.t(if operator {
            "programs.shell_operator"
        } else {
            "programs.shell_others"
        })),
        Ok(_) => None,
    };
    let offers = offers.as_ref().map(|offers| offers.programs.as_slice());
    page(reach_view::applications_page(
        &cx,
        &Applications {
            own,
            qr: qr.as_deref(),
            others,
            authority: authority && handheld,
            more: offers
                .unwrap_or_default()
                .iter()
                .flat_map(|offer| offer.files.iter().map(move |file| (offer, file)))
                // The clients have their own lines above, but for one file.
                .filter(|(offer, file)| {
                    offer.index != PROJECT
                        || !CLIENTS.contains(&offer.key.as_str())
                        || file.platform == "android-x86_64"
                })
                .map(|(offer, file)| Row {
                    icon: "apps",
                    title: &offer.name,
                    text: format!(
                        "{} · {} · {}",
                        platform(&cx, &file.platform),
                        offer.version,
                        format::bytes(cx.lang, file.size)
                    ),
                    href: file.url.clone(),
                    file: true,
                })
                .collect(),
            problem: wrong,
            home: home.as_deref(),
        },
    ))
}

/// The name of a platform, or how its index calls it.
fn platform(cx: &Ctx, slug: &str) -> String {
    let key = format!("programs.platform.{slug}");
    if cx.i18n.has(cx.lang, &key) {
        cx.t(&key).to_string()
    } else {
        slug.to_string()
    }
}

/// The query of a device's page.
#[derive(Default, Deserialize)]
#[serde(default)]
pub(crate) struct Installing {
    /// `1` starts the download.
    start: String,
    /// `1` when the application did not open.
    missing: String,
}

/// `GET /get/{device}`: what one kind of device does to install it.
pub(crate) async fn device(
    State(state): State<Shared>,
    Extension(caller): Extension<Caller>,
    Extension(arrived): Extension<Arrival>,
    Path(device): Path<String>,
    Query(asked): Query<Installing>,
    headers: HeaderMap,
) -> Response {
    let cx = state.ctx(&headers, &caller, None);
    let shelf = Shelf::of(&state, &cx, &caller, &headers, arrived).await;
    let row = |icon, title, text: &str, key, platform| shelf.row(icon, title, text, key, platform);
    match device.as_str() {
        "android" => {
            let Some(file) = shelf.file(ANDROID_KEY, PHONE) else {
                return Redirect::to(PATH).into_response();
            };
            let base = base_url(&state, &headers);
            let missing = asked.missing == "1";
            let mut response = page(reach_view::android(&cx, &file, &base, missing));
            if asked.start == "1" {
                download(response.headers_mut(), &file.href);
            }
            response
        }
        "iphone" => {
            let authority = state.service.house_authority().await.is_some();
            page(reach_view::iphone(&cx, authority))
        }
        "tv" => {
            let file = |kind: &str, key, platform| {
                let title = cx.t("auth.get_app");
                Vec::from_iter(row("tv", title, kind, key, platform))
            };
            page(reach_view::televisions(
                &cx,
                &file("Android TV", "android-tv", "android-tv"),
                &file("Tizen", "tv-module", "television"),
            ))
        }
        "computer" => {
            let (apple, intel) = (cx.t("programs.apple_silicon"), cx.t("programs.intel"));
            let (pc, arm) = (cx.t("programs.intel_amd"), cx.t("programs.arm"));
            let of = |key: &'static str, list: &[(&'static str, &'static str, &str)]| {
                list.iter()
                    .filter_map(|(title, platform, text)| row("screen", title, text, key, platform))
                    .collect::<Vec<_>>()
            };
            let kinds = [
                ("Windows", "windows-x86_64", pc),
                ("macOS", "macos-aarch64", apple),
                ("macOS", "macos-x86_64", intel),
                ("Linux", "linux-x86_64", pc),
                ("Linux", "linux-aarch64", arm),
            ];
            page(reach_view::computers(
                &cx,
                &of("desktop", &kinds),
                &of("command", &kinds),
            ))
        }
        _ => (StatusCode::NOT_FOUND, page(views::not_found(&cx))).into_response(),
    }
}

/// `GET /get/{key}/{platform}`: the kept file of one of the project's own
/// clients, for whoever reaches the server. Each address may ask 6 times a
/// minute and 30 an hour. Never in clear: whoever is on the way could send
/// another file in its place.
pub(crate) async fn file(
    State(state): State<Shared>,
    Extension(caller): Extension<Caller>,
    Extension(arrived): Extension<Arrival>,
    Path((key, platform)): Path<(String, String)>,
    peer: Option<Extension<ConnectInfo<SocketAddr>>>,
    headers: HeaderMap,
) -> Response {
    let cx = state.ctx(&headers, &caller, None);
    let peer = peer.map(|Extension(ConnectInfo(peer))| peer);
    let place = place_of(&state, &headers, peer).1;
    let kept = is_secure(arrived, &headers)
        && state.service.own_clients().await.is_ok_and(|offers| {
            offers
                .programs
                .iter()
                .any(|offer| offer.key == key && offer.files.iter().any(|f| f.platform == platform))
        });
    let not_here = || (StatusCode::NOT_FOUND, page(views::not_found(&cx))).into_response();
    let Some(programs) = state.service.programs().filter(|_| kept) else {
        return not_here();
    };
    if !programs.may_download(&place) {
        let mut busy = page(reach_view::too_many_downloads(&cx));
        *busy.status_mut() = StatusCode::TOO_MANY_REQUESTS;
        busy.headers_mut()
            .insert(header::RETRY_AFTER, header::HeaderValue::from_static("60"));
        return busy;
    }
    super::updates::send_program(&state, &key, &platform)
        .await
        .unwrap_or_else(|_| not_here())
}

#[cfg(test)]
mod tests {
    use super::*;
    use paapeos_core::updates::index::OfferFile;

    #[test]
    fn a_file_the_release_has_not_is_not_linked() {
        let offer = Offer {
            key: "desktop".to_string(),
            name: "Desktop client".to_string(),
            index: PROJECT.to_string(),
            version: "1.2.0".parse().unwrap(),
            page: None,
            files: vec![OfferFile {
                platform: "linux-x86_64".to_string(),
                name: "a".to_string(),
                url: "/a".to_string(),
                size: 1,
                sha256: "a".repeat(64),
            }],
        };
        assert!(not_released(Some(&offer), "1.2.0", "macos-aarch64"));
        assert!(!not_released(Some(&offer), "1.2.0", "linux-x86_64"));
        // Of another version, or not kept: nothing is known of this one.
        assert!(!not_released(Some(&offer), "1.3.0", "macos-aarch64"));
        assert!(!not_released(None, "1.2.0", "macos-aarch64"));
    }
}

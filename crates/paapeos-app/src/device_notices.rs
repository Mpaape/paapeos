//! The notices about devices, and about the reader's own password and second
//! factor, as whoever reads them is told (ADR 86, 89, 90): the store keeps the parts, and the
//! sentence is written when it is read, in the reader's language. A request
//! that was answered, or that ended, waits for nobody any more.

use crate::device_login::{REQUEST_TTL, SERVER};
use paapeos_core::events::{EventKind, Notification, PasswordChange, SecondFactorChange};
use paapeos_core::model::time;
use paapeos_core::presentation::i18n::{I18n, Lang};

/// The client in `from`, without the proxy it came through, which the audit
/// log keeps; `None` when the proxy could not say who it was.
///
/// # Examples
///
/// ```
/// use paapeos_app::device_notices::client_of;
///
/// assert_eq!(client_of("192.0.2.7 (via 192.0.2.1)"), Some("192.0.2.7"));
/// assert_eq!(client_of("192.0.2.7"), Some("192.0.2.7"));
/// assert_eq!(client_of("unknown, through 192.0.2.1"), None);
/// ```
#[must_use]
pub fn client_of(from: &str) -> Option<&str> {
    match from.split_once(" (via ") {
        Some((client, _)) => Some(client),
        None if from.starts_with("unknown, through ") => None,
        None => Some(from),
    }
}

/// The title and the sentence of a password that was chosen, changed or taken
/// back: with the server's own command when there is no `device`. The network
/// address is kept apart, in the event's `from`.
#[must_use]
pub fn password_words(
    what: PasswordChange,
    device: &str,
    _from: &str,
    by: &str,
    i18n: &I18n,
    lang: Lang,
) -> (String, String) {
    let t = |key: &'static str| i18n.t(lang, key);
    let subject = t(match what {
        PasswordChange::Created => "password.told.created",
        PasswordChange::Removed => "password.told.removed",
        PasswordChange::Changed | PasswordChange::Unknown => "password.told.changed",
    });
    let text = match (what, by) {
        (PasswordChange::Removed, _) => "password.told.undone",
        (_, SERVER) => "password.told.by_server",
        _ => "password.told.where",
    };
    (subject.to_string(), with_device(t(text), device, by, t))
}

/// The same of a second factor (ADR 90).
#[must_use]
pub fn second_factor_words(
    what: SecondFactorChange,
    device: &str,
    _from: &str,
    by: &str,
    i18n: &I18n,
    lang: Lang,
) -> (String, String) {
    let t = |key: &'static str| i18n.t(lang, key);
    let subject = t(match what {
        SecondFactorChange::TurnedOn => "second.told.on",
        SecondFactorChange::TurnedOff | SecondFactorChange::Removed => "second.told.off",
        SecondFactorChange::RecoveryUsed => "second.told.recovery",
        SecondFactorChange::Unknown => "second.title",
    });
    let text = match (what, by) {
        (SecondFactorChange::Removed, _) => "second.told.undone",
        (_, SERVER) => "password.told.by_server",
        _ => "password.told.where",
    };
    (subject.to_string(), with_device(t(text), device, by, t))
}

/// `text` with the device and who did it; never a network address.
fn with_device<'a>(
    text: &str,
    device: &'a str,
    by: &str,
    t: impl Fn(&'static str) -> &'a str,
) -> String {
    let device = match device {
        "" => t("approve.unknown"),
        device => device,
    };
    text.replace("{device}", device).replace("{by}", by)
}

/// Whether a request of access still waits, at `at`, among `waiting`.
fn asking_over(request: Option<&str>, at: &str, waiting: &[String], now: u64) -> bool {
    let late = time::unix(at).is_none_or(|at| now >= at.saturating_add(REQUEST_TTL));
    late || request.is_some_and(|id| !waiting.iter().any(|one| one == id))
}

/// The legacy description a notice carried before the device and address
/// were kept apart: `device sign-in … (program, paapeos · linux, from …)`.
fn split_legacy(described: &str) -> Option<(String, String)> {
    let rest = described.strip_prefix("device sign-in ")?;
    let inside = rest.split_once('(')?.1.strip_suffix(')')?;
    let after_kind = inside.split_once(", ")?.1;
    match after_kind.rsplit_once(", from ") {
        Some((device, from)) => {
            let from = from.split_once(" (").map_or(from, |(address, _)| address);
            Some((device.trim().to_string(), from.trim().to_string()))
        }
        None => Some((after_kind.trim().to_string(), String::new())),
    }
}

/// Joins the notices of the same request, tells which request is over, and
/// marks an over request as no longer new. It changes nothing that is stored.
pub fn settle(listed: &mut Vec<Notification>, waiting: &[String], now: u64) {
    let before = std::mem::take(listed);
    for mut one in before {
        if let EventKind::DeviceAsking { request, over, .. } = &mut one.event.kind {
            *over = asking_over(request.as_deref(), &one.event.at, waiting, now);
            if *over {
                one.read = true;
            }
        }
        if let EventKind::DeviceAsking { .. } = &one.event.kind {
            let same = |other: &Notification| match (&other.event.kind, &one.event.kind) {
                (
                    EventKind::DeviceAsking {
                        request: a,
                        device: da,
                        from: fa,
                        ..
                    },
                    EventKind::DeviceAsking {
                        request: b,
                        device: db,
                        from: fb,
                        ..
                    },
                ) => match (a, b) {
                    (Some(a), Some(b)) => a == b,
                    (None, None) => da == db && fa == fb,
                    _ => false,
                },
                _ => false,
            };
            if let Some(kept) = listed.iter_mut().find(|other| same(other)) {
                kept.read = kept.read && one.read;
                continue;
            }
        }
        listed.push(one);
    }
}

/// Writes the notices about devices and passwords among `listed` for a reader
/// of `lang` at `now`; `waiting` are the requests that still wait for an
/// answer.
pub fn tell(listed: &mut [Notification], waiting: &[String], now: u64, i18n: &I18n, lang: Lang) {
    let t = |key: &'static str| i18n.t(lang, key);
    let shown = |device: &str| match device {
        "" => t("approve.unknown").to_string(),
        device => device.to_string(),
    };
    for one in listed {
        let at = one.event.at.clone();
        let mut over_now = false;
        match &mut one.event.kind {
            EventKind::DeviceAsking {
                text,
                device,
                request,
                over,
                ..
            } => {
                *text = t("approve.told").replace("{device}", &shown(device));
                *over = asking_over(request.as_deref(), &at, waiting, now);
                over_now = *over;
            }
            EventKind::DeviceAdmitted {
                subject,
                text,
                by,
                device,
                from,
                person,
                ..
            } => {
                if let Some((named, address)) = split_legacy(device) {
                    *device = named;
                    if !address.is_empty() {
                        *from = address;
                    }
                }
                match person {
                    Some(person) => {
                        *subject = t("approve.done").to_string();
                        *text = t("approve.let_in")
                            .replace("{device}", &shown(device))
                            .replace("{by}", by)
                            .replace("{person}", person);
                    }
                    None => {
                        *subject = t("device.admitted_subject").to_string();
                        *text = t("device.admitted_text").replace("{device}", &shown(device));
                    }
                }
            }
            EventKind::PasswordChanged {
                subject,
                text,
                what,
                device,
                from,
                by,
            } => (*subject, *text) = password_words(*what, device, from, by, i18n, lang),
            EventKind::SecondFactorChanged {
                subject,
                text,
                what,
                device,
                from,
                by,
            } => (*subject, *text) = second_factor_words(*what, device, from, by, i18n, lang),
            _ => {}
        }
        if over_now {
            one.read = true;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use paapeos_core::events::Event;

    fn notice(at: u64, kind: EventKind) -> Notification {
        Notification {
            id: 1,
            read: false,
            event: Event {
                seq: 1,
                at: time::rfc3339(at),
                kind,
            },
        }
    }

    fn asking(request: Option<&str>) -> EventKind {
        EventKind::DeviceAsking {
            text: "Chrome \u{b7} Android requests access, from 192.0.2.7.".into(),
            device: "Chrome \u{b7} Android".into(),
            from: "192.0.2.7 (via 192.0.2.1)".into(),
            request: request.map(str::to_string),
            over: false,
        }
    }

    fn read(mut one: Notification, waiting: &[&str], now: u64) -> (String, bool) {
        let waiting: Vec<String> = waiting.iter().map(ToString::to_string).collect();
        let i18n = I18n::load().unwrap();
        tell(
            std::slice::from_mut(&mut one),
            &waiting,
            now,
            &i18n,
            Lang::Pt,
        );
        match one.event.kind {
            EventKind::DeviceAsking { text, over, .. } => (text, over),
            EventKind::DeviceAdmitted { text, .. } => (text, false),
            _ => unreachable!(),
        }
    }

    #[test]
    fn a_notice_is_read_in_the_readers_language_whatever_was_stored() {
        let (text, _) = read(notice(1000, asking(Some("a"))), &["a"], 1001);
        assert_eq!(text, "Chrome \u{b7} Android solicita acesso.");
        let admitted = |person: Option<&str>| EventKind::DeviceAdmitted {
            subject: "Access approved".into(),
            text: "Access approved for Ana, by bo: Chrome.".into(),
            by: "bo".into(),
            device: "Chrome".into(),
            from: "bo".into(),
            approval: None,
            person: person.map(str::to_string),
        };
        let (text, _) = read(notice(1000, admitted(Some("Ana"))), &[], 1001);
        assert_eq!(text, "Acesso aprovado para Ana, por bo: Chrome.");
        // One to the person themself, or from before the parts were kept.
        let (text, _) = read(notice(1000, admitted(None)), &[], 1001);
        assert_eq!(text, "Chrome entrou como voc\u{ea}.");
        // One kept before its parts were apart is told the same way, and its
        // address stays out of the sentence.
        let mut old = admitted(None);
        if let EventKind::DeviceAdmitted { device, .. } = &mut old {
            *device =
                "device sign-in for ana (browser, Chrome \u{b7} Android, from 192.0.2.7)".into();
        }
        let (text, _) = read(notice(1000, old), &[], 1001);
        assert_eq!(text, "Chrome \u{b7} Android entrou como voc\u{ea}.");
    }

    #[test]
    fn a_password_that_changed_is_told_with_its_device() {
        let i18n = I18n::load().unwrap();
        let read = |what, device: &str, from: &str, by: &str, lang| {
            let mut one = notice(
                1000,
                EventKind::PasswordChanged {
                    subject: "Password changed".into(),
                    text: "Chrome, from 192.0.2.7.".into(),
                    what,
                    device: device.into(),
                    from: from.into(),
                    by: by.into(),
                },
            );
            tell(std::slice::from_mut(&mut one), &[], 1001, &i18n, lang);
            let EventKind::PasswordChanged { subject, text, .. } = one.event.kind else {
                unreachable!()
            };
            assert!(
                !format!("{subject}{text}").contains('{'),
                "{subject}: {text}"
            );
            [subject, text]
        };
        let (device, from) = ("Chrome \u{b7} Android", "192.0.2.7 (via 192.0.2.1)");
        let words = read(PasswordChange::Changed, device, from, "", Lang::Pt);
        assert_eq!(words, ["Senha alterada", "Em Chrome \u{b7} Android."]);
        let words = read(PasswordChange::Created, "", "", SERVER, Lang::Pt);
        assert_eq!(words, ["Senha criada", "Pelo comando do servidor."]);
        let words = read(PasswordChange::Removed, "Chrome", "", "Eva", Lang::En);
        let undone = "Eva undid the access of the device it was created on: Chrome.";
        assert_eq!(words, ["Password removed", undone]);
        for what in [
            PasswordChange::Created,
            PasswordChange::Changed,
            PasswordChange::Removed,
        ] {
            for lang in [Lang::En, Lang::Es, Lang::Pt] {
                read(what, "", "unknown, through 192.0.2.1", "Eva", lang);
            }
        }
    }

    #[test]
    fn a_request_needs_nobody_once_it_was_answered_or_ended() {
        let over =
            |request, waiting: &[&str], now| read(notice(1000, asking(request)), waiting, now).1;
        assert!(!over(Some("a"), &["a", "b"], 1299));
        assert!(over(Some("a"), &["b"], 1001), "answered");
        assert!(over(Some("a"), &["a"], 1300), "expired");
        // One stored before it was named ends with its time alone.
        assert!(!over(None, &[], 1299));
        assert!(over(None, &[], 1300));
    }

    #[test]
    fn a_second_factor_that_changed_is_told_with_its_device() {
        let i18n = I18n::load().unwrap();
        let said =
            |what, device, from, by| second_factor_words(what, device, from, by, &i18n, Lang::Pt);
        let from = "192.0.2.7 (via 192.0.2.1)";
        let (subject, text) = said(SecondFactorChange::TurnedOn, "Chrome", from, "");
        assert_eq!(subject, "Verificação em duas etapas ativada");
        assert_eq!(text, "Em Chrome.");
        let (subject, text) = said(SecondFactorChange::TurnedOff, "", "", SERVER);
        assert_eq!(subject, "Verificação em duas etapas desativada");
        assert_eq!(text, "Pelo comando do servidor.");
        let (subject, _) = said(SecondFactorChange::RecoveryUsed, "Chrome", from, "");
        assert_eq!(subject, "Código de recuperação usado");
        let (_, text) = said(SecondFactorChange::Removed, "Chrome", "", "Eva");
        assert!(text.starts_with("Eva desfez") && text.ends_with("ativada: Chrome."));
    }
}

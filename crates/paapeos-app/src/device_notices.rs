//! The notices about devices, as whoever reads them is told (ADR 86): the
//! store keeps the parts, and the sentence is written when it is read, in the
//! reader's language. A request that was answered, or that ended, waits for
//! nobody any more.

use crate::device_login::REQUEST_TTL;
use paapeos_core::events::{EventKind, Notification};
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

/// Writes the notices about devices among `listed` for a reader of `lang` at
/// `now`; `waiting` are the requests that still wait for an answer.
pub fn tell(listed: &mut [Notification], waiting: &[String], now: u64, i18n: &I18n, lang: Lang) {
    let t = |key: &'static str| i18n.t(lang, key);
    let shown = |device: &str| match device {
        "" => t("approve.unknown").to_string(),
        device => device.to_string(),
    };
    for one in listed {
        let at = one.event.at.clone();
        match &mut one.event.kind {
            EventKind::DeviceAsking {
                text,
                device,
                from,
                request,
                over,
            } => {
                *text = t("approve.told")
                    .replace("{device}", &shown(device))
                    .replace("{from}", client_of(from).unwrap_or(t("approve.no_origin")));
                let late = time::unix(&at).is_none_or(|at| now >= at.saturating_add(REQUEST_TTL));
                *over = late || request.as_ref().is_some_and(|id| !waiting.contains(id));
            }
            EventKind::DeviceAdmitted {
                subject,
                text,
                by,
                device,
                from,
                person,
                ..
            } => match person {
                Some(person) => {
                    *subject = t("approve.done").to_string();
                    *text = t("approve.let_in")
                        .replace("{device}", &shown(device))
                        .replace("{by}", by)
                        .replace("{person}", person);
                }
                None => {
                    *subject = t("device.admitted_subject").to_string();
                    // Let in with a token, there is no device it came from.
                    let sentence = match from.as_str() {
                        "" => "device.admitted_by_token",
                        _ => "device.admitted_text",
                    };
                    *text = t(sentence)
                        .replace("{device}", &shown(device))
                        .replace("{from}", from)
                        .replace("{when}", &at)
                        .replace("{by}", by);
                }
            },
            _ => {}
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
        assert_eq!(text, "Chrome \u{b7} Android solicita acesso, de 192.0.2.7.");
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
        assert!(text.starts_with("bo ") && !text.contains('{'), "{text}");
        assert!(text.contains(", de bo, em "), "{text}");
        let mut by_token = admitted(None);
        if let EventKind::DeviceAdmitted { from, .. } = &mut by_token {
            from.clear();
        }
        let (text, _) = read(notice(1000, by_token), &[], 1001);
        assert!(
            text.contains(": Chrome, em ") && !text.contains(", de "),
            "{text}"
        );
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
}

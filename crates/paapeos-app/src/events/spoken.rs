//! What one recipient was told of one thing, so that nobody is told twice of
//! it (ADR 63).
//!
//! That a service does not answer is an event of its health; the check of it
//! that fails and the alert about it are events of what needs attention. Each
//! is published, for whoever follows or may read only one of them. Whoever
//! gets several is told the first, and that it is over once all of them are.

use paapeos_core::events::EventKind;
use paapeos_core::model::Health;
use paapeos_core::ports::{ProviderResult, StateStore};
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use std::collections::BTreeSet;

/// Where it is kept in the state store, one record for each recipient and
/// thing while something of it lasts.
const KEPT: &str = "events/spoken/";

/// For how long what was told stands for the rest, in seconds: something
/// whose end nobody can tell (its source was taken away) silences nothing
/// for longer.
const STANDS: u64 = 86_400;

/// What a recipient was told of a thing, and is not over.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
struct Spoken {
    /// The condition that was told.
    told: String,
    /// When, in seconds since 1970.
    at: u64,
    /// The others of the same thing, which were not.
    #[serde(default)]
    besides: BTreeSet<String>,
}

/// What an event says of a thing that stops and comes back.
struct Said {
    thing: String,
    condition: String,
    over: bool,
}

fn said(event: &EventKind) -> Option<Said> {
    match event {
        EventKind::HealthChanged { subject, to, .. } if !subject.starts_with("app:") => {
            let over = match to {
                Health::Down | Health::Degraded => false,
                Health::Up => true,
                Health::Unknown => return None,
            };
            Some(Said {
                thing: format!("service:{subject}"),
                condition: "health".to_string(),
                over,
            })
        }
        EventKind::AttentionChanged {
            key,
            over,
            about: Some(thing),
            ..
        } => Some(Said {
            thing: thing.clone(),
            condition: format!("attention/{key}"),
            over: *over,
        }),
        _ => None,
    }
}

impl Spoken {
    /// Whether to tell that `condition` began at `now`, and what is told from
    /// then on.
    fn begins(kept: Option<Spoken>, condition: &str, now: u64) -> (bool, Spoken) {
        match kept.filter(|kept| now.saturating_sub(kept.at) < STANDS) {
            // The same one again got worse.
            Some(kept) if kept.told == condition => (true, kept),
            Some(mut kept) => {
                kept.besides.insert(condition.to_string());
                (false, kept)
            }
            None => (
                true,
                Spoken {
                    told: condition.to_string(),
                    at: now,
                    besides: BTreeSet::new(),
                },
            ),
        }
    }

    /// Whether to tell that `condition` is over, and what is left of it: the
    /// thing is over when the last condition of it is.
    fn ends(kept: Option<Spoken>, condition: &str) -> (bool, Option<Spoken>) {
        let Some(mut kept) = kept else {
            return (true, None);
        };
        if kept.told != condition {
            // One told before this was kept has its end told too.
            return (!kept.besides.remove(condition), Some(kept));
        }
        match kept.besides.pop_first() {
            Some(next) => {
                kept.told = next;
                (false, Some(kept))
            }
            None => (true, None),
        }
    }
}

fn key(recipient: &str, thing: &str) -> String {
    let digest = Sha256::digest([recipient, thing].join("\0").as_bytes());
    let hash: String = digest[..16].iter().map(|b| format!("{b:02x}")).collect();
    format!("{KEPT}{hash}")
}

/// Whether `recipient`, who may be told of `event`, is to be told at `now`,
/// or was told the same already in other words.
///
/// # Errors
///
/// When the store cannot be used.
pub(crate) async fn is_news(
    store: &dyn StateStore,
    recipient: &str,
    event: &EventKind,
    now: u64,
) -> ProviderResult<bool> {
    let Some(said) = said(event) else {
        return Ok(true);
    };
    let key = key(recipient, &said.thing);
    let kept = store.get(&key).await?;
    let kept: Option<Spoken> = kept.and_then(|bytes| serde_json::from_slice(&bytes).ok());
    let (news, left) = if said.over {
        Spoken::ends(kept.clone(), &said.condition)
    } else {
        let (news, left) = Spoken::begins(kept.clone(), &said.condition, now);
        (news, Some(left))
    };
    if left != kept {
        match left.as_ref().map(serde_json::to_vec) {
            Some(Ok(bytes)) => store.put(&key, bytes).await?,
            _ => store.delete(&key).await?,
        }
    }
    Ok(news)
}

#[cfg(test)]
mod tests {
    use super::*;
    use paapeos_core::api::AttentionKind;
    use paapeos_core::model::Module;
    use paapeos_store::MemoryStore;

    const NOW: u64 = 1_798_761_600;

    fn health(to: Health) -> EventKind {
        EventKind::HealthChanged {
            subject: "films".into(),
            from: Health::Up,
            to,
        }
    }

    fn alert(over: bool) -> EventKind {
        EventKind::AttentionChanged {
            key: "alert-films".into(),
            what: AttentionKind::Alert,
            severity: Health::Down,
            title: "Films".into(),
            detail: String::new(),
            module: Module::Monitoring,
            source: Some("alerts".into()),
            over,
            since: None,
            about: Some("service:films".into()),
        }
    }

    async fn told(events: &[(EventKind, u64)]) -> Vec<bool> {
        let store = MemoryStore::default();
        let mut told = Vec::new();
        for (event, at) in events {
            told.push(is_news(&store, "ana", event, NOW + at).await.unwrap());
        }
        assert!(is_news(&store, "bo", &alert(false), NOW).await.unwrap());
        told
    }

    #[tokio::test]
    async fn one_failure_told_by_two_is_one_notice_and_one_end() {
        let down = (health(Health::Down), 0);
        // The alert comes after, and is over after the service is back.
        let after = [
            down.clone(),
            (alert(false), 60),
            (health(Health::Up), 600),
            (alert(true), 900),
        ];
        assert_eq!(told(&after).await, [true, false, false, true]);
        // The alert is over first.
        let before = [
            down.clone(),
            (alert(false), 60),
            (alert(true), 300),
            (health(Health::Up), 600),
        ];
        assert_eq!(told(&before).await, [true, false, false, true]);
        // And one that begins again is news again.
        let again = [down.clone(), (health(Health::Up), 60), (alert(false), 90)];
        assert_eq!(told(&again).await, [true, true, true]);
        // What nobody could say is over hides nothing the day after.
        let days = [down, (alert(false), 2 * STANDS)];
        assert_eq!(told(&days).await, [true, true]);
    }

    #[tokio::test]
    async fn what_is_about_no_thing_is_always_told() {
        let mut alone = alert(false);
        if let EventKind::AttentionChanged { about, .. } = &mut alone {
            *about = None;
        }
        let twice = [(health(Health::Down), 0), (alone.clone(), 1), (alone, 2)];
        assert_eq!(told(&twice).await, [true, true, true]);
    }
}

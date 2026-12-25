//! Whoever asked for a title is told how it ends (ADR 63).
//!
//! A request made here leaves one small record: whose it is, by their
//! notification centre, and what they were told of it. While there are
//! records, the requests are followed every little while, and each step worth
//! telling is told once: to the person, a private message that leads to its
//! place; to the house, an event that names nobody.
//!
//! It is an answer, not a subscription. It goes to who asked and to no one
//! else, and nothing of it is written in the event log.

use crate::comms::{clean, dedup_key, CommsError};
use crate::events::Notifier;
use crate::screens::requests::next_key;
use crate::Service;
use paapeos_core::comms::{Message, MessageKind, Priority, Recipient};
use paapeos_core::credentials::holder;
use paapeos_core::events::EventKind;
use paapeos_core::media_requests::{Followed, Kind, Progress, Selection};
use paapeos_core::model::{time, Principal, Role};
use paapeos_core::ports::{ProviderError, ProviderResult, RequestProvider, StateStore};
use paapeos_core::presentation::i18n::I18n;
use paapeos_core::presentation::ui::Target;
use paapeos_core::service::Capability;
use serde::{Deserialize, Serialize};

#[cfg(test)]
pub(crate) mod tests;

/// Where the records are, each under `<source>/<request>`.
const ASKED: &str = "media/asked/";
/// How many requests are remembered; the oldest go first.
const KEPT: usize = 500;
/// How long a request that does not end is remembered, in seconds.
const KEPT_FOR: u64 = 90 * 86_400;
/// Who hands these messages over.
const SOURCE: &str = "media";

/// A request made here, until its person was told how it ended.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
struct Remembered {
    /// The notification centre of who asked
    /// ([`state_key`](paapeos_core::roster::state_key)).
    person: String,
    /// Film or series.
    kind: Kind,
    /// Its name when it was asked for, if the manager said it.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    title: Option<String>,
    /// When, in seconds since 1970.
    at: u64,
    /// The steps already told ([`step_of`]).
    #[serde(default)]
    told: Vec<String>,
}

/// One step of a request that its person was not told of yet.
#[derive(Debug, PartialEq, Eq)]
struct Telling<'a> {
    remembered: &'a Remembered,
    followed: &'a Followed,
    /// The step, one word: the state, and for one that is stuck why.
    step: String,
}

/// The step a request is at, when it is one that is told. That it is being
/// searched for or downloaded is not: nothing follows from it.
fn step_of(one: &Followed) -> Option<String> {
    match (one.state, one.kind, one.reason) {
        (Progress::Stuck, _, Some(reason)) => {
            Some(format!("{}.{}", one.state.slug(), reason.slug()))
        }
        (Progress::Partial, Kind::Tv, _)
        | (Progress::Available | Progress::Declined | Progress::Failed, ..) => {
            Some(one.state.slug().to_owned())
        }
        _ => None,
    }
}

/// Whether nothing follows after `state`. One that failed can be sent on
/// again by who runs the request manager.
fn ends(state: Progress) -> bool {
    matches!(state, Progress::Available | Progress::Declined)
}

/// What is new to tell of the requests remembered, each under the identifier
/// it is followed by. Each step of a request is told once, whatever comes
/// between; a request nobody here made is told to nobody.
fn to_tell<'a>(
    remembered: &'a [(String, Remembered)],
    followed: &'a [Followed],
) -> Vec<Telling<'a>> {
    remembered
        .iter()
        .filter_map(|(id, remembered)| {
            let followed = followed.iter().find(|one| one.id == *id)?;
            let step = step_of(followed).filter(|step| !remembered.told.contains(step))?;
            Some(Telling {
                remembered,
                followed,
                step,
            })
        })
        .collect()
}

/// The requests remembered, by what each is followed by. A record that does
/// not read is dropped.
async fn all(store: &dyn StateStore) -> ProviderResult<Vec<(String, Remembered)>> {
    let mut found = Vec::new();
    for key in store.keys(ASKED).await? {
        let Some(bytes) = store.get(&key).await? else {
            continue;
        };
        match (key.strip_prefix(ASKED), serde_json::from_slice(&bytes)) {
            (Some(id), Ok(one)) => found.push((id.to_owned(), one)),
            _ => store.delete(&key).await?,
        }
    }
    Ok(found)
}

async fn keep(store: &dyn StateStore, id: &str, one: &Remembered) -> ProviderResult<()> {
    let bytes =
        serde_json::to_vec(one).map_err(|error| ProviderError::Invalid(error.to_string()))?;
    store.put(&format!("{ASKED}{id}"), bytes).await
}

async fn forget(store: &dyn StateStore, id: &str) -> ProviderResult<()> {
    store.delete(&format!("{ASKED}{id}")).await
}

/// Drops the oldest records over [`KEPT`].
async fn prune(store: &dyn StateStore) -> ProviderResult<()> {
    if store.keys(ASKED).await?.len() <= KEPT {
        return Ok(());
    }
    let mut kept = all(store).await?;
    kept.sort_by_key(|(_, one)| one.at);
    let extra = kept.len().saturating_sub(KEPT);
    for (id, _) in &kept[..extra] {
        forget(store, id).await?;
    }
    Ok(())
}

impl Service {
    /// The notification centre of the person `who` asks for: themselves, or
    /// who holds the program that asked.
    async fn centre_behind(&self, notifier: &Notifier, who: &Principal) -> String {
        let mut person = holder(&who.name).to_owned();
        if !notifier.readers().knows(&person) {
            // A credential has a name of its own, and an owner.
            let everybody = Principal {
                name: String::new(),
                role: Role::Operator,
            };
            if let Some(people) = &self.people {
                let issued = people.credentials(&everybody).await.unwrap_or_default();
                if let Some(credential) = issued.iter().find(|one| one.name == who.name) {
                    person = holder(&credential.owner).to_owned();
                }
            }
        }
        notifier.readers().centre_of(&person)
    }

    /// `who` asked `source` for a title, which made its request `request`:
    /// the house's event says so, and who asked is remembered so that they
    /// are told how it ends. Neither undoes a request that was made.
    pub(crate) async fn asked_for(
        &self,
        who: &Principal,
        provider: &dyn RequestProvider,
        source: &str,
        request: &str,
        selection: &Selection,
    ) {
        let Some(notifier) = &self.notifier else {
            return;
        };
        let named = provider.title_name(selection.kind, selection.id);
        let title = match tokio::time::timeout(self.limit, named).await {
            Ok(Ok(title)) => Some(title),
            _ => None,
        };
        let person = self.centre_behind(notifier, who).await;
        if let Some(store) = &self.state_store {
            let one = Remembered {
                person: person.clone(),
                kind: selection.kind,
                title: title.clone(),
                at: time::now_unix(),
                told: Vec::new(),
            };
            let kept = async {
                keep(store.as_ref(), &format!("{source}/{request}"), &one).await?;
                prune(store.as_ref()).await
            };
            if let Err(error) = kept.await {
                tracing::warn!(%error, "who asked for a title could not be remembered, so they will not be told of it");
            }
        }
        let Some(title) = title else {
            tracing::warn!(
                source,
                request,
                "a title was asked for and its name could not be read, so nobody was told"
            );
            return;
        };
        let event = changed(source, request, title, selection.kind, Progress::Asked);
        // They know what they just did.
        notifier.readers().told_in_private(&person, &event);
        self.publish(event).await;
    }

    /// The request `request` of `source` was taken back: nothing more is told
    /// of it.
    pub(crate) async fn tell_no_more(&self, source: &str, request: &str) {
        let Some(store) = &self.state_store else {
            return;
        };
        if let Err(error) = forget(store.as_ref(), &format!("{source}/{request}")).await {
            tracing::warn!(%error, "a request taken back is still followed");
        }
    }

    /// Looks once at the requests remembered and tells each step that is new:
    /// its person in private, and the house by an event. Asks no service when
    /// nothing is remembered. To be called on the whole service, every little
    /// while; returns how many steps were told.
    ///
    /// # Errors
    ///
    /// When the state store cannot be read or written. What was not told
    /// is told by the next call.
    pub async fn media_requests_told(&self) -> ProviderResult<usize> {
        self.media_requests_told_at(time::now_unix()).await
    }

    async fn media_requests_told_at(&self, now: u64) -> ProviderResult<usize> {
        let (Some(store), Some(notifier)) = (self.state_store.as_deref(), &self.notifier) else {
            return Ok(0);
        };
        let mut remembered = all(store).await?;
        for (id, one) in &remembered {
            if !stays(notifier, one, now) {
                forget(store, id).await?;
            }
        }
        remembered.retain(|(_, one)| stays(notifier, one, now));
        if remembered.is_empty() {
            return Ok(0);
        }
        let (mut followed, _) = self.follow().await;
        followed.retain(|one| {
            step_of(one).is_some_and(|step| {
                remembered
                    .iter()
                    .any(|(id, asked)| *id == one.id && !asked.told.contains(&step))
            })
        });
        if followed.is_empty() {
            return Ok(0);
        }
        self.find_opens(&mut followed).await;
        let texts = I18n::load().map_err(|error| ProviderError::Invalid(error.to_string()))?;
        let mut told = 0;
        for telling in to_tell(&remembered, &followed) {
            self.tell_step(store, notifier, &texts, &telling).await?;
            told += 1;
        }
        Ok(told)
    }

    /// Tells one step. It is written as told before it is, so that a store
    /// that takes no more never makes the same message go out at every look.
    async fn tell_step(
        &self,
        store: &dyn StateStore,
        notifier: &Notifier,
        texts: &I18n,
        telling: &Telling<'_>,
    ) -> ProviderResult<()> {
        let Telling {
            remembered,
            followed,
            step,
        } = telling;
        if ends(followed.state) {
            forget(store, &followed.id).await?;
        } else {
            let mut now = (*remembered).clone();
            now.told.push(step.clone());
            keep(store, &followed.id, &now).await?;
        }
        let title = remembered.title.as_ref().unwrap_or(&followed.title);
        let request = followed
            .id
            .strip_prefix(&format!("{}/", followed.source))
            .unwrap_or(&followed.id);
        let event = changed(
            &followed.source,
            request,
            title.clone(),
            followed.kind,
            followed.state,
        );
        let readers = notifier.readers();
        let person = &remembered.person;
        if readers.reads(person, &followed.source, Capability::Requests) {
            let place = followed
                .open
                .as_ref()
                .filter(|open| readers.reads(person, &open.source, Capability::Media))
                .map_or(Target::MediaRequests, |open| Target::MediaTitle {
                    source: open.source.clone(),
                    item: open.item.clone(),
                });
            let say = |key: &str| {
                let title = clean(title, 150);
                texts.t(self.language, key).replace("{title}", &title)
            };
            let message = Message {
                kind: MessageKind::Notice,
                priority: Priority::Normal,
                recipient: Recipient::User(person_of(person).to_owned()),
                subject: say(&format!("media.told.{step}")),
                text: say(match followed.state {
                    Progress::Available => "media.told.available_text",
                    Progress::Partial => "media.told.partial_text",
                    state => next_key(state, followed.reason),
                }),
                html: None,
                dedup_key: Some(dedup_key(&format!("media.request/{}/{step}", followed.id))),
                place: Some(place),
            };
            if let Err(error) = self.tell_person(notifier, person, message).await {
                keep(store, &followed.id, remembered).await?;
                return Err(error);
            }
            readers.told_in_private(person, &event);
        }
        // Why it is stuck may change; that it is, the house was told.
        let again = followed.state == Progress::Stuck
            && remembered.told.iter().any(|told| told.starts_with("stuck"));
        if !again {
            self.publish(event).await;
        }
        Ok(())
    }

    /// Gives `message` to the owner of the notification centre `centre`. It is
    /// always listed there, once: by the routes of `[comms]` when one leads
    /// there, else directly. The other routes take it where they lead.
    async fn tell_person(
        &self,
        notifier: &Notifier,
        centre: &str,
        message: Message,
    ) -> ProviderResult<()> {
        let notice = EventKind::Message {
            message_kind: message.kind,
            priority: message.priority,
            subject: message.subject.clone(),
            text: message.text.clone(),
            source: SOURCE.to_owned(),
            delivery: 0,
            place: message.place.clone(),
        };
        let listed = || async {
            notifier
                .tell_one(centre, notice, time::now_unix())
                .await
                .map(|_| ())
        };
        let Some(comms) = &self.comms else {
            return listed().await;
        };
        if comms.lists(message.kind, message.priority) {
            return match comms.publish(SOURCE, message).await {
                Ok(_) => Ok(()),
                Err(CommsError::Refused(_)) => listed().await,
                Err(CommsError::Unavailable(error)) => Err(ProviderError::Unreachable(error)),
            };
        }
        listed().await?;
        // They were told; a route that takes it nowhere is the operator's.
        if let Err(error) = comms.publish(SOURCE, message).await {
            tracing::debug!(%error, "a message about a request went by no route");
        }
        Ok(())
    }

    /// Forgets what the people who are no longer of the house asked for.
    ///
    /// # Errors
    ///
    /// When the state store cannot be read or written.
    pub async fn forget_who_left(&self) -> ProviderResult<()> {
        let (Some(store), Some(notifier)) = (self.state_store.as_deref(), &self.notifier) else {
            return Ok(());
        };
        for (id, one) in all(store).await? {
            if !notifier.readers().still_somebody(&one.person) {
                forget(store, &id).await?;
            }
        }
        Ok(())
    }
}

/// Whether `one` is still worth following.
fn stays(notifier: &Notifier, one: &Remembered, now: u64) -> bool {
    now.saturating_sub(one.at) < KEPT_FOR && notifier.readers().still_somebody(&one.person)
}

/// The name in a [`state_key`](paapeos_core::roster::state_key).
fn person_of(key: &str) -> &str {
    key.split_once('#').map_or(key, |(name, _)| name)
}

fn changed(source: &str, request: &str, title: String, kind: Kind, state: Progress) -> EventKind {
    EventKind::RequestChanged {
        source: source.to_owned(),
        request: request.to_owned(),
        title: clean(&title, 150),
        what: match kind {
            Kind::Movie => "movie",
            Kind::Tv => "tv",
        }
        .to_owned(),
        state: state.slug().to_owned(),
    }
}

//! What one person was told, and what they choose to be told of (ADR 15, 63).
//!
//! Everything here is the caller's own: their notification centre and the
//! topics they subscribed to. A topic may be chosen only by who could read
//! its events; each event is still asked about when it is told
//! ([`Readers`](crate::events::Readers)).

use crate::events::{Notifier, SubscriptionError};
use crate::screens::notifications::{self, Notices};
use crate::screens::Texts;
use crate::Service;
use paapeos_core::access::Subject;
use paapeos_core::credentials::holder;
use paapeos_core::events::{Topic, TOPICS};
use paapeos_core::model::time;
use paapeos_core::people::Asker;
use paapeos_core::presentation::ui::Screen;
use paapeos_core::roster::state_key;
use std::collections::BTreeMap;

#[cfg(test)]
mod tests;

/// How many notifications the place shows, the newest.
const SHOWN: usize = 30;

/// The topics that are not an app's, in the order the place asks about them.
const ASKED: [Topic; TOPICS.len()] = [
    Topic::Media,
    Topic::Attention,
    Topic::Health,
    Topic::Tasks,
    Topic::Apps,
    Topic::Actions,
];

/// Whether `asker` is a device approved with a code: a program with a name of
/// its own, `<person>/<name>`, and so with notifications of its own (ADR 42).
#[must_use]
pub fn has_its_own_notices(asker: &Asker) -> bool {
    asker
        .principal()
        .is_some_and(|who| holder(&who.name) != who.name)
}

fn unavailable(error: impl std::fmt::Display) -> SubscriptionError {
    SubscriptionError::Unavailable(error.to_string())
}

impl Service {
    /// Whether `asker`, who asks as `subject`, could read the events of
    /// `topic`, and so may choose to
    /// be told of them.
    async fn may_follow(
        &self,
        asker: &Asker,
        subject: &Subject<'_>,
        topic: &Topic,
    ) -> Result<bool, SubscriptionError> {
        let Some(who) = asker.principal() else {
            return Ok(false);
        };
        Ok(match topic {
            // The view of the caller holds only the request managers they
            // read; with none there is nothing to be told of.
            Topic::Media => {
                self.allowed(asker).is_ok()
                    && self
                        .providers
                        .requests
                        .iter()
                        .any(|source| source.request_id().is_some())
            }
            Topic::App(app) => match &self.notifier {
                Some(notifier) => notifier
                    .readers()
                    .reads_app(subject, app)
                    .await
                    .map_err(unavailable)?,
                None => false,
            },
            Topic::Unknown(_) => false,
            _ => who.role.may_read(),
        })
    }

    async fn check_topics(
        &self,
        asker: &Asker,
        subject: &Subject<'_>,
        topics: impl IntoIterator<Item = &Topic>,
    ) -> Result<(), SubscriptionError> {
        for topic in topics {
            // One nobody knows is refused as such, with the list of topics.
            if !matches!(topic, Topic::Unknown(_))
                && !self.may_follow(asker, subject, topic).await?
            {
                return Err(SubscriptionError::NotTheirs(topic.clone()));
            }
        }
        Ok(())
    }

    fn own_centre(&self, asker: &Asker) -> Result<(&Notifier, String), SubscriptionError> {
        let notifier = self
            .notifier
            .as_deref()
            .ok_or_else(|| unavailable("events and notifications are off"))?;
        let who = asker
            .principal()
            .filter(|who| who.role.for_people())
            .ok_or_else(|| {
                SubscriptionError::Invalid("only a person has notifications".to_owned())
            })?;
        Ok((notifier, state_key(&who.name, asker.generation)))
    }

    /// Replaces the topics `asker`, who asks as `subject`, is told of; answers with those kept.
    ///
    /// # Errors
    ///
    /// [`SubscriptionError::NotTheirs`] names a topic whose events they could
    /// not read; the others are those of the notification centre.
    pub async fn subscribe(
        &self,
        asker: &Asker,
        subject: &Subject<'_>,
        topics: Vec<Topic>,
    ) -> Result<Vec<Topic>, SubscriptionError> {
        let (notifier, owner) = self.own_centre(asker)?;
        self.check_topics(asker, subject, &topics).await?;
        notifier.subscribe(&owner, topics).await?;
        notifier.subscriptions(&owner).await
    }

    /// Turns on or off each topic of `chosen` for `asker`, by its name, and
    /// leaves every other as it is, those of apps among them; answers with
    /// what they are told of now.
    ///
    /// # Errors
    ///
    /// As [`Service::subscribe`], for what is turned on.
    pub async fn choose_notices(
        &self,
        asker: &Asker,
        chosen: &BTreeMap<String, bool>,
    ) -> Result<Vec<Topic>, SubscriptionError> {
        let (notifier, owner) = self.own_centre(asker)?;
        let on = |topic: &Topic| chosen.get(&topic.to_string()).copied();
        let wanted: Vec<Topic> = TOPICS
            .into_iter()
            .filter(|topic| on(topic) == Some(true))
            .collect();
        // None of these is an app's, which is all the subject decides.
        self.check_topics(asker, &Subject::nobody(), &wanted)
            .await?;
        let mut topics = notifier.subscriptions(&owner).await?;
        topics.retain(|topic| on(topic).is_none());
        topics.extend(wanted);
        notifier.subscribe(&owner, topics).await?;
        notifier.subscriptions(&owner).await
    }

    /// The place of the reader's own notifications, with what they may choose
    /// to be told of. `None` for who has no notifications here: nobody signed
    /// in, or events are off. `waiting` are the devices' requests that still
    /// wait for the reader's answer.
    pub async fn notifications_screen(
        &self,
        tx: &Texts<'_>,
        subject: &Subject<'_>,
        waiting: &[String],
    ) -> Option<Screen> {
        let (notifier, owner) = self.own_centre(tx.asker).ok()?;
        let mut listed = notifier.list_for(subject, &owner, false, SHOWN).await;
        if let Ok((listed, _)) = &mut listed {
            crate::device_notices::tell(listed, waiting, time::now_unix(), tx.i18n, tx.lang);
        }
        let mut choices = Vec::new();
        if let Ok(told) = notifier.subscriptions(&owner).await {
            for topic in ASKED {
                if self
                    .may_follow(tx.asker, subject, &topic)
                    .await
                    .unwrap_or(false)
                {
                    let on = told.contains(&topic);
                    choices.push((topic, on));
                }
            }
        }
        Some(notifications::screen(
            tx,
            &Notices {
                listed: listed.map(|(listed, _)| listed).ok(),
                choices,
                its_own: has_its_own_notices(tx.asker),
                now: time::now_unix(),
            },
        ))
    }
}

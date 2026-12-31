//! What one person was told, and what they choose to be told of (ADR 15, 63).
//!
//! Everything here is the caller's own: their notification centre and the
//! topics they subscribed to. A topic may be chosen only by who could read
//! its events; each event is still asked about when it is told
//! ([`Readers`](crate::events::Readers)).

use crate::apps::AppChoice;
use crate::events::{Notifier, SubscriptionError};
use crate::screens::notifications::{self, AppNews, Notices};
use crate::screens::Texts;
use crate::Service;
use paapeos_core::access::Subject;
use paapeos_core::apps::AppId;
use paapeos_core::credentials::holder;
use paapeos_core::events::{Topic, TopicError, TOPICS};
use paapeos_core::model::time;
use paapeos_core::people::Asker;
use paapeos_core::presentation::i18n::Lang;
use paapeos_core::presentation::ui::{Block, Screen};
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
            // A person's own, where they are signed in as themselves.
            Topic::Mine(app) => self
                .apps_that_tell(asker, Lang::En)
                .await?
                .iter()
                .any(|one| one.app == *app && one.personal),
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

    /// The apps `asker` may be told of. A device approved with a code has a
    /// centre of its own, and what an app tells one person is not for it.
    async fn apps_that_tell(
        &self,
        asker: &Asker,
        lang: Lang,
    ) -> Result<Vec<AppChoice>, SubscriptionError> {
        let Some(apps) = self.installed_apps() else {
            return Ok(Vec::new());
        };
        let mut found = apps
            .that_tell(asker.principal(), lang)
            .await
            .map_err(unavailable)?;
        if !asker.is_person() || has_its_own_notices(asker) {
            for one in &mut found {
                one.personal = false;
            }
        }
        Ok(found)
    }

    /// Turns on or off what `asker` is told of the installed app `app`: its
    /// news, and what it tells them alone. What is `None` stays as it is.
    ///
    /// # Errors
    ///
    /// As [`Service::choose_notices`].
    pub async fn choose_app_notices(
        &self,
        asker: &Asker,
        app: &str,
        news: Option<bool>,
        mine: Option<bool>,
    ) -> Result<Vec<Topic>, SubscriptionError> {
        let id = AppId::new(app)
            .map_err(|_| SubscriptionError::Invalid("that is no app's id".to_owned()))?;
        let answers = [(Topic::App(id.clone()), news), (Topic::Mine(id), mine)];
        let chosen = answers
            .into_iter()
            .filter_map(|(topic, on)| Some((topic.to_string(), on?)));
        self.choose_notices(asker, &chosen.collect()).await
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
    /// leaves every other as it is; answers with what they are told of now.
    /// Turning one off is never refused.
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
        let mut topics = notifier.subscriptions(&owner).await?;
        let apps = self.apps_that_tell(asker, Lang::En).await?;
        for (name, on) in chosen {
            let topic: Topic = name
                .parse()
                .map_err(|error: TopicError| SubscriptionError::Invalid(error.to_string()))?;
            topics.retain(|kept| *kept != topic);
            if !on {
                continue;
            }
            let theirs = match &topic {
                Topic::App(app) => apps.iter().any(|one| one.app == *app),
                Topic::Mine(app) => apps.iter().any(|one| one.app == *app && one.personal),
                // None of these is an app's, which is all the subject decides.
                _ => self.may_follow(asker, &Subject::nobody(), &topic).await?,
            };
            if !theirs {
                return Err(SubscriptionError::NotTheirs(topic));
            }
            topics.push(topic);
        }
        notifier.subscribe(&owner, topics).await?;
        notifier.subscriptions(&owner).await
    }

    /// What the reader may choose to be told of, as switches that leave them
    /// at `then`: the blocks of [`notifications::choices`]. Empty for who has
    /// no notifications here, or nothing to choose.
    pub async fn notice_choices(
        &self,
        tx: &Texts<'_>,
        subject: &Subject<'_>,
        then: paapeos_core::presentation::ui::Target,
    ) -> Vec<Block> {
        let Ok((notifier, owner)) = self.own_centre(tx.asker) else {
            return Vec::new();
        };
        let (choices, apps) = self.offered_notices(tx, subject, notifier, &owner).await;
        if choices.is_empty() && apps.is_empty() {
            return Vec::new();
        }
        let notices = Notices {
            listed: None,
            choices,
            apps,
            its_own: has_its_own_notices(tx.asker),
            now: time::now_unix(),
        };
        notifications::choices(tx, &notices, then).into()
    }

    /// Each topic the reader may choose with whether they are told of it,
    /// and the installed apps they may be told of.
    async fn offered_notices(
        &self,
        tx: &Texts<'_>,
        subject: &Subject<'_>,
        notifier: &Notifier,
        owner: &str,
    ) -> (Vec<(Topic, bool)>, Vec<AppNews>) {
        let mut choices = Vec::new();
        let mut apps = Vec::new();
        if let Ok(told) = notifier.subscriptions(owner).await {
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
            let offered = self.apps_that_tell(tx.asker, tx.lang).await;
            apps.extend(offered.unwrap_or_default().into_iter().map(|one| {
                AppNews {
                    news: told.contains(&Topic::App(one.app.clone())),
                    mine: one
                        .personal
                        .then(|| told.contains(&Topic::Mine(one.app.clone()))),
                    app: one.app,
                    name: one.name,
                }
            }));
        }
        (choices, apps)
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
        let now = time::now_unix();
        let mut listed = notifier
            .list_for(subject, &owner, false, SHOWN, waiting, now)
            .await;
        if let Ok((listed, _)) = &mut listed {
            crate::device_notices::tell(listed, waiting, now, tx.i18n, tx.lang);
        }
        let (choices, apps) = self.offered_notices(tx, subject, notifier, &owner).await;
        Some(notifications::screen(
            tx,
            &Notices {
                listed: listed.map(|(listed, _)| listed).ok(),
                choices,
                apps,
                its_own: has_its_own_notices(tx.asker),
                now,
            },
        ))
    }
}

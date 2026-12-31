//! Requests of installed apps that wait for one person: the unresolved
//! events declared with `attention = true` (ADR 87).
//!
//! They are kept apart from the notification centre: whether anybody was
//! told of an event does not change what waits for them, and a program's
//! credential reads none of it.

use super::{clean_to, unavailable, AppError, AppEventIn, Apps};
use crate::screens::Texts;
use paapeos_core::access::Level as Reach;
use paapeos_core::api::apps::{AppRequest, AppRequestList};
use paapeos_core::apps::{is_web_url, item, AppId, AppRecord, LocalId, Placement};
use paapeos_core::model::time;
use paapeos_core::people::Own;
use paapeos_core::ports::{ProviderError, ProviderResult, StateStore};
use paapeos_core::presentation::format;
use paapeos_core::presentation::ui::{Action, Block, Card, CardStyle, Since, Target};
use serde::{Deserialize, Serialize};
use std::sync::Arc;

/// Where the active requests are kept in the state store.
const REQUESTS_KEY: &str = "apps/requests";
/// The most active requests kept at once.
const REQUESTS_MAX: usize = 256;

/// One unresolved event that waits for a person. The person is the key the
/// app was given for them, never a name; `None` waits for everybody who may
/// open the app.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub(super) struct Waiting {
    /// The app that asks.
    pub(super) app: AppId,
    /// The declared event.
    pub(super) event: LocalId,
    /// What the app said the request is about.
    pub(super) key: String,
    /// The app's key of the one person it is for; `None` for everybody.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub(super) person: Option<String>,
    /// What is asked.
    pub(super) text: String,
    /// When it was first seen, in unix seconds.
    pub(super) since: u64,
    /// The declared screen it opens, when one is named.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub(super) screen: Option<String>,
    /// Which thing of that screen.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub(super) item: Option<String>,
    /// The app's own `http` or `https` address, when it gave one.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub(super) url: Option<String>,
}

#[derive(Debug, Default)]
pub(super) struct RequestsData {
    loaded: bool,
    list: Vec<Waiting>,
}

async fn load(data: &mut RequestsData, state: &Option<Arc<dyn StateStore>>) -> ProviderResult<()> {
    if data.loaded {
        return Ok(());
    }
    if let Some(state) = state {
        if let Some(bytes) = state.get(REQUESTS_KEY).await? {
            data.list = serde_json::from_slice(&bytes).unwrap_or_default();
        }
    }
    data.loaded = true;
    Ok(())
}

impl Apps {
    /// Keeps the requests of `record` from one page of its events: an
    /// unresolved event declared with `attention` is added or renewed, and
    /// one resolved is taken away.
    pub(super) async fn remember_requests(
        &self,
        record: &AppRecord,
        events: &[AppEventIn],
        now: u64,
    ) -> ProviderResult<()> {
        if events.is_empty() {
            return Ok(());
        }
        let manifest = &record.app.manifest;
        let app = record.app.id();
        let mut data = self.requests.lock().await;
        load(&mut data, &self.state).await?;
        let mut changed = false;
        for event in events {
            let Some(declared) = manifest.event(event.id.as_str()) else {
                continue;
            };
            if !declared.attention {
                continue;
            }
            let key = clean_to(&event.key, 128);
            let same = |waiting: &Waiting| {
                waiting.app == *app
                    && waiting.event == event.id
                    && waiting.key == key
                    && waiting.person == event.person
            };
            if event.resolved {
                let before = data.list.len();
                data.list.retain(|waiting| !same(waiting));
                changed |= before != data.list.len();
                continue;
            }
            let screen = event
                .screen
                .as_deref()
                .and_then(|screen| manifest.widget(screen))
                .filter(|widget| widget.placement == Placement::Screen)
                .map(|widget| widget.id.to_string());
            let item = event.item.as_deref().and_then(item).map(str::to_string);
            let url = event
                .url
                .as_deref()
                .filter(|url| is_web_url(url))
                .map(str::to_string);
            let since = event.at.as_deref().and_then(time::unix).unwrap_or(now);
            let text = clean_to(&event.text, 500);
            if let Some(waiting) = data.list.iter_mut().find(|waiting| same(waiting)) {
                if waiting.text != text
                    || waiting.screen != screen
                    || waiting.item != item
                    || waiting.url != url
                {
                    waiting.text = text;
                    waiting.screen = screen;
                    waiting.item = item;
                    waiting.url = url;
                    changed = true;
                }
            } else {
                data.list.push(Waiting {
                    app: app.clone(),
                    event: event.id.clone(),
                    key,
                    person: event.person.clone(),
                    text,
                    since,
                    screen,
                    item,
                    url,
                });
                changed = true;
            }
        }
        if changed {
            let extra = data.list.len().saturating_sub(REQUESTS_MAX);
            if extra > 0 {
                data.list.drain(..extra);
            }
            if let Some(state) = &self.state {
                let bytes = serde_json::to_vec(&data.list)
                    .map_err(|error| ProviderError::Invalid(error.to_string()))?;
                state.put(REQUESTS_KEY, bytes).await?;
            }
        }
        Ok(())
    }

    /// The app `app` was removed: its requests go with it.
    pub(super) async fn forget_requests(&self, app: &AppId) -> ProviderResult<()> {
        let mut data = self.requests.lock().await;
        load(&mut data, &self.state).await?;
        let before = data.list.len();
        data.list.retain(|waiting| waiting.app != *app);
        if before != data.list.len() {
            if let Some(state) = &self.state {
                let bytes = serde_json::to_vec(&data.list)
                    .map_err(|error| ProviderError::Invalid(error.to_string()))?;
                state.put(REQUESTS_KEY, bytes).await?;
            }
        }
        Ok(())
    }

    /// The requests waiting for the person `tx` is built for, in `tx`'s
    /// language. A program's credential reads none.
    ///
    /// # Errors
    ///
    /// [`AppError::Unavailable`] when the store cannot be read.
    pub async fn requests(&self, tx: &Texts<'_>) -> Result<AppRequestList, AppError> {
        if !self.enabled() || !tx.asker.is_person() {
            return Ok(AppRequestList::default());
        }
        let Some(owner) = tx.asker.storage_owner(Own::Apps) else {
            return Ok(AppRequestList::default());
        };
        let list = {
            let mut data = self.requests.lock().await;
            load(&mut data, &self.state).await.map_err(unavailable)?;
            data.list.clone()
        };
        if list.is_empty() {
            return Ok(AppRequestList::default());
        }
        let lang = tx.lang.code();
        let records = self.records(tx.caller).await?;
        let mut found = Vec::new();
        for record in records {
            if !record.app.enabled()
                || !self.shown(&record, tx.caller, Reach::Read)
                || record.app.manifest.events.is_empty()
            {
                continue;
            }
            let app = record.app.id();
            if !list.iter().any(|waiting| &waiting.app == app) {
                continue;
            }
            let key = self
                .person_for(app, &owner)
                .await
                .map_err(|error| AppError::Unavailable(error.to_string()))?;
            let manifest = &record.app.manifest;
            let info = &manifest.app;
            let name = info.names.pick(&info.name, lang).to_string();
            for waiting in list.iter().filter(|waiting| &waiting.app == app) {
                if waiting
                    .person
                    .as_deref()
                    .is_some_and(|person| person != key)
                {
                    continue;
                }
                if !manifest
                    .event(waiting.event.as_str())
                    .is_some_and(|declared| declared.attention)
                {
                    continue;
                }
                let target = waiting
                    .screen
                    .as_deref()
                    .and_then(|screen| manifest.place(screen))
                    .map(|widget| manifest.target_of(widget, waiting.item.as_deref()))
                    .or_else(|| {
                        info.places
                            .first()
                            .and_then(|place| manifest.place(place.as_str()))
                            .map(|widget| manifest.target_of(widget, None))
                    });
                let url = target
                    .as_ref()
                    .and_then(request_url)
                    .or_else(|| waiting.url.clone());
                found.push(AppRequest {
                    app: app.clone(),
                    name: name.clone(),
                    text: waiting.text.clone(),
                    since: time::rfc3339(waiting.since),
                    target,
                    url,
                });
            }
        }
        found.sort_by(|a, b| {
            a.since
                .cmp(&b.since)
                .then_with(|| a.app.cmp(&b.app))
                .then_with(|| a.text.cmp(&b.text))
        });
        Ok(AppRequestList { requests: found })
    }

    /// The requests waiting for the reader as one panel of cards; nothing
    /// when no app has a request.
    pub async fn request_blocks(&self, tx: &Texts<'_>) -> Vec<Block> {
        let Ok(list) = self.requests(tx).await else {
            return Vec::new();
        };
        if list.requests.is_empty() {
            return Vec::new();
        }
        let now = self.clock.now_unix();
        let cards = list
            .requests
            .iter()
            .map(|one| {
                let since = time::unix(&one.since).map(|unix| {
                    let at = time::rfc3339(unix);
                    let pattern = tx.t("attention.since");
                    let text = pattern
                        .replace("{time}", &tx.lasting(now.abs_diff(unix)))
                        .replace("{at}", &format::timestamp(&at));
                    Since { at, pattern, text }
                });
                let action = one.url.as_ref().map(|url| Action {
                    label: tx.t("apps.requests.open"),
                    url: url.clone(),
                    target: one.target.clone(),
                });
                Card {
                    title: one.text.clone(),
                    eyebrow: Some(one.name.clone()),
                    target: one.target.clone(),
                    since,
                    action,
                    ..Card::default()
                }
            })
            .collect();
        vec![Block::Cards {
            title: tx.t("apps.requests"),
            style: CardStyle::Panel,
            cards,
        }]
    }
}

/// Where an app-screen target opens as a page of the server.
fn request_url(target: &Target) -> Option<String> {
    let Target::AppScreen { app, screen, item } = target else {
        return None;
    };
    let mut url = format!("/apps/{app}/screens/{screen}");
    if let Some(item) = item {
        url.push_str("?item=");
        url.push_str(item);
    }
    Some(url)
}

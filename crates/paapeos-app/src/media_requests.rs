//! Media acquisition. An operator asks; so does whom a rule of access grants
//! the actions of a source (ADR 49). The older way, still read, delegates this
//! one action to a particular viewer device session, never to a viewer name.
use crate::media_follow::Looked;
use crate::{ActionError, Admission, Service};
use futures::future::join_all;
use paapeos_core::media_requests::{Availability, Search, Selection, Source};
use paapeos_core::model::{time, AuditEvent, AuditOutcome, Principal, Role};
use paapeos_core::ports::{ProviderError, ProviderResult};
use paapeos_core::service::Capability;
use serde::Serialize;
use std::time::Instant;

/// Why a request could not be submitted.
#[derive(Debug)]
pub enum RequestError {
    /// Authentication, permissions or a blocked title.
    Forbidden,
    /// Missing confirmation or invalid selection.
    Invalid,
    /// The chosen source does not exist.
    Missing,
    /// The provider did not confirm submission.
    Upstream,
    /// No subtitle manager open to the caller offers the language.
    Language,
    /// Something of the request arrived, or it was refused: it is over.
    Finished,
    /// The caller was throttled or the audit log was unavailable.
    Action(ActionError),
}

/// What came of asking for a title.
#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub struct Submitted {
    /// Where the title is now.
    pub state: Availability,
    /// `<source>/<request id>`, when this made a request.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub request: Option<String>,
    /// The language of the subtitle that is asked for once it arrives.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub subtitle: Option<String>,
}

impl Service {
    /// Grant only media requests to these comma-separated device session
    /// identifiers. The empty list denies all viewer writes. A rule of
    /// access that grants `operate` on a source does the same for a person,
    /// with no list to keep (ADR 49).
    #[must_use]
    pub fn with_media_request_sessions(mut self, sessions: &str) -> Self {
        self.media_request_sessions = sessions
            .split(',')
            .map(str::trim)
            .filter(|id| !id.is_empty())
            .map(str::to_owned)
            .collect();
        self
    }

    /// Whether `who` asks the service `source` for what `capability` brings
    /// (titles, subtitles), as far as they go; a source that is not given to
    /// them is `None`.
    pub(crate) fn may_request(
        &self,
        who: &Principal,
        device: Option<&str>,
        source: Option<&str>,
        capability: Capability,
    ) -> bool {
        self.audit_log.is_some()
            && (who.role.may_act()
                || source.is_some_and(|id| self.granted_to_act(id, capability))
                || (who.role == Role::Viewer
                    && device
                        .is_some_and(|id| self.media_request_sessions.iter().any(|v| v == id))))
    }

    /// Whether `who` may submit to any request manager.
    pub(crate) fn can_request(&self, who: &Principal, device: Option<&str>) -> bool {
        self.providers.requests.iter().any(|source| {
            self.may_request(who, device, Some(&source.source), Capability::Requests)
                && self.operates(&source.source, Capability::Requests)
        })
    }

    /// The text of a search, from who may search.
    pub(crate) fn search_text<'a>(
        &self,
        who: &Principal,
        query: &'a str,
    ) -> ProviderResult<&'a str> {
        if !self.browses_media(who.role) {
            return Err(ProviderError::Unauthorized("sign in first".into()));
        }
        let query = query.trim();
        if query.is_empty() || query.chars().count() > 120 || query.chars().any(char::is_control) {
            return Err(ProviderError::Invalid("invalid search text".into()));
        }
        Ok(query)
    }

    /// Find works and report whether this caller may request them. A work
    /// that is in the library, or part of it, says what opens it. Only a
    /// verified, live device session may be passed as device.
    ///
    /// # Errors
    ///
    /// Only who signed in may search, a member in their view. The query must
    /// be short and nonempty.
    pub async fn search_media_requests(
        &self,
        who: &Principal,
        device: Option<&str>,
        query: &str,
    ) -> ProviderResult<Search> {
        let mut found = self.find_wanted(who, device, query).await?;
        self.show_wanted(who, &mut found);
        Ok(found)
    }

    /// What the request managers find, before it is shown to anybody.
    pub(crate) async fn find_wanted(
        &self,
        who: &Principal,
        device: Option<&str>,
        query: &str,
    ) -> ProviderResult<Search> {
        let query = self.search_text(who, query)?;
        let sources = self.providers.requests.iter().filter_map(|source| {
            let id = source.request_id()?.to_owned();
            Some(async move {
                let (items, error) =
                    match tokio::time::timeout(self.limit, source.search_titles(query)).await {
                        Ok(Ok(items)) => (items, None),
                        _ => (Vec::new(), Some("search unavailable".to_string())),
                    };
                Source {
                    id,
                    name: source.name(),
                    url: source.request_url(),
                    items,
                    error,
                    tells_titles: source.tells_titles(),
                }
            })
        });
        let mut sources = join_all(sources).await;
        self.open_matches(&mut sources).await;
        Ok(Search {
            sources,
            can_request: self.can_request(who, device),
        })
    }

    /// Gives each work that is in the library what opens it.
    async fn open_matches(&self, sources: &mut [Source]) {
        let (at, looked): (Vec<(usize, usize)>, Vec<Looked<'_>>) = sources
            .iter()
            .enumerate()
            .flat_map(|(source, found)| {
                let items = found.items.iter().enumerate();
                items.map(move |(item, found)| ((source, item), found))
            })
            .filter(|(_, found)| {
                matches!(found.state, Availability::Available | Availability::Partial)
            })
            .map(|(at, found)| {
                let looked = Looked {
                    kind: found.kind,
                    title: &found.title,
                    tmdb: found.tmdb,
                    tvdb: found.tvdb,
                };
                (at, looked)
            })
            .unzip();
        let opens = self.opens_of(&looked).await;
        for ((source, item), open) in at.into_iter().zip(opens) {
            sources[source].items[item].open = open;
        }
    }

    /// Writes down an attempt at `action`, and tells who follows actions.
    pub(crate) async fn note(
        &self,
        who: &Principal,
        action: &str,
        target: &str,
        outcome: AuditOutcome,
    ) -> Result<(), RequestError> {
        let not_audited = || {
            RequestError::Action(ActionError::NotAudited(
                "media request audit unavailable".into(),
            ))
        };
        let event = AuditEvent {
            id: String::new(),
            via: None,
            reason: None,
            actor: who.name.clone(),
            at: time::rfc3339(time::now_unix()),
            action: action.into(),
            target: target.into(),
            operation: None,
            outcome,
        };
        let audit = self.audit_log.as_ref().ok_or_else(not_audited)?;
        audit
            .record(event.clone())
            .await
            .map_err(|_| not_audited())?;
        self.ran(&event).await;
        Ok(())
    }

    /// Lets `who` attempt `action`, as often as the limit allows; without an
    /// audit log nobody.
    pub(crate) async fn admit_ask(
        &self,
        who: &Principal,
        action: &str,
        target: &str,
    ) -> Result<(), RequestError> {
        if self.audit_log.is_none() {
            return Err(RequestError::Action(ActionError::NotAudited(
                "media request audit unavailable".into(),
            )));
        }
        let retry_after = match self
            .throttle
            .admit(&who.name, self.action_limit, Instant::now())
        {
            Admission::Allowed => return Ok(()),
            Admission::FirstOver(retry_after) => {
                let over = AuditOutcome::Refused("request limit exceeded".into());
                self.note(who, action, target, over).await?;
                retry_after
            }
            Admission::Over(retry_after) => retry_after,
        };
        Err(RequestError::Action(ActionError::TooMany { retry_after }))
    }

    /// Submit an explicitly confirmed selection, and remember who asked. Only
    /// the authentication layer may supply a verified live device session.
    ///
    /// # Errors
    ///
    /// Refused, invalid, throttled, unavailable source, a subtitle's language
    /// nobody offers, or audit failure.
    pub async fn request_media(
        &self,
        who: &Principal,
        device: Option<&str>,
        source: &str,
        selection: &Selection,
    ) -> Result<Submitted, RequestError> {
        const AUDIT: &str = "media.request";
        let shown: String = source.escape_default().take(80).collect();
        let seasons = match selection.seasons.as_deref() {
            Some(seasons) if selection.is_whole() => {
                let numbers: Vec<String> = seasons.iter().map(|n| format!("s{n}")).collect();
                format!(" {}", numbers.join(","))
            }
            _ => String::new(),
        };
        let target = format!("{shown} {:?} {}{seasons}", selection.kind, selection.id);
        let note = |outcome| self.note(who, AUDIT, &target, outcome);
        let refused = |why: &str| note(AuditOutcome::Refused(why.into()));
        self.admit_ask(who, AUDIT, &target).await?;
        let provider = self
            .providers
            .requests
            .iter()
            .find(|p| p.request_id() == Some(source));
        let id = provider.map(|p| p.source.as_str());
        if !self.may_request(who, device, id, Capability::Requests) {
            refused("requests not granted").await?;
            return Err(RequestError::Forbidden);
        }
        if !selection.confirm || !selection.is_whole() {
            refused("invalid or unconfirmed selection").await?;
            return Err(RequestError::Invalid);
        }
        let Some(provider) = provider else {
            refused("unknown source").await?;
            return Err(RequestError::Missing);
        };
        if !self.operates(&provider.source, Capability::Requests) {
            refused("source granted for reading").await?;
            return Err(RequestError::Forbidden);
        }
        let wish = match selection.subtitle.as_deref() {
            None => None,
            Some(language) => {
                let wish = self.wish(who, language).await;
                if wish.is_none() {
                    refused("no such language of subtitles").await?;
                    return Err(RequestError::Language);
                }
                wish
            }
        };
        note(AuditOutcome::Requested).await?;
        let ask =
            provider.request_title_as(selection.kind, selection.id, selection.seasons.as_deref());
        let asked = match tokio::time::timeout(self.limit, ask).await {
            Ok(Ok(asked)) => asked,
            // A season the series does not have.
            Ok(Err(ProviderError::NotFound(_))) if selection.seasons.is_some() => {
                refused("no such title or season").await?;
                return Err(RequestError::Invalid);
            }
            _ => {
                note(AuditOutcome::Failed(
                    "request unconfirmed by provider".into(),
                ))
                .await?;
                return Err(RequestError::Upstream);
            }
        };
        let mut subtitle = None;
        if let Some(request) = &asked.request {
            let title = (selection.kind, selection.id);
            let now = time::now_unix();
            match self.remember(who, source, request, title, wish, now).await {
                Ok(()) => subtitle.clone_from(&selection.subtitle),
                // The request stands; only an operator can take it back.
                Err(error) => tracing::warn!(%error, "who asked for a title was not kept"),
            }
        }
        let recorded = note(AuditOutcome::Succeeded).await;
        // It was asked for, whether or not that could be written.
        if let Some(request) = &asked.request {
            self.asked_for(who, provider.provider.as_ref(), source, request, selection)
                .await;
        }
        recorded?;
        Ok(Submitted {
            state: asked.state,
            request: asked.request.map(|request| format!("{source}/{request}")),
            subtitle,
        })
    }
}

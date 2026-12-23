//! The pictures of titles the house does not have, which the request manager
//! serves. Knowing a title's number opens nothing: a picture is given only to
//! whom a search showed the title, or who may read a request for it. Anything
//! else is answered as not found, whatever another person searched.

use crate::media_titles::{offered, PICTURES_AT_ONCE};
use crate::{bounded, Service};
use paapeos_core::media_catalog::{Picture, PictureKind};
use paapeos_core::media_requests::{Search, Tracked, Wanted, WantedTitle};
use paapeos_core::model::{Principal, Role};
use paapeos_core::people::Asker;
use paapeos_core::ports::{ProviderError, ProviderResult, RequestProvider};
use std::collections::{HashMap, HashSet, VecDeque};
use std::sync::{Mutex, MutexGuard, PoisonError};
use std::time::{Duration, Instant};

/// How long a search result opens its picture, and how many of one person's.
const SHOWN_FOR: Duration = Duration::from_secs(3600);
const SHOWN: usize = 200;
/// How long the requests of a manager are taken as read.
const ASKED_FOR: Duration = Duration::from_secs(60);

/// Who a search was answered to.
type Person = (String, Role);

/// What was shown of the titles the house does not have.
#[derive(Default)]
pub(crate) struct Wanteds(Mutex<Seen>);

#[derive(Default)]
struct Seen {
    /// The search results of each person, with their source, the oldest first.
    shown: HashMap<Person, VecDeque<(Instant, String, Wanted)>>,
    /// The titles in the requests of each source. Who may read the source may
    /// read all of them.
    asked: HashMap<String, (Instant, HashSet<Wanted>)>,
}

fn person(who: &Principal) -> Person {
    (who.name.clone(), who.role)
}

impl Wanteds {
    fn seen(&self) -> MutexGuard<'_, Seen> {
        self.0.lock().unwrap_or_else(PoisonError::into_inner)
    }

    fn show(&self, who: &Principal, source: &str, titles: impl Iterator<Item = Wanted>) {
        let mut seen = self.seen();
        // Whoever searched nothing for a while leaves nothing behind.
        seen.shown.retain(|_, titles| {
            titles.retain(|(at, ..)| at.elapsed() < SHOWN_FOR);
            !titles.is_empty()
        });
        let shown = seen.shown.entry(person(who)).or_default();
        for title in titles {
            shown.retain(|(_, from, known)| (from.as_str(), *known) != (source, title));
            shown.push_back((Instant::now(), source.to_owned(), title));
        }
        while shown.len() > SHOWN {
            shown.pop_front();
        }
    }

    fn was_shown(&self, who: &Principal, source: &str, title: Wanted) -> bool {
        self.seen().shown.get(&person(who)).is_some_and(|titles| {
            titles.iter().any(|(at, from, known)| {
                *known == title && from == source && at.elapsed() < SHOWN_FOR
            })
        })
    }

    /// Takes what a request manager says was asked of it.
    pub(crate) fn asked(&self, source: &str, requests: &[Tracked]) -> HashSet<Wanted> {
        let titles: HashSet<Wanted> = requests
            .iter()
            .filter_map(|one| {
                let kind = one.kind;
                Some(Wanted {
                    kind,
                    id: one.tmdb?,
                })
            })
            .collect();
        let asked = (Instant::now(), titles.clone());
        self.seen().asked.insert(source.to_owned(), asked);
        titles
    }

    fn asked_lately(&self, source: &str) -> Option<HashSet<Wanted>> {
        let seen = self.seen();
        let (at, titles) = seen.asked.get(source)?;
        (at.elapsed() < ASKED_FOR).then(|| titles.clone())
    }
}

fn no_picture() -> ProviderError {
    ProviderError::NotFound("no such picture".into())
}

impl Service {
    /// Gives what a search found the address of its picture, and remembers
    /// that it was shown to `who`.
    pub(crate) fn show_wanted(&self, who: &Principal, found: &mut Search) {
        for source in &mut found.sources {
            let mut titles = Vec::with_capacity(source.items.len());
            for item in &mut source.items {
                let title = Wanted {
                    kind: item.kind,
                    id: item.id,
                };
                item.picture = item.poster.then(|| title.address(&source.id));
                titles.push(title);
            }
            if !titles.is_empty() {
                self.wanted.show(who, &source.id, titles.into_iter());
            }
        }
    }

    /// The same, of one title read to be asked for.
    pub(crate) fn show_title(&self, who: &Principal, source: &str, title: &mut WantedTitle) {
        let wanted = Wanted {
            kind: title.kind,
            id: title.id,
        };
        title.picture = title.poster.then(|| wanted.address(source));
        self.wanted.show(who, source, std::iter::once(wanted));
    }

    /// One picture of a title that a search showed the asker, or that is in a
    /// request they may read, from the request manager itself. `item` is a
    /// [`Wanted`] title.
    ///
    /// # Errors
    ///
    /// A requester who did not sign in, an unknown source, a title they were
    /// not shown, a picture there is none of, a width that is not offered, or
    /// a provider failure.
    pub async fn wanted_picture(
        &self,
        asker: &Asker,
        source: &str,
        item: &str,
        kind: PictureKind,
        width: u32,
    ) -> ProviderResult<Picture> {
        self.allowed(asker)?;
        offered(width)?;
        let item = item.to_owned();
        self.wanted_pictures(asker, source, &[&item], kind, width)
            .await
            .and_then(|mut read| read.pop())
            .map_or_else(|| Err(no_picture()), |(_, picture)| picture)
    }

    /// The pictures of `items`, each with its own answer; `None` when no
    /// request manager the asker reads is called `source`. Only for whom
    /// [`Service::allowed`] let through, at a width that is offered.
    pub(crate) async fn wanted_pictures(
        &self,
        asker: &Asker,
        source: &str,
        items: &[&String],
        kind: PictureKind,
        width: u32,
    ) -> Option<Vec<(String, ProviderResult<Picture>)>> {
        let who = asker.principal()?;
        let provider = self
            .providers
            .requests
            .iter()
            .find(|provider| provider.request_id() == Some(source))?
            .provider
            .as_ref();
        let named: Vec<(&String, Option<Wanted>, bool)> = items
            .iter()
            .map(|item| {
                let title = item.parse().ok();
                let shown = title.is_some_and(|one| self.wanted.was_shown(who, source, one));
                (*item, title, shown)
            })
            .collect();
        // The requests are read once for all of them, and only when needed.
        let unseen = |(_, title, shown): &(_, Option<Wanted>, bool)| title.is_some() && !shown;
        let asked = if named.iter().any(unseen) {
            self.asked_of(provider, source).await
        } else {
            Ok(HashSet::new())
        };
        let asked = &asked;
        let read = named.into_iter().map(|(item, title, shown)| async move {
            let picture = match (title, asked) {
                (Some(title), _) if shown => {
                    self.kept_wanted(provider, source, title, kind, width).await
                }
                (Some(title), Ok(asked)) if asked.contains(&title) => {
                    self.kept_wanted(provider, source, title, kind, width).await
                }
                (Some(_), Err(error)) => Err(error.clone()),
                _ => Err(no_picture()),
            };
            (item.clone(), picture)
        });
        Some(bounded(read, PICTURES_AT_ONCE).await)
    }

    async fn asked_of(
        &self,
        provider: &dyn RequestProvider,
        source: &str,
    ) -> ProviderResult<HashSet<Wanted>> {
        if let Some(asked) = self.wanted.asked_lately(source) {
            return Ok(asked);
        }
        let requests = self.timed(provider.tracked()).await?;
        Ok(self.wanted.asked(source, &requests))
    }

    async fn kept_wanted(
        &self,
        provider: &dyn RequestProvider,
        source: &str,
        title: Wanted,
        kind: PictureKind,
        width: u32,
    ) -> ProviderResult<Picture> {
        let key = (source.to_owned(), title.to_string(), kind, width);
        self.kept(
            key,
            provider.wanted_picture(title.kind, title.id, kind, width),
        )
        .await
    }
}

#[cfg(test)]
mod tests;

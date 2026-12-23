//! The places of films and series (ADR 64), each put together for the asker
//! of the texts: the use cases of [`crate::media_titles`] admit them and read
//! only the sources of their view, and the screens are drawn over that.

use crate::access::Decision;
use crate::screens::titles::{self, LibraryView, Offers, OpenAt, Players, TitleView, Watching};
use crate::screens::Texts;
use crate::Service;
use paapeos_core::media_catalog::{valid_id, Title, TitleDetail, TitleKind};
use paapeos_core::media_subtitles::{Source, Work, WorkKind};
use paapeos_core::people::Asker;
use paapeos_core::ports::ProviderError;
use paapeos_core::presentation::ui::Screen;
use paapeos_core::service::Capability;

/// How many titles a page of a library holds.
const PAGE: usize = 60;

/// How it went to put a place of films and series together.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum MediaPlace {
    /// It is what was asked for.
    Shown,
    /// The asker does not browse media.
    Refused,
    /// There is no such source, library or title for the asker.
    Unknown,
    /// The media source did not answer.
    Silent,
}

impl Service {
    /// Whether `asker` has films and series to open: they browse media, and a
    /// source of their view has a catalogue.
    #[must_use]
    pub fn has_titles(&self, asker: &Asker) -> bool {
        self.allowed(asker).is_ok()
            && self
                .providers
                .media
                .iter()
                .any(|provider| provider.catalog_id().is_some())
    }

    /// Films and series: what to go on with and the libraries.
    pub async fn media_home_screen(&self, tx: &Texts<'_>) -> (MediaPlace, Screen) {
        match self.media_home(tx.asker).await {
            Ok(home) => (MediaPlace::Shown, titles::home(tx, &home)),
            Err(_) => (MediaPlace::Refused, titles::not_shown(tx)),
        }
    }

    /// One page of a library, from `offset`.
    pub async fn media_library_screen(
        &self,
        tx: &Texts<'_>,
        source: &str,
        library: &str,
        offset: usize,
    ) -> (MediaPlace, Screen) {
        if !valid_id(library) {
            return (MediaPlace::Unknown, titles::not_found(tx));
        }
        let name = async {
            let provider = self.catalog_source(source).ok()?;
            let libraries = tokio::time::timeout(self.limit, provider.catalog_libraries());
            libraries
                .await
                .ok()?
                .ok()?
                .into_iter()
                .find(|known| known.id == library)
                .map(|known| known.title)
        };
        let page = self.media_titles(tx.asker, source, library, offset, PAGE);
        // Admission comes first: nothing is asked for who is refused.
        if self.allowed(tx.asker).is_err() {
            return (MediaPlace::Refused, titles::not_shown(tx));
        }
        let (page, name) = tokio::join!(page, name);
        match page {
            Ok(page) => {
                let view = LibraryView {
                    source: source.to_owned(),
                    library: library.to_owned(),
                    name: name.unwrap_or_else(|| tx.t("titles.title")),
                    page,
                };
                (MediaPlace::Shown, titles::library(tx, &view))
            }
            Err(error) => self.no_media_place(tx, source, &error),
        }
    }

    /// The page of one title.
    pub async fn media_title_screen(
        &self,
        tx: &Texts<'_>,
        source: &str,
        item: &str,
    ) -> (MediaPlace, Screen) {
        if self.allowed(tx.asker).is_err() {
            return (MediaPlace::Refused, titles::not_shown(tx));
        }
        if !valid_id(item) {
            return (MediaPlace::Unknown, titles::not_found(tx));
        }
        match self.title_view(tx.asker, source, item).await {
            Ok(view) => (MediaPlace::Shown, titles::title(tx, &view)),
            Err(error) => self.no_media_place(tx, source, &error),
        }
    }

    /// One title with what its page shows around it. The series and the
    /// season of an episode are read beside it, and leave their part of the
    /// page out when they cannot be.
    async fn title_view(
        &self,
        asker: &Asker,
        source: &str,
        item: &str,
    ) -> Result<TitleView, ProviderError> {
        let detail = self.media_title(asker, source, item).await?;
        let title = &detail.title;
        let mut seasons = Vec::new();
        let mut following = Vec::new();
        let around = matches!(title.kind, TitleKind::Season | TitleKind::Episode);
        if let Some(series) = title.series_id.as_deref().filter(|_| around) {
            if let Ok(series) = self.media_title(asker, source, series).await {
                seasons = series.children;
            }
        }
        if let (TitleKind::Episode, Some(number)) = (title.kind, title.episode) {
            let season = seasons
                .iter()
                .find(|season| season.season.is_some() && season.season == title.season);
            if let Some(season) = season {
                if let Ok(season) = self.media_title(asker, source, &season.id).await {
                    let after = |other: &Title| other.episode.is_some_and(|other| other > number);
                    following = season.children;
                    following.retain(after);
                }
            }
        }
        let offers = self.title_offers(asker, source, &detail).await;
        Ok(TitleView {
            source: source.to_owned(),
            detail,
            seasons,
            following,
            offers,
        })
    }

    /// What the page of a title offers beside what it says of it, read side
    /// by side; a part that cannot be read leaves the others. A film and an
    /// episode offer all of it; a series and a season only watching the
    /// episode that comes next.
    async fn title_offers(&self, asker: &Asker, source: &str, detail: &TitleDetail) -> Offers {
        let title = &detail.title;
        let own = matches!(title.kind, TitleKind::Film | TitleKind::Episode);
        let watched = if own {
            Some(title)
        } else {
            detail.next.as_ref()
        };
        let watch = async {
            match watched {
                Some(title) => self.watching(asker, source, title).await,
                None => None,
            }
        };
        let subtitles = async {
            if own {
                self.title_subtitles(asker, title).await
            } else {
                Vec::new()
            }
        };
        let (watch, subtitles) = tokio::join!(watch, subtitles);
        Offers {
            watch,
            open: own.then(|| self.title_address(source, &title.id)).flatten(),
            subtitles,
        }
    }

    /// Watching `title` on another device; `None` for a source that has
    /// nothing to play it on.
    async fn watching(&self, asker: &Asker, source: &str, title: &Title) -> Option<Watching> {
        let provider = self
            .providers
            .media
            .iter()
            .find(|provider| provider.catalog_id() == Some(source))?;
        // What the action will ask.
        let may = asker.principal().is_some_and(|who| {
            self.may_act_on(who, &provider.source, Some(Capability::Media)) == Decision::Allowed
        });
        let players = if may {
            let read = self.media_players(asker).await.ok()?;
            let of = read.sources.into_iter().find(|one| one.id == source)?;
            if of.error.is_some() {
                Players::Silent
            } else {
                let mut players = of.players;
                players.retain(|player| player.controllable);
                if players.is_empty() && of.apps.is_empty() {
                    return None;
                }
                Players::Listed(players)
            }
        } else if provider.player_apps().is_empty() {
            return None;
        } else {
            Players::NotAllowed
        };
        Some(Watching {
            title: title.clone(),
            source: provider.name(),
            players,
            latest: self.media_watch_latest(asker, source, &title.id),
        })
    }

    /// The title in its source's own web application, when the source knows
    /// an address for people and this caller is given it.
    fn title_address(&self, source: &str, item: &str) -> Option<OpenAt> {
        let provider = self.catalog_source(source).ok()?;
        let url = provider
            .title_page(item)
            .filter(|url| !self.withholds(url))?;
        Some(OpenAt {
            name: provider.name(),
            url,
        })
    }

    /// What every subtitle manager says of a film or an episode; nothing
    /// without a manager, or without an id to ask by.
    async fn title_subtitles(&self, asker: &Asker, title: &Title) -> Vec<Source> {
        let episode = title.kind == TitleKind::Episode;
        let work = Work {
            kind: if episode {
                WorkKind::Episode
            } else {
                WorkKind::Film
            },
            tmdb: title.ids.tmdb,
            tvdb: title.ids.tvdb,
            imdb: title.ids.imdb.clone(),
            season: title.season.filter(|_| episode),
            episode: title.episode.filter(|_| episode),
        };
        let Some(who) = asker.principal() else {
            return Vec::new();
        };
        match self.subtitles_of(who, None, &work).await {
            Ok(listing) => listing.sources,
            Err(_) => Vec::new(),
        }
    }

    /// The page in place of one that could not be read. The error itself is
    /// not shown: it may name an address of the media server.
    fn no_media_place(
        &self,
        tx: &Texts<'_>,
        source: &str,
        error: &ProviderError,
    ) -> (MediaPlace, Screen) {
        let name = self
            .providers
            .media
            .iter()
            .find(|provider| provider.catalog_id() == Some(source))
            .map(|provider| provider.name());
        match (error, name) {
            (ProviderError::NotFound(_) | ProviderError::Unsupported(_), _) | (_, None) => {
                (MediaPlace::Unknown, titles::not_found(tx))
            }
            (_, Some(name)) => (MediaPlace::Silent, titles::silent(tx, &name)),
        }
    }
}

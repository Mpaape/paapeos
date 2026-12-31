//! The richer catalogue a television draws: the home screen, the titles of a
//! library, one title, and its pictures. Admitted like the flat catalogue
//! ([`crate::media_catalog`]): a member reads only a source in their view.

use crate::{bounded, Service};
use futures::future::{join3, join_all};
use paapeos_core::media_catalog::{
    picture_type, HomeHero, HomeShelf, HomeShelfKind, HomeSource, MediaHome, Picture, PictureKind,
    Pictures, ShelfKind, Title, TitleDetail, TitlePage, PICTURE_MAX, PICTURE_WIDTHS,
};
use paapeos_core::people::Asker;
use paapeos_core::ports::{DownloadProvider, MediaProvider, ProviderError, ProviderResult};
use std::collections::{HashMap, VecDeque};
use std::future::Future;
use std::sync::{Mutex, MutexGuard, PoisonError};
use std::time::{Duration, Instant};

/// How many titles a shelf of the home screen holds.
const SHELF: usize = 20;
/// How many pictures are asked in one request.
pub const PICTURES_AT_MOST: usize = 24;
/// How many of them are read at the same time.
pub(crate) const PICTURES_AT_ONCE: usize = 6;
/// How many pictures are kept, how many bytes of them in all, and for how long.
const KEPT: usize = 200;
const KEPT_BYTES: usize = 64 * 1024 * 1024;
const KEPT_FOR: Duration = Duration::from_secs(3600);
/// How long it is remembered that there is no such picture, and of how many.
const NONE_FOR: Duration = Duration::from_secs(600);
const NONE_KEPT: usize = 1000;
/// The same, that a source serves no pictures at all. It is a setting of that
/// program: once it is turned on, its pictures come soon.
const REFUSED_FOR: Duration = Duration::from_secs(60);

/// Source, item, kind and width.
pub(crate) type Key = (String, String, PictureKind, u32);

/// The pictures read last, so that a screen drawn again does not ask the
/// media server again. Whoever reads it was admitted to the source first.
#[derive(Default)]
pub(crate) struct PictureCache(Mutex<Kept>);

#[derive(Default)]
struct Kept {
    pictures: HashMap<Key, (Instant, Picture)>,
    /// The keys, the one read longest ago first.
    order: VecDeque<Key>,
    /// The size of all of them together.
    bytes: usize,
    /// What a source answered that has no such picture to give.
    none: HashMap<Key, (Instant, ProviderError)>,
}

impl PictureCache {
    fn lock(&self) -> MutexGuard<'_, Kept> {
        self.0.lock().unwrap_or_else(PoisonError::into_inner)
    }

    fn get(&self, key: &Key) -> Option<Picture> {
        let kept = self.lock();
        kept.pictures
            .get(key)
            .filter(|(read, _)| read.elapsed() < KEPT_FOR)
            .map(|(_, picture)| picture.clone())
    }

    fn put(&self, key: Key, picture: Picture) {
        let mut kept = self.lock();
        kept.bytes += picture.bytes.len();
        let replaced = kept.pictures.insert(key.clone(), (Instant::now(), picture));
        if let Some((_, replaced)) = replaced {
            kept.bytes -= replaced.bytes.len();
            kept.order.retain(|other| *other != key);
        }
        kept.order.push_back(key);
        while kept.order.len() > KEPT || kept.bytes > KEPT_BYTES {
            let Some(oldest) = kept.order.pop_front() else {
                break;
            };
            if let Some((_, gone)) = kept.pictures.remove(&oldest) {
                kept.bytes -= gone.bytes.len();
            }
        }
    }

    /// The error of a source that said lately that there is no such picture.
    fn none(&self, key: &Key) -> Option<ProviderError> {
        let kept = self.lock();
        let (said, error) = kept.none.get(key)?;
        let held = match error {
            ProviderError::Unsupported(_) => REFUSED_FOR,
            _ => NONE_FOR,
        };
        (said.elapsed() < held).then(|| error.clone())
    }

    /// Whether `source`, asked lately, said that it serves no pictures, and
    /// none of its own is kept.
    pub(crate) fn refused_by(&self, source: &str) -> bool {
        let kept = self.lock();
        let refused = kept.none.iter().any(|((from, ..), (said, error))| {
            from == source
                && said.elapsed() < NONE_FOR
                && matches!(error, ProviderError::Unsupported(_))
        });
        let served = kept
            .pictures
            .iter()
            .any(|((from, ..), (read, _))| from == source && read.elapsed() < KEPT_FOR);
        refused && !served
    }

    fn put_none(&self, key: Key, error: ProviderError) {
        let mut kept = self.lock();
        kept.none.retain(|_, (said, _)| said.elapsed() < NONE_FOR);
        if kept.none.len() >= NONE_KEPT {
            let oldest = kept.none.iter().min_by_key(|(_, (said, _))| *said);
            if let Some(oldest) = oldest.map(|(key, _)| key.clone()) {
                kept.none.remove(&oldest);
            }
        }
        kept.none.insert(key, (Instant::now(), error));
    }
}

/// What one source puts on the home screen.
struct Part {
    source: HomeSource,
    shelves: Vec<HomeShelf>,
}

impl Service {
    /// One call to a media source, within the time limit.
    pub(crate) async fn timed<T>(
        &self,
        call: impl Future<Output = ProviderResult<T>>,
    ) -> ProviderResult<T> {
        tokio::time::timeout(self.limit, call)
            .await
            .unwrap_or_else(|_| {
                Err(ProviderError::Timeout(
                    "the media server did not answer in time".into(),
                ))
            })
    }

    /// The home screen of every source the asker browses: what to continue,
    /// what was added last, and a shelf for each library.
    ///
    /// # Errors
    ///
    /// A requester who did not sign in. A source that fails says so in the
    /// answer.
    pub async fn media_home(&self, asker: &Asker) -> ProviderResult<MediaHome> {
        self.allowed(asker)?;
        let parts = join_all(self.providers.media.iter().filter_map(|provider| {
            let id = provider.catalog_id()?.to_owned();
            Some(self.source_home(provider.provider.as_ref(), id))
        }))
        .await;
        let mut home = MediaHome::default();
        for part in parts.into_iter().flatten() {
            home.sources.push(part.source);
            home.shelves.extend(part.shelves);
        }
        home.hero = hero(&home.shelves);
        Ok(home)
    }

    /// The shelves of one source; `None` when it has no catalogue of titles.
    async fn source_home(&self, provider: &dyn MediaProvider, id: String) -> Option<Part> {
        let shelf = |kind| self.timed(provider.catalog_shelf(kind, SHELF));
        let libraries = async {
            let libraries = self.timed(provider.catalog_libraries()).await?;
            let pages = join_all(libraries.into_iter().map(|library| async {
                let page = self
                    .timed(provider.catalog_titles(&library.id, 0, SHELF))
                    .await;
                (library, page)
            }))
            .await;
            Ok::<_, ProviderError>(pages)
        };
        let (going_on, recent, libraries) = join3(
            shelf(ShelfKind::Continue),
            shelf(ShelfKind::Recent),
            libraries,
        )
        .await;
        let mut part = Part {
            source: HomeSource {
                id,
                name: provider.name(),
                error: None,
            },
            shelves: Vec::new(),
        };
        // Without its libraries the source did not answer: no shelves.
        let libraries = match libraries {
            Ok(libraries) => libraries,
            Err(ProviderError::Unsupported(_)) => return None,
            Err(error) => {
                part.source.error = Some(error.to_string());
                return Some(part);
            }
        };
        // A shelf that fails alone is left out and said.
        let failed = |part: &mut Part, error: ProviderError| {
            if !matches!(error, ProviderError::Unsupported(_)) {
                part.source.error.get_or_insert(error.to_string());
            }
        };
        let plain = |kind, id: &str, source: &str, mut items: Vec<Title>| {
            items.truncate(SHELF);
            HomeShelf {
                id: id.to_owned(),
                kind,
                source: source.to_owned(),
                title: None,
                library: None,
                library_kind: None,
                items,
                more: false,
            }
        };
        for (kind, name, answer) in [
            (HomeShelfKind::Continue, "continue", going_on),
            (HomeShelfKind::Recent, "recent", recent),
        ] {
            match answer {
                Ok(items) if !items.is_empty() => {
                    let shelf = plain(kind, name, &part.source.id, items);
                    part.shelves.push(shelf);
                }
                Ok(_) => {}
                Err(error) => failed(&mut part, error),
            }
        }
        for (library, page) in libraries {
            match page {
                Ok(page) if !page.items.is_empty() => {
                    let mut shelf = plain(
                        HomeShelfKind::Library,
                        &format!("{}/{}", part.source.id, library.id),
                        &part.source.id,
                        page.items,
                    );
                    shelf.title = Some(library.title);
                    shelf.library = Some(library.id);
                    shelf.library_kind = Some(library.kind);
                    shelf.more = page.next_offset.is_some();
                    part.shelves.push(shelf);
                }
                Ok(_) => {}
                Err(error) => failed(&mut part, error),
            }
        }
        Some(part)
    }

    /// A page of the films or series of a library.
    ///
    /// # Errors
    ///
    /// A requester who did not sign in, an unknown source or library, or a
    /// provider failure.
    pub async fn media_titles(
        &self,
        asker: &Asker,
        source: &str,
        library: &str,
        offset: usize,
        limit: usize,
    ) -> ProviderResult<TitlePage> {
        self.allowed(asker)?;
        let provider = self.catalog_source(source)?;
        self.timed(provider.catalog_titles(library, offset, limit.clamp(1, 100)))
            .await
    }

    /// One title, with its seasons or episodes and the next to watch.
    ///
    /// # Errors
    ///
    /// A requester who did not sign in, an unknown source or title, or a
    /// provider failure.
    pub async fn media_title(
        &self,
        asker: &Asker,
        source: &str,
        item: &str,
    ) -> ProviderResult<TitleDetail> {
        self.allowed(asker)?;
        let provider = self.catalog_source(source)?;
        self.timed(provider.catalog_title(item)).await
    }

    /// One picture of a title, at one of [`PICTURE_WIDTHS`].
    ///
    /// # Errors
    ///
    /// A requester who did not sign in, an unknown source or picture, a width
    /// that is not offered, or a provider failure.
    pub async fn media_picture(
        &self,
        asker: &Asker,
        source: &str,
        item: &str,
        kind: PictureKind,
        width: u32,
    ) -> ProviderResult<Picture> {
        self.allowed(asker)?;
        offered(width)?;
        if let Ok(provider) = self.catalog_source(source) {
            return self.kept_picture(provider, source, item, kind, width).await;
        }
        let provider: &dyn DownloadProvider = self
            .providers
            .downloads
            .iter()
            .find(|provider| provider.source == source)
            .map(|provider| provider.provider.as_ref())
            .ok_or_else(|| ProviderError::NotFound("media source unavailable".into()))?;
        let key = (source.to_owned(), item.to_owned(), kind, width);
        self.kept(key, provider.download_picture(item, width)).await
    }

    /// Up to [`PICTURES_AT_MOST`] pictures of one kind and width, of a
    /// catalogue's titles or of those a request manager found or was asked
    /// for (each named as [`paapeos_core::media_requests::Wanted`] is).
    ///
    /// # Errors
    ///
    /// As [`Service::media_picture`], for more items than that, and when the
    /// source could be asked about none of them.
    pub async fn media_pictures(
        &self,
        asker: &Asker,
        source: &str,
        items: &[String],
        kind: PictureKind,
        width: u32,
    ) -> ProviderResult<Pictures> {
        self.allowed(asker)?;
        offered(width)?;
        if items.len() > PICTURES_AT_MOST {
            return Err(ProviderError::Unsupported(format!(
                "at most {PICTURES_AT_MOST} pictures at a time"
            )));
        }
        let mut wanted: Vec<&String> = Vec::with_capacity(items.len());
        for item in items {
            if !wanted.contains(&item) {
                wanted.push(item);
            }
        }
        let read = match self.catalog_source(source) {
            Ok(provider) => {
                bounded(
                    wanted.into_iter().map(|item| async move {
                        let picture = self.kept_picture(provider, source, item, kind, width);
                        (item.clone(), picture.await)
                    }),
                    PICTURES_AT_ONCE,
                )
                .await
            }
            Err(unknown) => self
                .wanted_pictures(asker, source, &wanted, kind, width)
                .await
                .ok_or(unknown)?,
        };
        let mut answer = Pictures::default();
        let mut unanswered = None;
        for (item, picture) in read {
            match picture {
                Ok(picture) => answer.pictures.push((item, picture)),
                // Said to be in neither list, so that it is asked again.
                Err(error) if error.is_transient() => unanswered = Some(error),
                Err(error @ ProviderError::Unauthorized(_)) => return Err(error),
                Err(_) => answer.missing.push(item),
            }
        }
        match unanswered {
            Some(error) if answer.pictures.is_empty() && answer.missing.is_empty() => Err(error),
            _ => Ok(answer),
        }
    }

    /// A picture from the cache, or from the source and then kept. Only after
    /// admission to the source.
    async fn kept_picture(
        &self,
        provider: &dyn MediaProvider,
        source: &str,
        item: &str,
        kind: PictureKind,
        width: u32,
    ) -> ProviderResult<Picture> {
        let key = (source.to_owned(), item.to_owned(), kind, width);
        self.kept(key, provider.catalog_picture(item, kind, width))
            .await
    }

    /// The picture kept under `key`, or what `read` answers, then kept; that
    /// there is none is kept too, for less long. Only after admission to it:
    /// the cache does not know who asks.
    pub(crate) async fn kept(
        &self,
        key: Key,
        read: impl Future<Output = ProviderResult<Picture>>,
    ) -> ProviderResult<Picture> {
        if let Some(picture) = self.pictures.get(&key) {
            return Ok(picture);
        }
        if let Some(error) = self.pictures.none(&key) {
            return Err(error);
        }
        let mut picture = self.timed(read).await.inspect_err(|error| {
            // Any other failure may pass, and is asked again.
            if matches!(
                error,
                ProviderError::NotFound(_) | ProviderError::Unsupported(_)
            ) {
                self.pictures.put_none(key.clone(), error.clone());
            }
        })?;
        // Held here too, whatever an adapter lets through.
        picture.content_type = picture_type(&picture.content_type)
            .filter(|_| picture.bytes.len() <= PICTURE_MAX)
            .ok_or_else(|| ProviderError::Invalid("not a picture that may be served".into()))?
            .to_owned();
        self.pictures.put(key, picture.clone());
        Ok(picture)
    }
}

pub(crate) fn offered(width: u32) -> ProviderResult<()> {
    if PICTURE_WIDTHS.contains(&width) {
        Ok(())
    } else {
        Err(ProviderError::Unsupported(
            "no picture of that width".into(),
        ))
    }
}

/// The first title to continue, else the first added that has a backdrop.
fn hero(shelves: &[HomeShelf]) -> Option<HomeHero> {
    let first = |kind: HomeShelfKind, backdrop: bool| {
        shelves
            .iter()
            .filter(|shelf| shelf.kind == kind)
            .find_map(|shelf| {
                let title = shelf
                    .items
                    .iter()
                    .find(|title| !backdrop || title.pictures.contains(&PictureKind::Backdrop))?;
                Some(HomeHero {
                    source: shelf.source.clone(),
                    title: title.clone(),
                })
            })
    };
    first(HomeShelfKind::Continue, false).or_else(|| first(HomeShelfKind::Recent, true))
}

#[cfg(test)]
mod tests;

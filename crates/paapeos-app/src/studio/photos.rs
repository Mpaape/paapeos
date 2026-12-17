//! Each person's own photos (ADR 29).
//!
//! A library belongs to the one person its service names
//! (`options.person`, declared by the operator, ADR 31). Only a caller with
//! exactly that name, signed in as a person of any role (a member too), or a
//! program that person granted their photos, reads it: an operator reads no
//! one else's, a machine none, and a caller nobody knows (an open server
//! without a token) none. Nothing here
//! is cached across callers, logged, audited or published on the event bus.

use crate::{section, Service};
use paapeos_core::people::{Asker, Own};
use paapeos_core::ports::ProviderError;
use paapeos_core::studio::photos::{
    self, PhotoAccount, PhotoLibraryEntry, PhotoMatches, PhotoSearch, PhotosView, Thumbnail,
    RECENT, SEARCH_MAX,
};

/// Why a photo could not be had.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum PhotoError {
    /// No such library of the caller's, or no such item of theirs. Someone
    /// else's library reads the same as one that does not exist.
    NotFound,
    /// What was asked is not valid, with why.
    Invalid(String),
    /// The library could not be read.
    Failed(ProviderError),
}

impl std::fmt::Display for PhotoError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            PhotoError::NotFound => f.write_str("no such photo library or item of yours"),
            PhotoError::Invalid(why) => f.write_str(why),
            PhotoError::Failed(error) => write!(f, "{error}"),
        }
    }
}

impl std::error::Error for PhotoError {}

/// Whether `asker` reads the photos of the person `account` belongs to.
fn owns(asker: &Asker, account: &PhotoAccount) -> bool {
    asker.owner(Own::Photos) == Some(account.person.as_str())
}

impl Service {
    /// The caller's own photo libraries.
    fn photo_accounts<'a>(
        &'a self,
        asker: &'a Asker,
    ) -> impl Iterator<Item = &'a PhotoAccount> + 'a {
        self.providers
            .photos
            .iter()
            .filter(move |account| owns(asker, account))
    }

    /// The caller's own libraries: counts, the newest items and albums,
    /// each read now under the time limit. Empty for anyone else.
    pub async fn photos(&self, asker: &Asker) -> PhotosView {
        let reads = self.photo_accounts(asker).map(|account| async move {
            let library = &account.library;
            let (counts, recent, albums) = tokio::join!(
                section(Some(library.counts()), self.limit),
                section(Some(library.recent(RECENT)), self.limit),
                section(Some(library.albums()), self.limit),
            );
            PhotoLibraryEntry {
                service: account.service.clone(),
                name: account.name.clone(),
                counts,
                recent,
                albums,
            }
        });
        PhotosView {
            configured: !self.providers.photos.is_empty(),
            libraries: futures::future::join_all(reads).await,
        }
    }

    /// What the caller's own libraries find for `query`.
    ///
    /// # Errors
    ///
    /// [`PhotoError::Invalid`] for an empty or too long search.
    pub async fn photo_search(
        &self,
        asker: &Asker,
        query: &str,
    ) -> Result<PhotoSearch, PhotoError> {
        let query = photos::query(query).map_err(PhotoError::Invalid)?;
        let reads = self.photo_accounts(asker).map(|account| {
            let query = query.clone();
            async move {
                PhotoMatches {
                    service: account.service.clone(),
                    name: account.name.clone(),
                    found: section(Some(account.library.search(&query, SEARCH_MAX)), self.limit)
                        .await,
                }
            }
        });
        let libraries = futures::future::join_all(reads).await;
        Ok(PhotoSearch { query, libraries })
    }

    /// A small image of item `id` of the caller's library `service`.
    ///
    /// # Errors
    ///
    /// [`PhotoError::NotFound`] when the library is not the caller's or
    /// the item is not theirs; [`PhotoError::Failed`] when the library
    /// could not be read.
    pub async fn photo_thumbnail(
        &self,
        asker: &Asker,
        service: &str,
        id: &str,
    ) -> Result<Thumbnail, PhotoError> {
        if !photos::valid_id(id) {
            return Err(PhotoError::NotFound);
        }
        let Some(account) = self
            .photo_accounts(asker)
            .find(|account| account.service == service)
        else {
            return Err(PhotoError::NotFound);
        };
        match tokio::time::timeout(self.limit, account.library.thumbnail(id)).await {
            Ok(Ok(thumbnail)) => Ok(thumbnail),
            Ok(Err(ProviderError::NotFound(_))) => Err(PhotoError::NotFound),
            Ok(Err(error)) => Err(PhotoError::Failed(error)),
            Err(_) => Err(PhotoError::Failed(ProviderError::Timeout(
                "the photo library did not answer in time".into(),
            ))),
        }
    }
}

#[cfg(test)]
mod tests;

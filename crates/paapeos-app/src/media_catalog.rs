//! Direct-play media catalogue, for whoever signed in, over the sources they
//! are given: a member only those a rule of access grants them (ADR 49).

use crate::Service;
use futures::future::join_all;
use paapeos_core::media_catalog::{Catalog, CatalogPage, CatalogSource, MediaContent};
use paapeos_core::model::Role;
use paapeos_core::people::Asker;
use paapeos_core::ports::{MediaProvider, ProviderError, ProviderResult};

impl Service {
    /// Whether `role` browses media here: who reads every module, and who
    /// else signed in where the service was cut for them, so that its sources
    /// are the ones granted to them.
    pub(crate) fn browses_media(&self, role: Role) -> bool {
        role.may_read() || (role.for_people() && self.view.is_some())
    }

    pub(crate) fn allowed(&self, asker: &Asker) -> ProviderResult<()> {
        if asker
            .principal()
            .is_some_and(|who| self.browses_media(who.role))
        {
            Ok(())
        } else {
            Err(ProviderError::Unauthorized("sign in first".into()))
        }
    }

    /// Read the catalogue libraries of all configured playback sources.
    ///
    /// # Errors
    ///
    /// A requester who did not sign in as a person, or their program, is
    /// refused.
    pub async fn media_catalog(&self, asker: &Asker) -> ProviderResult<Catalog> {
        self.allowed(asker)?;
        let sources = self.providers.media.iter().filter_map(|provider| {
            let id = provider.catalog_id()?.to_owned();
            Some(async move {
                let (libraries, error) = match provider.catalog_libraries().await {
                    Ok(libraries) => (libraries, None),
                    Err(error) => (Vec::new(), Some(error.to_string())),
                };
                CatalogSource {
                    id,
                    name: provider.name(),
                    libraries,
                    error,
                    plays_here: provider.plays_here(),
                }
            })
        });
        Ok(Catalog {
            sources: join_all(sources).await,
        })
    }

    pub(crate) fn catalog_source(&self, source: &str) -> ProviderResult<&dyn MediaProvider> {
        self.providers
            .media
            .iter()
            .find(|provider| provider.catalog_id() == Some(source))
            .map(|provider| provider.provider.as_ref())
            .ok_or_else(|| ProviderError::NotFound("media source unavailable".into()))
    }

    /// The id of the service behind the media source `source`, when `asker`
    /// has its media here. Asks nothing of the service.
    #[must_use]
    pub fn media_service(&self, asker: &Asker, source: &str) -> Option<&str> {
        self.allowed(asker).ok()?;
        self.providers
            .media
            .iter()
            .find(|provider| provider.catalog_id() == Some(source))
            .map(|provider| provider.source.as_str())
    }

    /// Read one bounded catalogue page.
    ///
    /// # Errors
    ///
    /// A requester who did not sign in, an unknown source, or a provider failure.
    pub async fn media_catalog_items(
        &self,
        asker: &Asker,
        source: &str,
        library: &str,
        offset: usize,
        limit: usize,
    ) -> ProviderResult<CatalogPage> {
        self.allowed(asker)?;
        self.catalog_source(source)?
            .catalog_items(library, offset, limit.clamp(1, 100))
            .await
    }

    /// Resolve an item to its direct-play object.
    ///
    /// # Errors
    ///
    /// A requester who did not sign in, an unknown item, or a provider failure.
    pub async fn media_catalog_open(
        &self,
        asker: &Asker,
        source: &str,
        library: &str,
        item: &str,
    ) -> ProviderResult<MediaContent> {
        self.allowed(asker)?;
        self.catalog_source(source)?.open_media(library, item).await
    }
}

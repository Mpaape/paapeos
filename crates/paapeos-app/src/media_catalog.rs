//! Direct-play media catalogue. The requester must have the same signed-in
//! read role that exposes the household media module.

use crate::Service;
use futures::future::join_all;
use paapeos_core::media_catalog::{Catalog, CatalogPage, CatalogSource, MediaContent};
use paapeos_core::people::Asker;
use paapeos_core::ports::{MediaProvider, ProviderError, ProviderResult};

fn allowed(asker: &Asker) -> ProviderResult<()> {
    if asker.principal().is_some_and(|who| who.role.may_read()) {
        Ok(())
    } else {
        Err(ProviderError::Unauthorized(
            "sign in as a media reader".into(),
        ))
    }
}

impl Service {
    /// Read the catalogue libraries of all configured playback sources.
    ///
    /// # Errors
    ///
    /// A requester who does not have media read access is refused.
    pub async fn media_catalog(&self, asker: &Asker) -> ProviderResult<Catalog> {
        allowed(asker)?;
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
                }
            })
        });
        Ok(Catalog {
            sources: join_all(sources).await,
        })
    }

    fn catalog_source(&self, source: &str) -> ProviderResult<&dyn MediaProvider> {
        self.providers
            .media
            .iter()
            .find(|provider| provider.catalog_id() == Some(source))
            .map(|provider| provider.provider.as_ref())
            .ok_or_else(|| ProviderError::NotFound("media source unavailable".into()))
    }

    /// Read one bounded catalogue page.
    ///
    /// # Errors
    ///
    /// A requester without media read access, an unknown source, or a provider failure.
    pub async fn media_catalog_items(
        &self,
        asker: &Asker,
        source: &str,
        library: &str,
        offset: usize,
        limit: usize,
    ) -> ProviderResult<CatalogPage> {
        allowed(asker)?;
        self.catalog_source(source)?
            .catalog_items(library, offset, limit.clamp(1, 100))
            .await
    }

    /// Resolve an item to its direct-play object.
    ///
    /// # Errors
    ///
    /// A requester without media read access, an unknown item, or a provider failure.
    pub async fn media_catalog_open(
        &self,
        asker: &Asker,
        source: &str,
        library: &str,
        item: &str,
    ) -> ProviderResult<MediaContent> {
        allowed(asker)?;
        self.catalog_source(source)?.open_media(library, item).await
    }
}

//! Films and series of a Jellyfin server by name, and by what other services
//! call them.
//!
//! Both are `GET /Items` with `searchTerm`, asked in the name of the
//! configured user at the root of what that person sees. An API key alone
//! would see everything; with `userId` the server leaves out the libraries,
//! ratings and tags that person may not see:
//!
//! - 10.9.11, `AddUserToQuery` of
//!   <https://github.com/jellyfin/jellyfin/blob/v10.9.11/Emby.Server.Implementations/Library/LibraryManager.cs>;
//! - 12.4, where a search goes through providers that apply the same rules,
//!   <https://github.com/jellyfin/jellyfin/blob/v12.4/Emby.Server.Implementations/Library/Search/SearchManager.cs>.
//!
//! Neither version filters by another service's id (`hasTmdbId` and the like
//! only say that there is one), so a title is searched by name, which the
//! server also looks for in the original name, and only an item whose own
//! `ProviderIds` hold the id asked for is accepted.

use super::titles::{items, titles, FIELDS};
use super::Jellyfin;
use paapeos_core::media_catalog::{Title, TitleKind};
use paapeos_core::ports::ProviderResult;

/// Items looked at for one title.
const FOUND: usize = 100;

impl Jellyfin {
    /// The first `limit` items of `types` the person sees whose name holds
    /// `query`.
    async fn named(&self, query: &str, types: &str, limit: usize) -> ProviderResult<Vec<Title>> {
        let query = query.trim();
        // The server takes an empty term for none, and lists everything.
        if query.is_empty() || limit == 0 {
            return Ok(Vec::new());
        }
        let user = self.user().await?;
        let body = self
            .get(
                "/Items",
                &[
                    ("userId", &user),
                    ("searchTerm", query),
                    ("recursive", "true"),
                    ("includeItemTypes", types),
                    // Or a server that groups films shows their collection.
                    ("collapseBoxSetItems", "false"),
                    ("limit", &limit.to_string()),
                    ("fields", FIELDS),
                    ("enableTotalRecordCount", "false"),
                ],
            )
            .await?;
        Ok(titles(items(&body)?, None))
    }

    /// At most `limit` films and series whose name holds `query`.
    pub(super) async fn search(&self, query: &str, limit: usize) -> ProviderResult<Vec<Title>> {
        let mut found = self.named(query, "Movie,Series", limit).await?;
        found.retain(|one| matches!(one.kind, TitleKind::Film | TitleKind::Series));
        found.truncate(limit);
        Ok(found)
    }

    /// The id of the series with this `tvdb` id, or else of the film with
    /// this `tmdb` id.
    pub(super) async fn find(
        &self,
        title: &str,
        tmdb: Option<u64>,
        tvdb: Option<u64>,
    ) -> ProviderResult<Option<String>> {
        let (types, kind) = match (tvdb, tmdb) {
            (Some(_), _) => ("Series", TitleKind::Series),
            (None, Some(_)) => ("Movie", TitleKind::Film),
            (None, None) => return Ok(None),
        };
        Ok(self
            .named(title, types, FOUND)
            .await?
            .into_iter()
            .filter(|one| one.kind == kind)
            .find(|one| match tvdb {
                Some(id) => one.ids.tvdb == Some(id),
                None => one.ids.tmdb == tmdb,
            })
            .map(|one| one.id))
    }
}

#[cfg(test)]
#[path = "search_tests.rs"]
mod tests;

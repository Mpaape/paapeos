//! One search over what the house has and what can be asked for (ADR 62):
//! the catalogue sources beside the request managers. Admitted like the
//! search of the request managers ([`crate::media_requests`]).

use crate::Service;
use futures::future::{join, join_all};
use paapeos_core::media_catalog::TitleKind;
use paapeos_core::media_requests::{Everywhere, Held, Kind, Match};
use paapeos_core::model::Principal;
use paapeos_core::ports::{ProviderError, ProviderResult};

/// Titles asked of each catalogue source.
const AT_MOST: usize = 20;

impl Service {
    /// The films and series named like `query` that the house holds, source by
    /// source, and what the request managers find that the house does not
    /// list. A source that fails says so and the others still answer; one
    /// that does not search is left out. Only a verified, live device session
    /// may be passed as device.
    ///
    /// # Errors
    ///
    /// Only who signed in may search, a member in their view. The query must
    /// be short and nonempty.
    pub async fn media_search(
        &self,
        who: &Principal,
        device: Option<&str>,
        query: &str,
    ) -> ProviderResult<Everywhere> {
        let query = self.search_text(who, query)?;
        let house = join_all(self.providers.media.iter().filter_map(|source| {
            let id = source.catalog_id()?.to_owned();
            Some(async move {
                let asked = source.catalog_search(query, AT_MOST);
                let (mut items, error) = match tokio::time::timeout(self.limit, asked).await {
                    Ok(Ok(items)) => (items, None),
                    Ok(Err(ProviderError::Unsupported(_))) => return None,
                    _ => (Vec::new(), Some("search unavailable".to_string())),
                };
                items.truncate(AT_MOST);
                Some(Held {
                    source: id,
                    name: source.name(),
                    items,
                    error,
                })
            })
        }));
        let (house, ask) = join(house, self.find_wanted(who, device, query)).await;
        let house: Vec<Held> = house.into_iter().flatten().collect();
        let mut ask = ask?;
        for source in &mut ask.sources {
            source.items.retain(|found| !listed(&house, found));
        }
        self.show_wanted(who, &mut ask);
        Ok(Everywhere { house, ask })
    }
}

/// Whether the house lists what a request manager found: the same kind of work
/// with the same TMDB or TVDB id. Never by name.
fn listed(house: &[Held], found: &Match) -> bool {
    let kind = match found.kind {
        Kind::Movie => TitleKind::Film,
        Kind::Tv => TitleKind::Series,
    };
    let same = |one: Option<u64>, other: Option<u64>| one.is_some() && one == other;
    house.iter().flat_map(|source| &source.items).any(|title| {
        title.kind == kind && (same(found.tmdb, title.ids.tmdb) || same(found.tvdb, title.ids.tvdb))
    })
}

#[cfg(test)]
mod tests;

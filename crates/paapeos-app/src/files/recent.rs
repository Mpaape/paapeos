//! A person's recent files (ADR 93): what they last did through paapeOS,
//! kept for them alone in the server's own state. What somebody changes on
//! the storage itself is not seen here.

use super::timed;
use super::write::{Filing, Finished, Who};
use crate::Service;
use paapeos_core::files::{
    FilesRefusal, FilesRefusalKind, Recent, RecentAct, Recents, RelPath, RECENT_DEFAULT, RECENT_MAX,
};
use paapeos_core::model::time;
use paapeos_core::people::Asker;
use paapeos_core::ports::ProviderError;
use serde::{Deserialize, Serialize};

/// Where the recent files of a person are, by their key.
const RECENT: &str = "files/recent/";
/// Doing the same thing again within this many seconds is one time: a
/// player asks for a film in hundreds of pieces.
const SAME_SECONDS: u64 = 600;
/// How many entries are looked at at the same time.
const AT_ONCE: usize = 8;

/// One thing done, as it is kept.
#[derive(Debug, Clone, Serialize, Deserialize)]
struct Done {
    service: String,
    path: RelPath,
    act: RecentAct,
    at: u64,
    #[serde(default)]
    program: Option<String>,
}

impl Filing {
    async fn done_by(&self, key: &str) -> Vec<Done> {
        let Some(store) = &self.store else {
            return Vec::new();
        };
        match store.get(&format!("{RECENT}{key}")).await {
            Ok(Some(bytes)) => serde_json::from_slice(&bytes).unwrap_or_default(),
            _ => Vec::new(),
        }
    }

    /// Puts what `who` did with `path` first among their recent files. A
    /// store that fails loses this entry and stops nothing.
    pub(super) async fn remember(&self, who: &Who, service: &str, path: &RelPath, act: RecentAct) {
        let Some(store) = &self.store else { return };
        let _one_at_a_time = self.part.recent.lock().await;
        let now = time::now_unix();
        let mut done = self.done_by(&who.key).await;
        let same = |one: &Done| one.service == service && one.path == *path;
        if done.first().is_some_and(|last| {
            same(last) && last.act == act && now.saturating_sub(last.at) < SAME_SECONDS
        }) {
            return;
        }
        done.retain(|one| !same(one));
        done.insert(
            0,
            Done {
                service: service.to_string(),
                path: path.clone(),
                act,
                at: now,
                program: who.program.clone(),
            },
        );
        done.truncate(RECENT_MAX);
        let kept = match serde_json::to_vec(&done) {
            Ok(bytes) => store.put(&format!("{RECENT}{}", who.key), bytes).await,
            Err(_) => return,
        };
        if let Err(error) = kept {
            tracing::warn!(%error, "somebody's recent files could not be kept");
        }
    }
}

impl Service {
    /// What the caller last did with their files, the newest first, at most
    /// `limit`: only what is still there, of the sources that are still
    /// theirs.
    ///
    /// # Errors
    ///
    /// `NotFound` for a caller who reads nobody's files.
    pub async fn file_recent(&self, asker: &Asker, limit: Option<usize>) -> Finished<Recents> {
        let who = Who::of(asker).ok_or_else(|| {
            FilesRefusal::new(FilesRefusalKind::NotFound, "you read nobody's files")
        })?;
        let limit = limit.unwrap_or(RECENT_DEFAULT).clamp(1, RECENT_MAX);
        let sources = self.file_sources(asker);
        let mut looks = self.filing().done_by(&who.key).await;
        looks.retain(|done| sources.iter().any(|one| one.service == done.service));
        let mut found = Recents::default();
        for some in looks.chunks(AT_ONCE) {
            let entries = some.iter().map(|done| {
                let source = sources.iter().find(|one| one.service == done.service);
                async move {
                    match source {
                        Some(source) => timed(self.limit, source.library.item(&done.path)).await,
                        None => Err(ProviderError::NotFound(String::new())),
                    }
                }
            });
            let entries = futures::future::join_all(entries).await;
            for (done, entry) in some.iter().zip(entries) {
                match entry {
                    Ok(entry) => found.recent.push(Recent {
                        service: done.service.clone(),
                        entry,
                        act: done.act,
                        at: time::rfc3339(done.at),
                        program: done.program.clone(),
                    }),
                    Err(ProviderError::NotFound(_)) => {}
                    Err(_) if found.failed.contains(&done.service) => {}
                    Err(_) => found.failed.push(done.service.clone()),
                }
            }
            if found.recent.len() >= limit {
                found.recent.truncate(limit);
                break;
            }
        }
        Ok(found)
    }
}

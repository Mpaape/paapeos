//! Since when the pending sectors of each disk are the number they are.
//!
//! A pending sector is one that a disk could not read once and waits to try
//! again: a count that stands still for days is a line of the disk, one that
//! grows is news. A disk only says how many there are now, so the last count
//! of each is kept here, with when it changed, and outlives a restart where
//! the server keeps a state.

use paapeos_core::model::{time, Disk};
use paapeos_core::ports::StateStore;
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use std::collections::HashMap;
use tokio::sync::Mutex;

/// Where the counts are kept in the state store, one record a disk.
const KEPT: &str = "storage/pending/";

/// For how long a count that grew is news, in seconds.
const NEWS: u64 = 86_400;

/// The count of one disk.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
struct Count {
    /// How many are pending.
    now: u64,
    /// Since when, in seconds since 1970.
    since: u64,
    /// How many were before they grew; `None` when this is the first count,
    /// or when it fell.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    before: Option<u64>,
}

impl Count {
    /// The count after `pending` was read at `at`; `None` when it stands.
    fn after(kept: Option<Count>, pending: u64, at: u64) -> Option<Count> {
        match kept {
            Some(kept) if kept.now == pending => None,
            Some(kept) => {
                // What grows twice in a day grew from the first count.
                let recent = at.saturating_sub(kept.since) < NEWS;
                let from = kept.before.filter(|_| recent).unwrap_or(kept.now);
                Some(Count {
                    now: pending,
                    since: at,
                    before: (pending > kept.now).then_some(from),
                })
            }
            None => Some(Count {
                now: pending,
                since: at,
                before: None,
            }),
        }
    }
}

/// The counts of every disk seen.
#[derive(Default)]
pub(crate) struct Sectors(Mutex<HashMap<String, Count>>);

fn key(disk: &Disk) -> String {
    let digest = Sha256::digest(
        [disk.machine.as_str(), disk.device.as_str()]
            .join("\0")
            .as_bytes(),
    );
    let hash: String = digest[..12].iter().map(|b| format!("{b:02x}")).collect();
    format!("{KEPT}{hash}")
}

impl Sectors {
    /// Says of each of `disks`, read at `now`, since when its pending sectors
    /// are that number, and how many there were before when they grew within
    /// the last day.
    pub async fn mark(&self, disks: &mut [Disk], store: Option<&dyn StateStore>, now: u64) {
        let mut counts = self.0.lock().await;
        for disk in disks {
            let Some(pending) = disk.pending_sectors else {
                continue;
            };
            let key = key(disk);
            if let (false, Some(store)) = (counts.contains_key(&key), store) {
                match store.get(&key).await {
                    Ok(bytes) => {
                        let read = bytes.and_then(|bytes| serde_json::from_slice(&bytes).ok());
                        counts.extend(read.map(|count| (key.clone(), count)));
                    }
                    // Counted again from nothing, it would be said to stand
                    // since now: nothing is said instead.
                    Err(error) => {
                        tracing::warn!(%error, "the last count of pending sectors cannot be read");
                        continue;
                    }
                }
            }
            let kept = counts.get(&key).copied();
            // A disk without any was never news and is not kept.
            if kept.is_none() && pending == 0 {
                continue;
            }
            let read_at = disk.read_at.as_deref().and_then(time::unix).unwrap_or(now);
            if let Some(count) = Count::after(kept, pending, read_at.min(now)) {
                counts.insert(key.clone(), count);
                if let (Some(store), Ok(bytes)) = (store, serde_json::to_vec(&count)) {
                    if let Err(error) = store.put(&key, bytes).await {
                        tracing::warn!(%error, "the count of pending sectors is not kept");
                    }
                }
            }
            if let Some(count) = counts.get(&key).filter(|_| pending > 0) {
                disk.pending_since = Some(time::rfc3339(count.since));
                disk.pending_before = count
                    .before
                    .filter(|_| now.saturating_sub(count.since) < NEWS);
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use paapeos_core::model::Health;
    use paapeos_store::MemoryStore;

    const DAY: u64 = 86_400;
    const NOW: u64 = 1_798_761_600;

    fn disk(pending: u64) -> Disk {
        Disk {
            machine: "nas".into(),
            device: "sdb".into(),
            smart_passed: Some(true),
            pending_sectors: Some(pending),
            ..Disk::default()
        }
    }

    async fn read(sectors: &Sectors, store: &MemoryStore, pending: u64, at: u64) -> Disk {
        let mut disks = [disk(pending)];
        sectors.mark(&mut disks, Some(store), at).await;
        let [disk] = disks;
        disk
    }

    #[tokio::test]
    async fn a_count_that_stands_still_is_no_news_and_one_that_grows_is_for_a_day() {
        let (sectors, store) = (Sectors::default(), MemoryStore::default());
        let first = read(&sectors, &store, 16, NOW).await;
        assert_eq!(first.health(), Health::Up, "the first count is no growth");
        let still = read(&sectors, &store, 16, NOW + 3 * DAY).await;
        assert_eq!(still.pending_since, Some(time::rfc3339(NOW)));
        assert_eq!((still.pending_before, still.health()), (None, Health::Up));

        // A restart remembers since when.
        let sectors = Sectors::default();
        let grew = read(&sectors, &store, 24, NOW + 4 * DAY).await;
        assert_eq!(grew.pending_before, Some(16));
        assert_eq!(grew.health(), Health::Degraded);
        let more = read(&sectors, &store, 40, NOW + 4 * DAY + 3600).await;
        assert_eq!(more.pending_before, Some(16), "since the day began");
        let later = read(&sectors, &store, 40, NOW + 6 * DAY).await;
        assert_eq!((later.pending_before, later.health()), (None, Health::Up));
        // Fewer than before is good news.
        let fewer = read(&sectors, &store, 8, NOW + 7 * DAY).await;
        assert_eq!((fewer.pending_before, fewer.health()), (None, Health::Up));
        let none = read(&sectors, &store, 0, NOW + 8 * DAY).await;
        assert_eq!(none.pending_since, None);
    }

    #[tokio::test]
    async fn a_disk_that_says_nothing_or_has_none_keeps_no_record() {
        let (sectors, store) = (Sectors::default(), MemoryStore::default());
        let mut disks = [
            disk(0),
            Disk {
                pending_sectors: None,
                ..disk(0)
            },
        ];
        sectors.mark(&mut disks, Some(&store), NOW).await;
        assert!(store.keys(KEPT).await.unwrap().is_empty());
        assert!(disks.iter().all(|disk| disk.pending_since.is_none()));
    }
}

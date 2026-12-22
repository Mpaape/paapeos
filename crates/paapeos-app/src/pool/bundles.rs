//! Input bundles: the archives tasks name as inputs, uploaded by an
//! operator in pieces, read by the machines whose current attempt needs
//! them, and removed once nobody does.

use super::{actions, provider, refused, Pool, PoolError, SCHEDULER};
use paapeos_core::api::pool::{BundleAnswer, BundlePiece, PoolRefusalKind};
use paapeos_core::model::{AuditOutcome, Principal};
use paapeos_core::pool::{
    BundleError, BundleInfo, BundleStore, Digest, Input, MachineId, TaskQuery,
    BUNDLE_PIECE_MAX_BYTES,
};
use std::collections::BTreeSet;
use std::sync::Arc;

/// How often the scheduler's pass looks for bundles to remove, in seconds.
const PRUNE_EVERY_SECONDS: u64 = 3600;
/// The seconds of a day.
const DAY_SECONDS: u64 = 86_400;

impl Pool {
    /// Where input bundles are kept. Without it, no bundle is taken or
    /// served.
    #[must_use]
    pub fn with_bundles(mut self, store: Arc<dyn BundleStore>) -> Pool {
        self.bundles = Some(store);
        self
    }

    fn bundle_store(&self) -> Result<&Arc<dyn BundleStore>, PoolError> {
        self.bundles
            .as_ref()
            .ok_or_else(|| PoolError::Unavailable("no bundle store is configured".into()))
    }

    /// The digests named by the inputs of tasks that are not final.
    async fn bundles_in_use(&self) -> Result<BTreeSet<Digest>, PoolError> {
        let query = TaskQuery {
            active_only: true,
            before: None,
            limit: usize::MAX,
        };
        let tasks = self.store.tasks(query).await.map_err(provider)?;
        Ok(tasks
            .into_iter()
            .flat_map(|task| task.inputs)
            .filter_map(|input| match input {
                Input::Bundle { digest, .. } => Some(digest),
                _ => None,
            })
            .collect())
    }

    /// An operator sends a piece of the bundle `digest`; with the last
    /// one, the whole is checked against the digest. A piece sent again
    /// changes nothing, and neither does any piece of a bundle already
    /// kept. The start of an upload, its end and every refusal are
    /// audited.
    ///
    /// # Errors
    ///
    /// [`PoolRefusalKind::Policy`] for a caller who is not an operator,
    /// [`PoolRefusalKind::Invalid`] for what breaks a rule (a piece too
    /// large or out of order, a bundle larger than `[pool] bundle_bytes`,
    /// more than `[pool] bundles_total_bytes` in all, a digest that does
    /// not match), and [`PoolError::Unavailable`].
    pub async fn put_bundle(
        &self,
        actor: &Principal,
        digest: &Digest,
        piece: &BundlePiece,
        bytes: &[u8],
    ) -> Result<BundleAnswer, PoolError> {
        let target = format!("bundle {digest}");
        self.operator(actor, actions::BUNDLE_PUT, &target, "upload bundles")
            .await?;
        let store = self.bundle_store()?;
        let kept = store.stat(digest).await.map_err(provider)?;
        if let Some(info) = kept.as_ref().filter(|info| info.complete) {
            store.touch(digest, self.now()).await.map_err(provider)?;
            return Ok(BundleAnswer {
                bytes: info.bytes,
                bundle: Some(info.clone()),
            });
        }
        let have = kept.as_ref().map_or(0, |info| info.bytes);
        if let Err(message) = self
            .within_limits(digest, have, piece.offset, bytes)
            .await?
        {
            let error = refused(PoolRefusalKind::Invalid, message);
            return Err(self
                .refuse(&actor.name, actions::BUNDLE_PUT, &target, error)
                .await);
        }
        if kept.is_none() {
            self.record(
                &actor.name,
                actions::BUNDLE_PUT,
                &target,
                AuditOutcome::Requested,
            )
            .await?;
        }
        let size = match store.append(digest, piece.offset, bytes).await {
            Ok(size) => size,
            Err(error) => return Err(self.bundle_refused(actor, &target, error).await),
        };
        store.touch(digest, self.now()).await.map_err(provider)?;
        if !piece.last {
            return Ok(BundleAnswer {
                bytes: size,
                bundle: None,
            });
        }
        let mut info = match store.finish(digest).await {
            Ok(info) => info,
            Err(error) => return Err(self.bundle_refused(actor, &target, error).await),
        };
        info.used_unix = self.now();
        store
            .touch(digest, info.used_unix)
            .await
            .map_err(provider)?;
        self.record(
            &actor.name,
            actions::BUNDLE_PUT,
            &target,
            AuditOutcome::Succeeded,
        )
        .await?;
        Ok(BundleAnswer {
            bytes: info.bytes,
            bundle: Some(info),
        })
    }

    /// Whether a piece of `bytes` at `offset` of a bundle that has `have`
    /// bytes keeps the limits; the sentence that says which one not.
    async fn within_limits(
        &self,
        digest: &Digest,
        have: u64,
        offset: u64,
        bytes: &[u8],
    ) -> Result<Result<(), String>, PoolError> {
        if bytes.len() > BUNDLE_PIECE_MAX_BYTES {
            return Ok(Err(format!(
                "a piece is at most {BUNDLE_PIECE_MAX_BYTES} bytes"
            )));
        }
        let end = offset.saturating_add(bytes.len() as u64);
        if end > self.settings.bundle_bytes {
            return Ok(Err(format!(
                "a bundle is at most {} bytes ([pool] bundle_bytes)",
                self.settings.bundle_bytes
            )));
        }
        let others: u64 = self
            .bundle_store()?
            .list()
            .await
            .map_err(provider)?
            .iter()
            .filter(|info| info.digest != *digest)
            .map(|info| info.bytes)
            .sum();
        if others.saturating_add(end.max(have)) > self.settings.bundles_total_bytes {
            return Ok(Err(format!(
                "the server keeps at most {} bytes of bundles ([pool] bundles_total_bytes): remove one",
                self.settings.bundles_total_bytes
            )));
        }
        Ok(Ok(()))
    }

    /// Records why the store did not take `actor`'s piece, and returns it.
    async fn bundle_refused(
        &self,
        actor: &Principal,
        target: &str,
        error: BundleError,
    ) -> PoolError {
        let error = match error {
            BundleError::Store(message) => return PoolError::Unavailable(message),
            other => refused(PoolRefusalKind::Invalid, other.to_string()),
        };
        self.refuse(&actor.name, actions::BUNDLE_PUT, target, error)
            .await
    }

    /// Every bundle the server keeps, complete or not, by digest.
    ///
    /// # Errors
    ///
    /// [`PoolError::Unavailable`].
    pub async fn bundles(&self) -> Result<Vec<BundleInfo>, PoolError> {
        match &self.bundles {
            Some(store) => store.list().await.map_err(provider),
            None => Ok(Vec::new()),
        }
    }

    /// An operator removes a bundle that no task still waiting or running
    /// names.
    ///
    /// # Errors
    ///
    /// [`PoolRefusalKind::Policy`] for a caller who is not an operator,
    /// [`PoolRefusalKind::NotFound`], [`PoolRefusalKind::State`] while a
    /// task that is not final names it, and [`PoolError::Unavailable`].
    pub async fn delete_bundle(&self, actor: &Principal, digest: &Digest) -> Result<(), PoolError> {
        let target = format!("bundle {digest}");
        self.operator(actor, actions::BUNDLE_REMOVE, &target, "remove bundles")
            .await?;
        let store = self.bundle_store()?;
        let error = if store.stat(digest).await.map_err(provider)?.is_none() {
            Some(refused(PoolRefusalKind::NotFound, "no such bundle"))
        } else if self.bundles_in_use().await?.contains(digest) {
            Some(refused(
                PoolRefusalKind::State,
                "a task that is not over names this bundle: cancel it first",
            ))
        } else {
            None
        };
        if let Some(error) = error {
            return Err(self
                .refuse(&actor.name, actions::BUNDLE_REMOVE, &target, error)
                .await);
        }
        self.record(
            &actor.name,
            actions::BUNDLE_REMOVE,
            &target,
            AuditOutcome::Requested,
        )
        .await?;
        store.delete(digest).await.map_err(provider)?;
        self.record(
            &actor.name,
            actions::BUNDLE_REMOVE,
            &target,
            AuditOutcome::Succeeded,
        )
        .await
    }

    /// At most `max` bytes from `offset` of the bundle `digest`, for
    /// machine `caller`: only one named by an input of an attempt that is
    /// current on it, from its agent's current start.
    ///
    /// # Errors
    ///
    /// [`PoolRefusalKind::Policy`] for a bundle no current attempt of the
    /// machine names (recorded), [`PoolRefusalKind::NotFound`] when the
    /// server does not have the whole of it, and
    /// [`PoolError::Unavailable`].
    pub async fn read_bundle(
        &self,
        caller: MachineId,
        digest: &Digest,
        offset: u64,
        max: usize,
    ) -> Result<Vec<u8>, PoolError> {
        let machine = self.known_machine(caller).await?;
        let needed = self
            .attempts_on(machine.id)
            .await?
            .iter()
            .any(|(task, attempt)| {
                task.current == Some(attempt.generation)
                    && attempt.incarnation == machine.incarnation
                    && !attempt.state.is_final()
                    && task.inputs.iter().any(
                        |input| matches!(input, Input::Bundle { digest: named, .. } if named == digest),
                    )
            });
        if !needed {
            let error = refused(
                PoolRefusalKind::Policy,
                "no current attempt of this machine names this bundle",
            );
            return Err(self
                .refuse(
                    &machine.actor(),
                    actions::BUNDLES,
                    &format!("bundle {digest}"),
                    error,
                )
                .await);
        }
        let store = self.bundle_store()?;
        let bytes = store
            .read(digest, offset, max)
            .await
            .map_err(|error| match error {
                paapeos_core::ports::ProviderError::NotFound(_) => refused(
                    PoolRefusalKind::NotFound,
                    "the server does not have this bundle",
                ),
                other => provider(other),
            })?;
        if offset == 0 {
            store.touch(digest, self.now()).await.map_err(provider)?;
        }
        Ok(bytes)
    }

    /// Removes the bundles, complete or not, that nobody used for `[pool]
    /// bundle_days`; never one that a task that is not final names. How
    /// many it removed.
    ///
    /// # Errors
    ///
    /// [`PoolError::Unavailable`] when a store or the audit log cannot be
    /// used.
    pub async fn prune_bundles(&self) -> Result<usize, PoolError> {
        let Some(store) = &self.bundles else {
            return Ok(0);
        };
        let kept = store.list().await.map_err(provider)?;
        if kept.is_empty() {
            return Ok(0);
        }
        let now = self.now();
        let keep = self.settings.bundle_days.saturating_mul(DAY_SECONDS);
        let in_use = self.bundles_in_use().await?;
        let mut removed = 0;
        for info in kept {
            if in_use.contains(&info.digest) {
                // Its days begin when the last task that needs it is over.
                store.touch(&info.digest, now).await.map_err(provider)?;
            } else if now.saturating_sub(info.used_unix) > keep
                && store.delete(&info.digest).await.map_err(provider)?
            {
                removed += 1;
                let target = format!("bundle {}", info.digest);
                self.record(
                    SCHEDULER,
                    actions::BUNDLE_PRUNE,
                    &target,
                    AuditOutcome::Succeeded,
                )
                .await?;
            }
        }
        Ok(removed)
    }

    /// [`Pool::prune_bundles`], at most once every
    /// [`PRUNE_EVERY_SECONDS`].
    pub(super) async fn prune_bundles_when_due(&self) -> Result<(), PoolError> {
        let now = self.now();
        {
            let mut last = self
                .bundles_pruned
                .lock()
                .unwrap_or_else(std::sync::PoisonError::into_inner);
            if last.is_some_and(|last| now < last.saturating_add(PRUNE_EVERY_SECONDS)) {
                return Ok(());
            }
            *last = Some(now);
        }
        self.prune_bundles().await.map(|_| ())
    }
}

//! Artifacts (ADR 29): files an attempt leaves behind, sent by its machine
//! in pieces while it is current, read by every viewer.

use super::{actions, provider, refused, Pool, PoolError};
use paapeos_core::api::pool::{ArtifactAnswer, ArtifactPiece, PoolRefusalKind};
use paapeos_core::pool::lifecycle;
use paapeos_core::pool::{
    valid_artifact_name, valid_sha256, ArtifactError, ArtifactInfo, ArtifactStore, AttemptKey,
    MachineId, TaskId, ARTIFACTS_MAX, ARTIFACT_PIECE_MAX_BYTES,
};
use std::sync::Arc;

impl Pool {
    /// Where attempts' artifacts are kept. Without it, a task that asks
    /// for artifacts is refused when its machine sends them.
    #[must_use]
    pub fn with_artifacts(mut self, store: Arc<dyn ArtifactStore>) -> Pool {
        self.artifacts = Some(store);
        self
    }

    fn artifact_store(&self) -> Result<&Arc<dyn ArtifactStore>, PoolError> {
        self.artifacts
            .as_ref()
            .ok_or_else(|| PoolError::Unavailable("no artifact store is configured".into()))
    }

    /// Machine `caller` sends a piece of a file its current attempt left,
    /// and with the last piece the whole file's SHA-256. Only the task's
    /// current attempt, from the machine and start it was given to, is
    /// heard; a task that asked for no artifacts, a name that is not a
    /// plain relative path, more than [`ARTIFACTS_MAX`] files per attempt
    /// and more than `[pool] artifact_bytes` per task are refused.
    ///
    /// # Errors
    ///
    /// [`PoolRefusalKind::Invalid`] for what breaks a rule (a piece out of
    /// order, a digest that does not match), [`PoolRefusalKind::NotCurrent`]
    /// or [`PoolRefusalKind::OldIncarnation`] for an attempt that is not
    /// current (recorded), and [`PoolError::Unavailable`].
    pub async fn put_artifact(
        &self,
        caller: MachineId,
        piece: &ArtifactPiece,
        bytes: &[u8],
    ) -> Result<ArtifactAnswer, PoolError> {
        let invalid = |message: String| refused(PoolRefusalKind::Invalid, message);
        if bytes.len() > ARTIFACT_PIECE_MAX_BYTES {
            return Err(invalid(format!(
                "a piece is at most {ARTIFACT_PIECE_MAX_BYTES} bytes"
            )));
        }
        if !valid_artifact_name(&piece.name) {
            return Err(invalid(
                "an artifact's name is a relative path of letters, digits, . _ and -".into(),
            ));
        }
        if piece
            .sha256
            .as_deref()
            .is_some_and(|sum| !valid_sha256(sum))
        {
            return Err(invalid("sha256 is 64 lowercase hexadecimal digits".into()));
        }
        let store = self.artifact_store()?;
        let reference = piece.attempt();
        let machine = self.known_machine(caller).await?;
        self.own(&machine, &reference, actions::ARTIFACTS).await?;
        let Some((task, attempt)) = self.task_and_attempt(reference.key()).await? else {
            return Err(self
                .not_current(
                    &machine,
                    actions::ARTIFACTS,
                    &reference,
                    PoolRefusalKind::NotCurrent,
                    "the server does not know it",
                )
                .await);
        };
        if let Err(error) =
            lifecycle::check_current(&task, &attempt, &reference, machine.incarnation)
        {
            let kind = Self::kind_of(&error, &machine);
            return Err(self
                .not_current(
                    &machine,
                    actions::ARTIFACTS,
                    &reference,
                    kind,
                    &error.to_string(),
                )
                .await);
        }
        if task.artifacts.is_none() {
            return Err(invalid("this task keeps no artifacts".into()));
        }
        let kept = store.list(task.id).await.map_err(provider)?;
        let mine: Vec<&ArtifactInfo> = kept
            .iter()
            .filter(|info| info.generation == reference.generation)
            .collect();
        let have = mine
            .iter()
            .find(|info| info.name == piece.name)
            .map(|info| info.bytes);
        if have.is_none() && mine.len() >= ARTIFACTS_MAX {
            return Err(invalid(format!(
                "an attempt keeps at most {ARTIFACTS_MAX} artifacts"
            )));
        }
        // What is there of a piece sent again counts once.
        let have = have.unwrap_or(0);
        let total: u64 = kept.iter().map(|info| info.bytes).sum();
        let end = piece.offset.saturating_add(bytes.len() as u64);
        if (total - have).saturating_add(end.max(have)) > self.settings.artifact_bytes {
            return Err(invalid(format!(
                "a task keeps at most {} bytes of artifacts ([pool] artifact_bytes)",
                self.settings.artifact_bytes
            )));
        }
        let key = reference.key();
        let size = if bytes.is_empty() {
            have
        } else {
            store
                .append(key, &piece.name, piece.offset, bytes)
                .await
                .map_err(artifact_error)?
        };
        let artifact = match &piece.sha256 {
            Some(sum) => Some(
                store
                    .finish(key, &piece.name, sum)
                    .await
                    .map_err(artifact_error)?,
            ),
            None => None,
        };
        Ok(ArtifactAnswer {
            bytes: artifact.as_ref().map_or(size, |info| info.bytes),
            artifact,
        })
    }

    /// Every file `task`'s attempts left, oldest attempt first.
    ///
    /// # Errors
    ///
    /// [`PoolRefusalKind::NotFound`], and [`PoolError::Unavailable`].
    pub async fn artifacts(&self, task: TaskId) -> Result<Vec<ArtifactInfo>, PoolError> {
        self.known_task(task).await?;
        match &self.artifacts {
            Some(store) => store.list(task).await.map_err(provider),
            None => Ok(Vec::new()),
        }
    }

    /// At most `max` bytes of a complete artifact from `offset`.
    ///
    /// # Errors
    ///
    /// [`PoolRefusalKind::NotFound`] for no such task or no such complete
    /// file, and [`PoolError::Unavailable`].
    pub async fn read_artifact(
        &self,
        task: TaskId,
        generation: u32,
        name: &str,
        offset: u64,
        max: usize,
    ) -> Result<Vec<u8>, PoolError> {
        let found = self
            .artifacts(task)
            .await?
            .into_iter()
            .any(|info| info.generation == generation && info.name == name && info.complete());
        if !found {
            return Err(refused(PoolRefusalKind::NotFound, "no such artifact"));
        }
        self.artifact_store()?
            .read(AttemptKey { task, generation }, name, offset, max)
            .await
            .map_err(provider)
    }
}

fn artifact_error(error: ArtifactError) -> PoolError {
    match error {
        ArtifactError::Store(message) => PoolError::Unavailable(message),
        other => refused(PoolRefusalKind::Invalid, other.to_string()),
    }
}

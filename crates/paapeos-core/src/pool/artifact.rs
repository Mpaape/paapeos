//! Artifacts: files a task leaves behind (ADR 29), kept per attempt like
//! its output.
//!
//! A task names a directory of its scratch space
//! ([`TaskRequest::artifacts`](super::TaskRequest::artifacts)); after a
//! successful run the agent
//! uploads every regular file in it, in numbered pieces, with the attempt's
//! fencing token. Only the task's current attempt is heard. Each file is
//! checked against its SHA-256 when its last piece arrives.

use super::{AttemptKey, TaskId};
use crate::ports::ProviderResult;
use serde::{Deserialize, Serialize};

/// Most files one attempt may leave.
pub const ARTIFACTS_MAX: usize = 64;
/// Largest piece of a file sent at once, in bytes.
pub const ARTIFACT_PIECE_MAX_BYTES: usize = 1024 * 1024;
/// Longest name of a file, in bytes.
pub const ARTIFACT_NAME_MAX: usize = 255;
/// Most bytes of artifacts kept per task when the configuration does not
/// say: 4 GiB.
pub const TASK_ARTIFACT_DEFAULT_BYTES: u64 = 4 << 30;

/// Whether `name` may name an artifact: a relative path of at most four
/// parts separated by `/`, each of ASCII letters, digits, `.`, `_` and `-`,
/// not starting with `.`, at most [`ARTIFACT_NAME_MAX`] bytes. It becomes
/// part of a path on the server, so nothing else is taken.
///
/// # Examples
///
/// ```
/// use paapeos_core::pool::valid_artifact_name;
///
/// assert!(valid_artifact_name("game.x86_64"));
/// assert!(valid_artifact_name("web/index.html"));
/// assert!(!valid_artifact_name("../state.redb"));
/// assert!(!valid_artifact_name(".hidden"));
/// assert!(!valid_artifact_name("a b"));
/// ```
#[must_use]
pub fn valid_artifact_name(name: &str) -> bool {
    let parts: Vec<&str> = name.split('/').collect();
    !name.is_empty()
        && name.len() <= ARTIFACT_NAME_MAX
        && parts.len() <= 4
        && parts.iter().all(|part| {
            !part.is_empty()
                && !part.starts_with('.')
                && part
                    .chars()
                    .all(|c| c.is_ascii_alphanumeric() || matches!(c, '.' | '_' | '-'))
        })
}

/// Whether `hex` is a SHA-256 in lowercase hexadecimal.
#[must_use]
pub fn valid_sha256(hex: &str) -> bool {
    hex.len() == 64
        && hex
            .chars()
            .all(|c| c.is_ascii_digit() || ('a'..='f').contains(&c))
}

/// One file an attempt left.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ArtifactInfo {
    /// The attempt's generation.
    pub generation: u32,
    /// Its name, relative to the task's artifact directory.
    pub name: String,
    /// Its size, in bytes.
    pub bytes: u64,
    /// Its SHA-256, once every piece arrived and matched it.
    pub sha256: Option<String>,
}

impl ArtifactInfo {
    /// Whether every piece arrived and the file matched its digest.
    #[must_use]
    pub fn complete(&self) -> bool {
        self.sha256.is_some()
    }
}

/// Why an artifact's piece was not kept.
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
#[non_exhaustive]
pub enum ArtifactError {
    /// The piece does not start where the file ends: a piece was lost.
    #[error("the piece starts at byte {offset}, but the file has {have} bytes")]
    Gap {
        /// Where the piece starts.
        offset: u64,
        /// How many bytes the file has.
        have: u64,
    },
    /// The file is complete; nothing more is taken.
    #[error("the file is already complete")]
    Complete,
    /// The digest sent does not match what arrived.
    #[error("the file's SHA-256 does not match what arrived")]
    Mismatch,
    /// The store cannot be used.
    #[error("the artifact store cannot be used: {0}")]
    Store(String),
}

/// Where artifacts are kept: a directory beside the state file, or memory.
/// Implementations keep each attempt's files apart and never use a name as
/// it came without [`valid_artifact_name`] having passed.
#[crate::async_trait]
pub trait ArtifactStore: Send + Sync {
    /// Appends `bytes` at `offset` to file `name` of attempt `key`, and
    /// answers its size. A piece that ends where the file already ends is
    /// a resend and changes nothing.
    ///
    /// # Errors
    ///
    /// [`ArtifactError::Gap`], [`ArtifactError::Complete`] or
    /// [`ArtifactError::Store`].
    async fn append(
        &self,
        key: AttemptKey,
        name: &str,
        offset: u64,
        bytes: &[u8],
    ) -> Result<u64, ArtifactError>;

    /// Marks file `name` complete when its content's SHA-256 is `sha256`.
    /// The same digest sent again for a complete file answers it again.
    ///
    /// # Errors
    ///
    /// [`ArtifactError::Mismatch`] (the file is then discarded) or
    /// [`ArtifactError::Store`].
    async fn finish(
        &self,
        key: AttemptKey,
        name: &str,
        sha256: &str,
    ) -> Result<ArtifactInfo, ArtifactError>;

    /// Every file of every attempt of `task`, oldest attempt first, by
    /// name.
    ///
    /// # Errors
    ///
    /// A [`ProviderError`](crate::ports::ProviderError) when the store
    /// cannot be read.
    async fn list(&self, task: TaskId) -> ProviderResult<Vec<ArtifactInfo>>;

    /// At most `max` bytes of file `name` of attempt `key` from `offset`;
    /// empty past its end.
    ///
    /// # Errors
    ///
    /// [`ProviderError::NotFound`](crate::ports::ProviderError::NotFound)
    /// for a file that is not there.
    async fn read(
        &self,
        key: AttemptKey,
        name: &str,
        offset: u64,
        max: usize,
    ) -> ProviderResult<Vec<u8>>;
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::pool::{ContainerSpec, RunnerKind, Task, TaskRequest, TaskSpec};

    #[test]
    fn names_and_digests_are_checked() {
        for good in ["a", "out.mp4", "web/index.html", "a/b/c/d", "x_1-2.tar.gz"] {
            assert!(valid_artifact_name(good), "{good}");
        }
        for bad in [
            "",
            "/etc/passwd",
            "a//b",
            "a/../b",
            "..",
            ".env",
            "a/.b",
            "a\\b",
            "a b",
            "a/b/c/d/e",
            "é",
        ] {
            assert!(!valid_artifact_name(bad), "{bad}");
        }
        assert!(!valid_artifact_name(&"a".repeat(ARTIFACT_NAME_MAX + 1)));
        assert!(valid_sha256(&"a".repeat(64)));
        assert!(!valid_sha256(&"A".repeat(64)));
    }

    #[test]
    fn a_task_that_keeps_artifacts_is_checked_and_never_goes_to_the_cluster() {
        let mut request = TaskRequest::new(
            "export",
            "build",
            "studio",
            TaskSpec::Container(ContainerSpec::new("registry.example.org/godot:4.8")),
        );
        request.artifacts = Some("../out".into());
        assert!(request.validate().is_err());
        request.artifacts = Some("out".into());
        assert!(request.validate().is_ok());
        let task = Task::new(
            super::TaskId(1),
            request.clone(),
            request.requirements.clone(),
            "op",
            1,
        );
        assert_eq!(task.artifacts.as_deref(), Some("out"));
        assert!(!RunnerKind::Cluster.takes(&task));
        assert!(RunnerKind::Container.takes(&task));
    }
}

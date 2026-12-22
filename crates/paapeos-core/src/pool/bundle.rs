//! Bundles: the archives tasks name as inputs
//! ([`Input::Bundle`](super::Input::Bundle)), kept by the server so that a
//! machine can be sent the ones its work needs.
//!
//! A bundle is named by the SHA-256 of its content, so it is the same
//! whoever sends it, and sending it again changes nothing. An operator
//! uploads it in numbered pieces; a machine reads only the bundles named by
//! an input of its own current attempt.

use super::Digest;
use crate::ports::ProviderResult;
use serde::{Deserialize, Serialize};

/// Largest piece of a bundle sent at once, in bytes.
pub const BUNDLE_PIECE_MAX_BYTES: usize = 1024 * 1024;
/// Largest bundle kept when the configuration does not say: 1 GiB.
pub const BUNDLE_DEFAULT_BYTES: u64 = 1 << 30;
/// Most bytes of all bundles kept when the configuration does not say:
/// 8 GiB.
pub const BUNDLES_DEFAULT_TOTAL_BYTES: u64 = 8 << 30;
/// How many days an unused bundle is kept when the configuration does not
/// say.
pub const BUNDLE_DEFAULT_DAYS: u64 = 30;

/// A bundle, as far as the server has it.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct BundleInfo {
    /// The digest of the whole archive, which names it.
    pub digest: Digest,
    /// How many bytes of it the server has.
    pub bytes: u64,
    /// Whether every piece arrived and the content matched the digest.
    pub complete: bool,
    /// When it was last sent, read or needed by a task, in seconds since
    /// 1970 (UTC).
    pub used_unix: u64,
}

/// Why a piece of a bundle was not kept.
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
#[non_exhaustive]
pub enum BundleError {
    /// The piece does not start where the bundle ends: a piece was lost.
    #[error("the piece starts at byte {offset}, but the bundle has {have} bytes")]
    Gap {
        /// Where the piece starts.
        offset: u64,
        /// How many bytes the bundle has.
        have: u64,
    },
    /// The bundle is complete; nothing more is taken.
    #[error("the bundle is already complete")]
    Complete,
    /// What arrived is not what the digest names.
    #[error("what arrived does not match the bundle's digest")]
    Mismatch,
    /// Larger than this store keeps.
    #[error("this store keeps at most {most} bytes: give the server a [state] path")]
    TooLarge {
        /// The most it keeps.
        most: u64,
    },
    /// The store cannot be used.
    #[error("the bundle store cannot be used: {0}")]
    Store(String),
}

/// Where bundles are kept: a directory beside the state file, or memory.
#[crate::async_trait]
pub trait BundleStore: Send + Sync {
    /// Appends `bytes` at `offset` to the bundle `digest`, and answers its
    /// size. Of a piece sent again only what the bundle does not have yet
    /// is added, often nothing.
    ///
    /// # Errors
    ///
    /// [`BundleError::Gap`], [`BundleError::Complete`],
    /// [`BundleError::TooLarge`] or [`BundleError::Store`].
    async fn append(&self, digest: &Digest, offset: u64, bytes: &[u8]) -> Result<u64, BundleError>;

    /// Marks the bundle complete when its content's SHA-256 is `digest`. A
    /// complete bundle is answered again.
    ///
    /// # Errors
    ///
    /// [`BundleError::Mismatch`] (what arrived is then discarded) or
    /// [`BundleError::Store`].
    async fn finish(&self, digest: &Digest) -> Result<BundleInfo, BundleError>;

    /// The bundle `digest`, `None` when nothing of it is kept.
    ///
    /// # Errors
    ///
    /// A [`ProviderError`](crate::ports::ProviderError) when the store
    /// cannot be read.
    async fn stat(&self, digest: &Digest) -> ProviderResult<Option<BundleInfo>>;

    /// At most `max` bytes of the complete bundle `digest` from `offset`;
    /// empty past its end.
    ///
    /// # Errors
    ///
    /// [`ProviderError::NotFound`](crate::ports::ProviderError::NotFound)
    /// for a bundle that is not there or not complete.
    async fn read(&self, digest: &Digest, offset: u64, max: usize) -> ProviderResult<Vec<u8>>;

    /// Records that the bundle was used at `used_unix`; nothing when it is
    /// not there.
    ///
    /// # Errors
    ///
    /// A [`ProviderError`](crate::ports::ProviderError) when the store
    /// cannot be written.
    async fn touch(&self, digest: &Digest, used_unix: u64) -> ProviderResult<()>;

    /// Removes the bundle, complete or not; whether there was one.
    ///
    /// # Errors
    ///
    /// A [`ProviderError`](crate::ports::ProviderError) when the store
    /// cannot be written.
    async fn delete(&self, digest: &Digest) -> ProviderResult<bool>;

    /// Every bundle, complete or not, by digest.
    ///
    /// # Errors
    ///
    /// A [`ProviderError`](crate::ports::ProviderError) when the store
    /// cannot be read.
    async fn list(&self) -> ProviderResult<Vec<BundleInfo>>;
}

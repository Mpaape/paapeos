//! The port: what a repository answers, and what it takes.

use super::contents::WARN_PERCENT;
use super::contents::{Contents, Part};
use super::name::{PackageKind, PackageRef};
use super::ways::Way;
use crate::ports::{Pieces, ProviderError, ProviderResult};
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};
use std::net::IpAddr;

/// What a repository can do for one kind. A screen offers what this says
/// and nothing else.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct Offer {
    /// The kind.
    pub kind: PackageKind,
    /// How much of what it holds it can list.
    pub lists: Lists,
    /// Whether it takes something new, with the credential it has here.
    pub takes: bool,
    /// Whether a transfer to it that was cut goes on from where it was;
    /// otherwise the part starts again.
    pub resumes: bool,
    /// What deleting a version does.
    pub deletion: Deletion,
}

/// How much of what it holds a repository can list.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
#[non_exhaustive]
pub enum Lists {
    /// Everything this credential may see.
    All,
    /// Only the names its options give: it has no list to ask for.
    Named,
    /// A way this build does not know, sent by a newer server.
    #[serde(other)]
    Unknown,
}

/// What deleting a version does.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
#[non_exhaustive]
pub enum Deletion {
    /// It cannot be asked.
    None,
    /// That version goes, and no other.
    Alone,
    /// Every version with the same digest goes with it.
    SameDigest,
    /// It is only left out of the list: whoever knows its name still gets
    /// it, and no room is freed.
    Hides,
    /// A way this build does not know, sent by a newer server. Nothing is
    /// deleted by it.
    #[serde(other)]
    Unknown,
}

/// One version as a repository lists it.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct Held {
    /// Which.
    pub package: PackageRef,
    /// When it was sent, RFC 3339, when the repository says.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub sent_at: Option<String>,
    /// Who sent it, when the repository says. **Outside text.**
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub sent_by: Option<String>,
    /// Its page, when it has one.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub url: Option<String>,
}

/// One page of what a repository holds.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Page {
    /// The versions of the page.
    pub held: Vec<Held>,
    /// What to ask the next page with; `None` at the last. The adapter's
    /// own, and good for this list only.
    pub next: Option<String>,
    /// How many were left out because their name or version is not one a
    /// [`PackageRef`] takes. They are counted, never hidden in silence.
    pub left_out: u64,
}

/// How much a repository lets its owner keep, as it says itself.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct Quota {
    /// The most it keeps, in bytes.
    pub limit_bytes: u64,
    /// What it counts as used, in bytes.
    pub used_bytes: u64,
}

/// What the settings say of the room of a repository.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Limits {
    /// The most it may take, in bytes; `None` when nobody said.
    pub limit_bytes: Option<u64>,
    /// From which percent of its limit it asks for attention.
    pub warn_percent: u8,
}

impl Default for Limits {
    fn default() -> Limits {
        Limits {
            limit_bytes: None,
            warn_percent: WARN_PERCENT,
        }
    }
}

/// A transfer of one part to a repository that has begun: what is needed to
/// go on with it, also after a restart.
#[derive(Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct Upload {
    /// What the repository knows it by (the address to send to). The
    /// adapter's own: never shown, logged or audited, since it may let
    /// whoever has it send.
    pub session: String,
    /// How many bytes the repository confirmed.
    pub offset: u64,
}

impl std::fmt::Debug for Upload {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Upload")
            .field("offset", &self.offset)
            .finish_non_exhaustive()
    }
}

/// What a repository answers when a part is announced to it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Begun {
    /// It has the part, or took it from a neighbour on the same registry:
    /// nothing is sent.
    Present,
    /// It waits for the bytes, from [`Upload::offset`].
    Wanted(Upload),
}

/// How sending the bytes of a part ended, when it did not fail.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Sent {
    /// The repository has the part, and its sum is right.
    Whole,
    /// The repository does not go on from the offset it was given: ask
    /// [`confirmed`](PackageRepository::confirmed) how far it came, and
    /// open the source there.
    Elsewhere,
}

/// Who is told how far a transfer came.
#[crate::async_trait]
pub trait Watcher: Send + Sync {
    /// The repository confirmed `upload.offset` bytes. Called after every
    /// piece it takes; whoever keeps it decides how often to write.
    ///
    /// # Errors
    ///
    /// When the transfer should stop here (somebody ended the copy, or
    /// where it stands could not be written).
    async fn confirmed(&self, upload: &Upload) -> ProviderResult<()>;
}

/// A repository of packages: a place, here or in a cloud, whatever program
/// keeps it.
///
/// The reads answer what the place says and make up nothing: what it does
/// not say is `None`. The writes are called by the use case alone, for an
/// administrator, confirmed and audited. A place that is read only
/// implements only the reads.
///
/// An adapter knows one part at a time. What is sent, in which order, and
/// what happens after a cut is in [`CopyJob`](super::CopyJob).
#[crate::async_trait]
pub trait PackageRepository: Send + Sync {
    /// Where it is: a `http://` or `https://` address, without a
    /// credential.
    fn address(&self) -> String;

    /// The host and port its images are taken by (`registry.example.org`),
    /// when it keeps images: what an image reference begins with.
    fn image_host(&self) -> Option<String> {
        None
    }

    /// The addresses its name resolves to, as this server sees them; empty
    /// when it does not resolve.
    async fn resolved(&self) -> Vec<IpAddr> {
        Vec::new()
    }

    /// What the settings say of its room.
    fn limits(&self) -> Limits {
        Limits::default()
    }

    /// What it can do, one entry for each kind it keeps.
    ///
    /// # Errors
    ///
    /// When it cannot be asked.
    async fn offers(&self) -> ProviderResult<Vec<Offer>>;

    /// One page of the versions of `kind` it holds, from the start or from
    /// the [`Page::next`] of the page before.
    ///
    /// # Errors
    ///
    /// When it cannot be read; a kind it does not keep is
    /// [`ProviderError::Unsupported`].
    async fn list(&self, kind: PackageKind, after: Option<&str>) -> ProviderResult<Page>;

    /// What `package` is made of, in the order it must be sent.
    ///
    /// # Errors
    ///
    /// When it cannot be read, or is not there.
    async fn contents(&self, package: &PackageRef) -> ProviderResult<Contents>;

    /// Its own limit, when it has one and says so.
    ///
    /// # Errors
    ///
    /// When it cannot be read.
    async fn quota(&self) -> ProviderResult<Option<Quota>> {
        Ok(None)
    }

    /// The bytes of one part of `package`, from the byte `from`. When the
    /// place does not serve from the middle, the adapter reads and drops
    /// what comes before. Only a copy asks for them: an adapter that does
    /// not implement it cannot be copied from.
    ///
    /// # Errors
    ///
    /// When it cannot be read, or is not there.
    async fn open(
        &self,
        _package: &PackageRef,
        _part: &Part,
        _from: u64,
    ) -> ProviderResult<Box<dyn Pieces>> {
        Err(ProviderError::Unsupported(
            "nothing is copied from this repository".into(),
        ))
    }

    /// How a device of each system uses what it keeps of `kind`; with
    /// `package`, the lines name it.
    ///
    /// # Errors
    ///
    /// When something the lines need cannot be read (a signing key, the
    /// groups there are).
    async fn ways(
        &self,
        kind: PackageKind,
        package: Option<&PackageRef>,
    ) -> ProviderResult<Vec<Way>>;

    /// Announces `part` of what will be `to`. `near` is the name of another
    /// thing of this same repository that has the part, to take it from.
    ///
    /// # Errors
    ///
    /// When it refuses, or cannot be reached.
    async fn begin(
        &self,
        _to: &PackageRef,
        _part: &Part,
        _near: Option<&str>,
    ) -> ProviderResult<Begun> {
        Err(read_only())
    }

    /// Sends `part` of `to`: `bytes` begins at `upload.offset`. Tells
    /// `watcher` of every piece the repository confirmed. A repository that
    /// does not go on from the middle ([`Offer::resumes`]) is always given
    /// the offset 0. Nothing is held whole.
    ///
    /// # Errors
    ///
    /// When it refuses or the way to it is cut, when `bytes` or `watcher`
    /// fail, or when what arrived is not the part its sum says.
    async fn send(
        &self,
        _to: &PackageRef,
        _part: &Part,
        _upload: Upload,
        _bytes: Box<dyn Pieces>,
        _watcher: &dyn Watcher,
    ) -> ProviderResult<Sent> {
        Err(read_only())
    }

    /// How far a transfer came, as the repository says; `None` when it
    /// forgot it, and the part is announced again.
    ///
    /// # Errors
    ///
    /// When it cannot be asked.
    async fn confirmed(
        &self,
        _to: &PackageRef,
        _upload: &Upload,
    ) -> ProviderResult<Option<Upload>> {
        Err(read_only())
    }

    /// Lets go of a transfer that will not end, so that the repository does
    /// not keep its half. Best effort: a repository forgets it by itself.
    ///
    /// # Errors
    ///
    /// When it cannot be reached.
    async fn abandon(&self, _to: &PackageRef, _upload: &Upload) -> ProviderResult<()> {
        Ok(())
    }

    /// Deletes `package`, as [`Offer::deletion`] says. The use case asked
    /// [`may_delete`](super::may_delete) first.
    ///
    /// # Errors
    ///
    /// When it refuses, cannot be reached, or does not have it.
    async fn delete(&self, _package: &PackageRef) -> ProviderResult<()> {
        Err(read_only())
    }
}

/// What a place that is only read answers to a write.
fn read_only() -> ProviderError {
    ProviderError::Unsupported("this repository is read only here".into())
}

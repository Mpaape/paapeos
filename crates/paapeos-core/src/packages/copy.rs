//! A copy from one repository to another: whether it may begin, and the
//! journal that lets it go on after a cut or a restart.
//!
//! The use case walks [`CopyJob::part`] from the first to the last. For
//! each it announces the part ([`begin`](super::PackageRepository::begin)),
//! opens the source at [`CopyJob::offset`] and sends. It writes the job
//! before each part, every [`KEEP_EVERY`] bytes, and at the end.

use super::contents::{Contents, Kept, Part};
use super::name::{PackageKind, PackageRef};
use super::repository::{Offer, Upload};
use super::sum::Sum;
use crate::ports::ProviderError;
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};
use std::collections::BTreeSet;

/// How many confirmed bytes pass before the job is written again.
pub const KEEP_EVERY: u64 = 64 * 1024 * 1024;

/// The seconds to wait before each new try, while nothing passes. A copy
/// that is cut once more after the last ends.
pub const WAITS: [u64; 5] = [5, 30, 120, 600, 1800];

/// What a copy that may begin will do.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct Plan {
    /// The other end has this very content under this name already: there is
    /// nothing to do.
    pub done_already: bool,
    /// The name means something else there, and will mean this.
    pub replaces: bool,
    /// Whether a part that is cut goes on from where it was; otherwise it
    /// starts again, which is said before a large file is sent.
    pub resumes: bool,
}

/// Why a copy does not begin.
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
#[non_exhaustive]
pub enum CopyRefusal {
    /// The two ends are the same version.
    #[error("it is there already: choose another repository or another name")]
    SamePlace,
    /// The two references are not of one kind.
    #[error("a copy keeps its kind")]
    OtherKind,
    /// A package was given another name or version, which it carries in
    /// itself.
    #[error("a package keeps its name and version: they are written inside it")]
    OtherName,
    /// The other end takes nothing of this kind.
    #[error("that repository takes nothing of this kind: it is read only here, or needs a credential that may write")]
    NotTaken,
    /// What the name stands for is not what the caller was shown.
    #[error("{0} changed since it was shown: look at it again")]
    Moved(PackageRef),
    /// What it is made of could not be read.
    #[error("what {0} is made of could not be read")]
    Unread(PackageRef),
    /// The name means something else there, and replacing was not asked.
    #[error("{0} is there with other content: ask for it to be replaced, or choose another name")]
    Different(PackageRef),
    /// A file of that name and version is there with other content, and
    /// files are never replaced.
    #[error(
        "{0} is there with other content, and a package is never replaced: delete it there first"
    )]
    NeverReplaced(PackageRef),
}

/// Whether `from`, made of `contents`, may be copied to `to`.
///
/// `shown` is the digest the caller was shown, when they were shown one;
/// `there` is what the other end has under that name, read just now;
/// `offer` is what the other end does for the kind.
///
/// # Errors
///
/// The reason, in a sentence for people.
pub fn plan(
    from: &PackageRef,
    to: &PackageRef,
    contents: &Contents,
    shown: Option<&Sum>,
    there: Option<&Kept>,
    offer: Option<&Offer>,
    replace: bool,
) -> Result<Plan, CopyRefusal> {
    let is_image = from.kind() == PackageKind::Image;
    if from == to {
        return Err(CopyRefusal::SamePlace);
    }
    if from.kind() != to.kind() {
        return Err(CopyRefusal::OtherKind);
    }
    if !is_image && (from.name(), from.version()) != (to.name(), to.version()) {
        return Err(CopyRefusal::OtherName);
    }
    let offer = offer
        .filter(|offer| offer.takes && offer.kind == to.kind())
        .ok_or(CopyRefusal::NotTaken)?;
    let digest = contents.digest();
    if contents.parts.is_empty() || (is_image && digest.is_none()) {
        return Err(CopyRefusal::Unread(from.clone()));
    }
    let named_by_digest = crate::updates::is_digest(to.version());
    if (shown.is_some() && shown != digest)
        || (named_by_digest && digest.is_none_or(|digest| digest.as_str() != to.version()))
    {
        return Err(CopyRefusal::Moved(from.clone()));
    }
    let mut plan = Plan {
        done_already: false,
        replaces: false,
        resumes: offer.resumes,
    };
    if let Some(there) = there {
        let same = there
            .contents
            .as_ref()
            .and_then(|there| contents.same(there));
        match (same, is_image) {
            (Some(true), _) => plan.done_already = true,
            (Some(false), true) if replace => plan.replaces = true,
            (Some(false), true) => return Err(CopyRefusal::Different(to.clone())),
            (Some(false), false) => return Err(CopyRefusal::NeverReplaced(to.clone())),
            (None, _) => return Err(CopyRefusal::Unread(to.clone())),
        }
    }
    Ok(plan)
}

/// Where a copy stands.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
#[non_exhaustive]
pub enum CopyState {
    /// It waits for its turn, or to try again.
    Waiting,
    /// Its bytes are passing.
    Copying,
    /// The other end has it, under its name.
    Done,
    /// It ended without the version being there.
    Failed,
    /// Somebody ended it.
    Stopped,
    /// A state this build does not know, sent by a newer server.
    #[serde(other)]
    Unknown,
}

impl CopyState {
    /// Whether it has ended.
    #[must_use]
    pub fn ended(self) -> bool {
        matches!(
            self,
            CopyState::Done | CopyState::Failed | CopyState::Stopped
        )
    }
}

/// One copy, as the state store keeps it. What the API shows of it is
/// [`CopyView`](super::CopyView): the job holds the transfer's session.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct CopyJob {
    /// Its id: the one of the operation it is (ADR 23).
    pub id: String,
    /// What is copied.
    pub from: PackageRef,
    /// What it will be.
    pub to: PackageRef,
    /// Who asked, as the audit log names them.
    pub asked_by: String,
    /// When, unix seconds.
    pub asked: u64,
    /// When it last moved, unix seconds.
    pub updated: u64,
    /// Where it stands.
    pub state: CopyState,
    /// What it is made of, each part once, in the order it is sent.
    parts: Vec<Part>,
    /// How many of the parts are there.
    there: usize,
    /// The transfer of the part being sent.
    #[serde(default)]
    upload: Option<Upload>,
    /// The bytes of the parts that are there.
    bytes: u64,
    /// Of those, the bytes that were not sent, because they were there.
    spared: u64,
    /// How often it was cut since something last passed.
    #[serde(default)]
    cuts: usize,
    /// Not before when it is tried again, unix seconds.
    #[serde(default)]
    pub not_before: Option<u64>,
    /// Why it was last cut or ended, in a sentence.
    #[serde(default)]
    pub detail: Option<String>,
}

/// How far a copy came.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct Progress {
    /// The bytes the other end has.
    pub bytes: u64,
    /// The bytes of the whole; `None` when a size is not known.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub of: Option<u64>,
    /// Of `bytes`, those that were there before.
    pub spared: u64,
}

impl CopyJob {
    /// A copy that waits for its turn.
    #[must_use]
    pub fn new(
        id: impl Into<String>,
        from: PackageRef,
        to: PackageRef,
        contents: Contents,
        asked_by: impl Into<String>,
        now: u64,
    ) -> CopyJob {
        let mut seen = BTreeSet::new();
        let parts = contents
            .parts
            .into_iter()
            .filter(|part| part.sum.clone().is_none_or(|sum| seen.insert(sum)))
            .collect();
        CopyJob {
            id: id.into(),
            from,
            to,
            asked_by: asked_by.into(),
            asked: now,
            updated: now,
            state: CopyState::Waiting,
            parts,
            there: 0,
            upload: None,
            bytes: 0,
            spared: 0,
            cuts: 0,
            not_before: None,
            detail: None,
        }
    }

    /// Whether it may go on now.
    #[must_use]
    pub fn due(&self, now: u64) -> bool {
        !self.state.ended() && self.not_before.is_none_or(|time| time <= now)
    }

    /// The part to send now; `None` when all are there.
    #[must_use]
    pub fn part(&self) -> Option<&Part> {
        self.parts.get(self.there)
    }

    /// The transfer of that part, when it has begun.
    #[must_use]
    pub fn upload(&self) -> Option<&Upload> {
        self.upload.as_ref()
    }

    /// Where to open the source: what the other end has of the part.
    #[must_use]
    pub fn offset(&self) -> u64 {
        self.upload.as_ref().map_or(0, |upload| upload.offset)
    }

    /// The other end waits for the part's bytes, or confirmed more of them.
    /// `None` when it forgot the transfer: the part is announced again.
    pub fn at(&mut self, upload: Option<Upload>, now: u64) {
        if upload.as_ref().map_or(0, |upload| upload.offset) > self.offset() {
            self.cuts = 0;
            self.detail = None;
        }
        self.upload = upload;
        self.moves(now);
    }

    /// The other end has the part. `was_there` when nothing was sent for it.
    /// After the last part, the copy is done.
    pub fn has_part(&mut self, was_there: bool, now: u64) {
        let Some(part) = self.part() else { return };
        let size = part.size.unwrap_or_else(|| self.offset());
        self.bytes = self.bytes.saturating_add(size);
        if was_there {
            self.spared = self.spared.saturating_add(size);
        }
        self.there += 1;
        self.upload = None;
        self.cuts = 0;
        self.detail = None;
        self.moves(now);
        if self.there == self.parts.len() {
            self.state = CopyState::Done;
        }
    }

    fn moves(&mut self, now: u64) {
        self.state = CopyState::Copying;
        self.not_before = None;
        self.updated = now;
    }

    /// It was cut by `error`, or by a restart of the server when there is
    /// none. What may pass is tried again, after longer and longer, until
    /// nothing passed [so many times](WAITS); anything else ends it. Where
    /// the other end does not go on from the middle (`resumes`), the part
    /// starts again.
    pub fn cut(&mut self, error: Option<&ProviderError>, resumes: bool, now: u64) {
        if self.state.ended() {
            return;
        }
        if !resumes {
            self.upload = None;
        }
        self.updated = now;
        let Some(error) = error else {
            self.state = CopyState::Waiting;
            return;
        };
        self.detail = Some(error.message().to_string());
        match WAITS.get(self.cuts) {
            Some(wait) if error.is_transient() => {
                self.cuts += 1;
                self.not_before = Some(now.saturating_add(*wait));
                self.state = CopyState::Waiting;
            }
            _ => self.state = CopyState::Failed,
        }
    }

    /// Somebody ends it. A copy that has ended stays as it is.
    pub fn stop(&mut self, now: u64) {
        if !self.state.ended() {
            self.state = CopyState::Stopped;
            self.updated = now;
        }
    }

    /// Whether what arrived could be compared with a sum the source gave.
    #[must_use]
    pub fn compared(&self) -> bool {
        self.parts.iter().all(|part| part.sum.is_some())
    }

    /// How far it came.
    #[must_use]
    pub fn progress(&self) -> Progress {
        Progress {
            bytes: self.bytes.saturating_add(self.offset()),
            of: self
                .parts
                .iter()
                .try_fold(0u64, |all, part| Some(all.saturating_add(part.size?))),
            spared: self.spared,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::super::testing::{image, kept, kept_file, sum};
    use super::super::{Deletion, Lists};
    use super::*;

    fn reference(text: &str) -> PackageRef {
        text.parse().unwrap()
    }

    fn offer(kind: PackageKind, takes: bool) -> Offer {
        Offer {
            kind,
            lists: Lists::All,
            takes,
            resumes: kind == PackageKind::Image,
            deletion: Deletion::Alone,
        }
    }

    fn may(to: &str, there: Option<&Kept>, replace: bool) -> Result<Plan, CopyRefusal> {
        plan(
            &reference("image:nas/site@1"),
            &reference(to),
            &image(&[(1, 10)], 9),
            Some(&sum(9)),
            there,
            Some(&offer(PackageKind::Image, true)),
            replace,
        )
    }

    #[test]
    fn a_tag_with_other_content_is_replaced_only_when_asked() {
        let to = "image:cloud/lab/site@1";
        let new = may(to, None, false).unwrap();
        assert!(!new.done_already && !new.replaces && new.resumes);
        let same = kept(to, &[(1, 10)], 9);
        assert!(may(to, Some(&same), false).unwrap().done_already);
        let other = kept(to, &[(1, 10)], 8);
        assert_eq!(
            may(to, Some(&other), false),
            Err(CopyRefusal::Different(reference(to)))
        );
        assert!(may(to, Some(&other), true).unwrap().replaces);
        let mut unread = other;
        unread.contents = None;
        assert_eq!(
            may(to, Some(&unread), true),
            Err(CopyRefusal::Unread(reference(to)))
        );
    }

    #[test]
    fn a_copy_is_of_the_digest_that_was_shown() {
        let from = reference("image:nas/site@latest");
        let to = reference("image:cloud/site@latest");
        let moved = plan(
            &from,
            &to,
            &image(&[], 8),
            Some(&sum(9)),
            None,
            Some(&offer(PackageKind::Image, true)),
            true,
        );
        assert_eq!(moved, Err(CopyRefusal::Moved(from)));
        assert!(may(&format!("image:cloud/site@{}", sum(9)), None, false).is_ok());
        assert!(matches!(
            may(&format!("image:cloud/site@{}", sum(8)), None, false),
            Err(CopyRefusal::Moved(_))
        ));
        assert_eq!(
            may("image:nas/site@1", None, false),
            Err(CopyRefusal::SamePlace)
        );
        assert!(may("image:nas/site@stable", None, false).is_ok());
    }

    #[test]
    fn a_package_keeps_its_name_and_is_never_replaced() {
        let from = reference("deb:nas/tool@1");
        let file = kept_file("deb:nas/tool@1", 1, Some(5)).contents.unwrap();
        let ask = |to: &str, there: Option<&Kept>, takes| {
            plan(
                &from,
                &reference(to),
                &file,
                None,
                there,
                Some(&offer(PackageKind::Deb, takes)),
                true,
            )
        };
        assert!(!ask("deb:cloud/tool@1", None, true).unwrap().resumes);
        assert_eq!(
            ask("deb:cloud/other@1", None, true),
            Err(CopyRefusal::OtherName)
        );
        assert_eq!(
            ask("rpm:cloud/tool@1", None, true),
            Err(CopyRefusal::OtherKind)
        );
        assert_eq!(
            ask("deb:cloud/tool@1", None, false),
            Err(CopyRefusal::NotTaken)
        );
        let other = kept_file("deb:cloud/tool@1", 2, Some(5));
        assert_eq!(
            ask("deb:cloud/tool@1", Some(&other), true),
            Err(CopyRefusal::NeverReplaced(reference("deb:cloud/tool@1")))
        );
    }

    fn job(blobs: &[(u8, u64)]) -> CopyJob {
        CopyJob::new(
            "op-1",
            reference("image:nas/site@1"),
            reference("image:cloud/site@1"),
            image(blobs, 9),
            "ana",
            100,
        )
    }

    fn at(offset: u64) -> Option<Upload> {
        Some(Upload {
            session: "https://registry.example.org/v2/site/blobs/uploads/secret".into(),
            offset,
        })
    }

    #[test]
    fn a_copy_goes_on_from_the_last_byte_after_a_restart() {
        let mut copy = job(&[(1, 100), (2, 50), (1, 100)]);
        assert_eq!(copy.progress().of, Some(151), "the same layer goes once");
        copy.has_part(true, 101);
        copy.at(at(0), 102);
        copy.at(at(30), 103);
        // Written, read by another server, and cut by the restart.
        let mut copy: CopyJob =
            serde_json::from_str(&serde_json::to_string(&copy).unwrap()).unwrap();
        copy.cut(None, true, 200);
        assert_eq!((copy.state, copy.due(200)), (CopyState::Waiting, true));
        assert_eq!(copy.part().unwrap().sum, Some(sum(2)));
        assert_eq!(copy.offset(), 30);
        assert_eq!(
            copy.progress(),
            Progress {
                bytes: 130,
                of: Some(151),
                spared: 100
            }
        );
        copy.has_part(false, 201);
        assert_eq!(copy.state, CopyState::Copying);
        copy.has_part(false, 202);
        assert_eq!((copy.state, copy.part()), (CopyState::Done, None));
        assert_eq!(copy.progress().bytes, 151);
        assert!(copy.compared());
        copy.stop(203);
        copy.cut(None, true, 203);
        copy.has_part(false, 203);
        assert_eq!((copy.state, copy.updated), (CopyState::Done, 202));
    }

    #[test]
    fn a_part_that_cannot_go_on_starts_again() {
        let mut copy = job(&[(1, 100)]);
        copy.at(at(60), 101);
        copy.cut(None, false, 102);
        assert_eq!((copy.offset(), copy.upload()), (0, None));
        assert_eq!(copy.progress().bytes, 0);
    }

    #[test]
    fn it_is_tried_again_until_nothing_passes_any_more() {
        let cut = ProviderError::Unreachable("registry: the connection was closed".into());
        let mut copy = job(&[(1, 100)]);
        let mut now = 100;
        for (offset, wait) in [(0, 5), (0, 30), (10, 5), (10, 30), (10, 120), (10, 600)] {
            copy.at(at(offset), now);
            copy.cut(Some(&cut), true, now);
            assert_eq!(copy.not_before, Some(now + wait), "at byte {offset}");
            assert!(!copy.due(now) && copy.due(now + wait));
            now += wait;
        }
        copy.cut(Some(&cut), true, now);
        assert_eq!(copy.not_before, Some(now + 1800));
        copy.cut(Some(&cut), true, now);
        assert_eq!(copy.state, CopyState::Failed);
        assert_eq!(copy.detail.as_deref(), Some(cut.message()));
        assert!(!copy.due(u64::MAX));
    }

    #[test]
    fn a_refusal_ends_it_at_once() {
        let mut copy = job(&[(1, 100)]);
        copy.cut(
            Some(&ProviderError::Unauthorized("registry: 401".into())),
            true,
            101,
        );
        assert_eq!(copy.state, CopyState::Failed);
        let mut copy = job(&[(1, 100)]);
        copy.stop(101);
        assert_eq!(copy.state, CopyState::Stopped);
    }

    #[test]
    fn the_session_of_a_transfer_is_never_printed() {
        let mut copy = job(&[(1, 100)]);
        copy.at(at(7), 101);
        let printed = format!("{copy:?}");
        assert!(printed.contains("offset: 7") && !printed.contains("secret"));
    }
}

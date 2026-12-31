//! Packages and images (ADR 91): what the repositories hold, here and in
//! the clouds, how much room it takes, and copying from one to another.
//!
//! A **repository** is a place that keeps container images or packages of
//! Linux or Windows, whatever program it is. Each `[[services]]` entry of
//! such an adapter is one, behind the port [`PackageRepository`]. Nothing
//! here names a product.
//!
//! Everything but the port is pure: the use case asks the adapters, keeps
//! what they answered and calls these functions.
//!
//! - [`PackageRef`] names one version: `kind:repository/name@version`.
//! - [`Contents`] is what a version is made of; [`Room`] counts it, each
//!   content once.
//! - [`Uses`] is what the updates know of what runs (ADR 34), and
//!   [`may_delete`] refuses what is in use, or might be.
//! - [`plan`] says whether a copy may begin, and [`CopyJob`] is its
//!   journal, which goes on after a cut or a restart.
//! - [`Way`] is how a device uses a repository, as exact lines.

mod contents;
mod copy;
mod name;
mod repository;
mod sum;
#[cfg(test)]
mod testing;
#[cfg(test)]
mod tests;
mod uses;
mod view;
mod ways;

pub use contents::{Contents, FamilyRoom, Kept, Part, PartRole, Room, WARN_PERCENT};
pub use copy::{plan, CopyJob, CopyRefusal, CopyState, Plan, Progress, KEEP_EVERY, WAITS};
pub use name::{Family, PackageKind, PackageRef, PackageRefError};
pub use repository::{
    Begun, Deletion, Held, Limits, Lists, Offer, PackageRepository, Page, Quota, Sent, Upload,
    Watcher,
};
pub use sum::{Sum, SumError, Summing};
pub use uses::{may_delete, DeleteRefusal, Falls, ImageUse, Known, Uses};
pub use view::{
    listed, CopyView, KindWays, Largest, PackageView, Packages, Place, RepositoryContents,
    RepositoryView, RepositoryWays, VersionView, LARGEST_MAX,
};
pub use ways::{plain, Step, StepKind, Way, TOKEN_HERE, USER_HERE};

/// How often every repository is read, in seconds, besides after an action
/// and when somebody asks.
pub const READ_EVERY: u64 = 6 * 60 * 60;

/// After how long a repository that did not answer is asked again, in
/// seconds.
pub const ASK_AGAIN: u64 = 15 * 60;

/// How many versions of one repository are read. What is past them is said to
/// be there, and is neither listed nor measured: a public feed may hold
/// hundreds of thousands.
pub const VERSIONS_MAX: usize = 5_000;

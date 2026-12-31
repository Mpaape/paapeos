//! Projects (ADR 37): how the work on a repository is going, read from the
//! code host that already holds it. Read only: paapeOS keeps no tasks.
//!
//! An adapter (`paapeos-providers`) answers a [`ProjectRead`], what the host
//! says, list by list, each with whether it was read whole. Everything
//! else is derived here by pure rules ([`Project::from_read`]), so two
//! hosts cannot disagree on what "in progress" or "passing" means, and
//! what was not read is never shown as done.

use crate::ports::ProviderResult;
use crate::Section;
use serde::{Deserialize, Serialize};
use std::fmt;
use std::str::FromStr;

mod rules;
#[cfg(test)]
mod tests;

pub use rules::{branch_names_issue, closing_references, roadmap_order, version_order};

/// The label that marks an issue as waiting for the owner's decision, when
/// a service does not name another.
pub const DECISION_LABEL: &str = "needs-decision";

/// Whether two labels' names are the same: without the blanks around them
/// and without regard to case, in any alphabet.
///
/// # Examples
///
/// ```
/// use paapeos_core::projects::same_label;
///
/// assert!(same_label("Needs-Decision", "needs-decision"));
/// assert!(same_label("DECISÃO", "decisão"));
/// assert!(!same_label("decision", "needs-decision"));
/// ```
#[must_use]
pub fn same_label(a: &str, b: &str) -> bool {
    a.trim().to_lowercase() == b.trim().to_lowercase()
}

/// Whether something is open or closed on the host.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
#[non_exhaustive]
pub enum ItemState {
    /// Still open.
    Open,
    /// Closed, or merged.
    Closed,
    /// A state the adapter does not recognise. Never read as closed.
    #[serde(other)]
    Unknown,
}

/// One result of a check on a commit, in neutral words.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
#[non_exhaustive]
pub enum CheckResult {
    /// It passed, or was skipped on purpose.
    Passed,
    /// It failed, was cancelled or timed out.
    Failed,
    /// It is queued or running.
    Pending,
    /// A result the adapter does not recognise.
    #[serde(other)]
    Unknown,
}

/// The checks of a pull request, taken together.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
#[non_exhaustive]
pub enum Checks {
    /// Every check passed, and every check was read.
    Passing,
    /// At least one check failed.
    Failing,
    /// None failed, at least one is still running.
    Running,
    /// The host says the commit has no checks.
    None,
    /// Not read, read in part, or a result that is not recognised. Never
    /// shown as passing.
    #[serde(other)]
    Unknown,
}

impl Checks {
    /// The state of a set of results. `complete` is whether every result
    /// of the commit was read.
    ///
    /// A failure is known even when the rest is not; anything else that is
    /// not fully known is [`Checks::Unknown`].
    ///
    /// # Examples
    ///
    /// ```
    /// use paapeos_core::projects::{CheckResult, Checks};
    ///
    /// let passed = [CheckResult::Passed, CheckResult::Passed];
    /// assert_eq!(Checks::of(passed, true), Checks::Passing);
    /// // Not every result was read: not "passing".
    /// assert_eq!(Checks::of(passed, false), Checks::Unknown);
    /// assert_eq!(Checks::of([CheckResult::Failed], false), Checks::Failing);
    /// assert_eq!(Checks::of([], true), Checks::None);
    /// ```
    #[must_use]
    pub fn of(results: impl IntoIterator<Item = CheckResult>, complete: bool) -> Checks {
        let (mut any, mut pending, mut unknown) = (false, false, false);
        for result in results {
            any = true;
            match result {
                CheckResult::Failed => return Checks::Failing,
                CheckResult::Pending => pending = true,
                CheckResult::Unknown => unknown = true,
                CheckResult::Passed => {}
            }
        }
        if unknown || !complete {
            Checks::Unknown
        } else if pending {
            Checks::Running
        } else if any {
            Checks::Passing
        } else {
            Checks::None
        }
    }

    /// Both sets of checks of one commit taken together, for a host that
    /// keeps two kinds: a failure wins, then what is not known, then what
    /// still runs; no checks on one side leaves the other side's answer.
    #[must_use]
    pub fn and(self, other: Checks) -> Checks {
        use Checks::{Failing, None, Passing, Running, Unknown};
        match (self, other) {
            (Failing, _) | (_, Failing) => Failing,
            (Unknown, _) | (_, Unknown) => Unknown,
            (Running, _) | (_, Running) => Running,
            (Passing, _) | (_, Passing) => Passing,
            (None, None) => None,
        }
    }

    /// The word of this state in the JSON API and in translation keys.
    #[must_use]
    pub fn slug(self) -> &'static str {
        match self {
            Checks::Passing => "passing",
            Checks::Failing => "failing",
            Checks::Running => "running",
            Checks::None => "none",
            Checks::Unknown => "unknown",
        }
    }
}

/// A list read from a host, and whether it was read whole.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Listed<T> {
    /// What was read.
    pub items: Vec<T>,
    /// `false` when a page or time limit cut the list short.
    pub complete: bool,
}

impl<T> Default for Listed<T> {
    fn default() -> Listed<T> {
        Listed {
            items: Vec::new(),
            complete: true,
        }
    }
}

impl<T> Listed<T> {
    /// A list read whole.
    #[must_use]
    pub fn whole(items: Vec<T>) -> Listed<T> {
        Listed {
            items,
            complete: true,
        }
    }

    /// A list cut short by a limit.
    #[must_use]
    pub fn cut(items: Vec<T>) -> Listed<T> {
        Listed {
            items,
            complete: false,
        }
    }
}

/// A milestone: a version or a goal that issues are planned for.
///
/// Its two counts are of issues only, and of what the screens list: a
/// host's own counters of a milestone also count pull requests, and count
/// an issue closed as "not planned" among the closed, so they are never
/// used.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Milestone {
    /// Its title, such as `0.12`.
    pub title: String,
    /// Its page on the host.
    pub url: Option<String>,
    /// Open or closed.
    pub state: ItemState,
    /// How many open issues it has: the ones of the project's own list
    /// that carry it. An adapter leaves it `None`;
    /// [`Project::from_read`] counts it, and leaves it `None` when the list
    /// of open issues was cut.
    pub open: Option<u64>,
    /// How many of its issues are done: closed, and not as "not planned"
    /// or as a duplicate. Pull requests are not issues. `None` when the
    /// adapter did not read them, or not all of them.
    pub done: Option<u64>,
    /// When it is due, as RFC 3339, when it has a date.
    pub due: Option<String>,
}

/// How far a milestone is: issues done out of all of them.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub struct Progress {
    /// Issues done.
    pub done: u64,
    /// The issues done and the open ones.
    pub total: u64,
}

impl Milestone {
    /// How far it is; `None` when either count is not known, which is not
    /// "nothing left".
    #[must_use]
    pub fn progress(&self) -> Option<Progress> {
        let (open, done) = (self.open?, self.done?);
        Some(Progress {
            done,
            total: open.saturating_add(done),
        })
    }

    /// Whether every issue of it is done, even when it is still open on the
    /// host. A milestone with no issues or without its counts is not complete.
    #[must_use]
    pub fn complete(&self) -> bool {
        self.progress()
            .is_some_and(|progress| progress.total > 0 && progress.done == progress.total)
    }
}

/// An issue as the host lists it.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Issue {
    /// Its number in the repository.
    pub number: u64,
    /// Its title. Untrusted text.
    pub title: String,
    /// Its page on the host.
    pub url: Option<String>,
    /// Open or closed.
    pub state: ItemState,
    /// Its labels' names.
    pub labels: Vec<String>,
    /// The title of its milestone, when it has one.
    pub milestone: Option<String>,
}

impl Issue {
    /// Whether it carries `label` ([`same_label`]).
    #[must_use]
    pub fn has_label(&self, label: &str) -> bool {
        !label.trim().is_empty() && self.labels.iter().any(|own| same_label(own, label))
    }
}

/// An open pull request as the host lists it.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Pull {
    /// Its number in the repository.
    pub number: u64,
    /// Its title. Untrusted text.
    pub title: String,
    /// Its page on the host.
    pub url: Option<String>,
    /// The branch it comes from.
    pub branch: String,
    /// Whether it is marked as not ready.
    pub draft: bool,
    /// The issues its text says it closes ([`closing_references`]).
    pub closes: Vec<u64>,
    /// The state of its checks.
    pub checks: Checks,
}

/// A published release.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Release {
    /// Its tag, such as `v0.11.0`.
    pub tag: String,
    /// Its name, when it differs from the tag.
    pub name: Option<String>,
    /// Its page on the host.
    pub url: Option<String>,
    /// When it was published, as RFC 3339.
    pub published: Option<String>,
    /// Whether it is marked as a pre-release.
    pub prerelease: bool,
}

/// What a host says about one repository, as an adapter read it.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct ProjectRead {
    /// `owner/name`.
    pub repository: String,
    /// Its page on the host.
    pub url: Option<String>,
    /// Its milestones, each with how many of its issues are done when the
    /// adapter read them; their `open` is counted by [`Project::from_read`].
    pub milestones: Listed<Milestone>,
    /// Its open issues (pull requests are not issues here). When the list
    /// is cut, the adapter asks for the ones with the decision label on
    /// their own and adds them.
    pub issues: Listed<Issue>,
    /// `true` when even the issues with the decision label could not all
    /// be read: more may wait for the owner than the list holds.
    #[serde(default)]
    pub decisions_cut: bool,
    /// Its open pull requests.
    pub pulls: Listed<Pull>,
    /// The names of its branches.
    pub branches: Listed<String>,
    /// Its newest published releases, newest first.
    pub releases: Listed<Release>,
    /// When it was read, in seconds since 1970.
    pub read_at: u64,
    /// Why this is an older reading served again (the host limits the
    /// rate, or could not be asked); `None` for a fresh one.
    pub stale: Option<String>,
}

/// A code host's projects: the repositories the owner named.
#[crate::async_trait]
pub trait ProjectSource: Send + Sync {
    /// The name people read.
    fn name(&self) -> String;

    /// The repositories it reads, `owner/name`, in configuration order.
    fn repositories(&self) -> Vec<String>;

    /// The label that marks an issue as waiting for the owner.
    fn decision_label(&self) -> String;

    /// One of its repositories, as the host has it now or as it was last
    /// read (see [`ProjectRead::stale`]).
    ///
    /// # Errors
    ///
    /// A [`ProviderError`](crate::ports::ProviderError) when the repository
    /// is not one of [`repositories`](ProjectSource::repositories), the
    /// host cannot be asked and nothing was read before, or it answers
    /// something unreadable.
    async fn project(&self, repository: &str) -> ProviderResult<ProjectRead>;
}

/// Where an issue is.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
#[non_exhaustive]
pub enum Stage {
    /// Open, with no work linked to it.
    Todo,
    /// Open, with an open pull request or a branch linked to it.
    InProgress,
    /// Closed.
    Done,
    /// Not known: a state that is not recognised, or no link found while
    /// the pull requests or branches were not all read.
    #[serde(other)]
    Unknown,
}

/// What links an issue to work.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
#[non_exhaustive]
pub enum Work {
    /// An open pull request that says it closes the issue.
    Pull {
        /// Its number.
        number: u64,
        /// Its page on the host.
        url: Option<String>,
        /// The state of its checks.
        checks: Checks,
    },
    /// A branch whose name names the issue.
    Branch {
        /// The branch.
        name: String,
    },
}

/// An issue with where it is.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Task {
    /// The issue.
    #[serde(flatten)]
    pub issue: Issue,
    /// Where it is.
    pub stage: Stage,
    /// What links it to work: a pull request first, else a branch.
    pub work: Option<Work>,
    /// Whether it waits for the owner's decision.
    pub waiting: bool,
}

/// One project, read and judged.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Project {
    /// `owner/name`.
    pub repository: String,
    /// Its page on the host.
    pub url: Option<String>,
    /// Its milestones: open ones first, the current one at the top, then
    /// closed ones, newest version first.
    pub roadmap: Vec<Milestone>,
    /// Its open issues, each with where it is: waiting for the owner
    /// first, then in progress, then the rest, by number.
    pub tasks: Vec<Task>,
    /// Its open pull requests.
    pub pulls: Vec<Pull>,
    /// Its newest releases, newest first.
    pub releases: Vec<Release>,
    /// The lists a limit cut short (`milestones`, `issues`, `pulls`,
    /// `branches`, `releases`, and `decisions` when even the issues
    /// waiting for the owner were not all read); empty when everything
    /// was read.
    pub partial: Vec<String>,
    /// When it was read, in seconds since 1970.
    pub read_at: u64,
    /// Why this is an older reading; `None` for a fresh one.
    pub stale: Option<String>,
}

/// The few numbers of a project's one line.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Summary {
    /// The current milestone's title, when there is an open one that is not
    /// complete.
    pub milestone: Option<String>,
    /// How far the current milestone is, when the host gave its counts.
    pub progress: Option<Progress>,
    /// Issues waiting for the owner.
    pub waiting: u64,
    /// Issues in progress.
    pub in_progress: u64,
    /// Issues to do.
    pub todo: u64,
    /// Issues whose stage is not known.
    pub unknown: u64,
    /// Open pull requests whose checks fail.
    pub failing: u64,
}

impl Project {
    /// Judges what was read: every issue's stage, the roadmap's order and
    /// what waits for the owner, the issues carrying `decision_label`.
    #[must_use]
    pub fn from_read(read: ProjectRead, decision_label: &str) -> Project {
        let links_known = read.pulls.complete && read.branches.complete;
        let mut tasks: Vec<Task> = read
            .issues
            .items
            .iter()
            .map(|issue| {
                let work = rules::work_for(
                    issue.number,
                    &issue.title,
                    &read.pulls.items,
                    &read.branches.items,
                );
                let stage = match (issue.state, &work) {
                    (ItemState::Closed, _) => Stage::Done,
                    (ItemState::Unknown, _) => Stage::Unknown,
                    (ItemState::Open, Some(_)) => Stage::InProgress,
                    (ItemState::Open, None) if links_known => Stage::Todo,
                    (ItemState::Open, None) => Stage::Unknown,
                };
                Task {
                    waiting: issue.state == ItemState::Open && issue.has_label(decision_label),
                    issue: issue.clone(),
                    stage,
                    work,
                }
            })
            .collect();
        tasks.sort_by_key(|task| {
            let rank = match (task.waiting, task.stage) {
                (true, _) => 0,
                (_, Stage::InProgress) => 1,
                (_, Stage::Todo) => 2,
                (_, Stage::Unknown) => 3,
                (_, Stage::Done) => 4,
            };
            (rank, task.issue.number)
        });
        let mut roadmap = read.milestones.items;
        for milestone in &mut roadmap {
            // The same issues the lists show: the count and the list agree.
            milestone.open = read.issues.complete.then(|| {
                read.issues
                    .items
                    .iter()
                    .filter(|issue| {
                        issue.state == ItemState::Open
                            && issue.milestone.as_deref() == Some(milestone.title.as_str())
                    })
                    .count() as u64
            });
        }
        roadmap.sort_by(rules::roadmap_order);
        let partial = [
            ("milestones", read.milestones.complete),
            ("issues", read.issues.complete),
            ("pulls", read.pulls.complete),
            ("branches", read.branches.complete),
            ("releases", read.releases.complete),
            ("decisions", !read.decisions_cut),
        ]
        .into_iter()
        .filter(|(_, complete)| !complete)
        .map(|(name, _)| name.to_string())
        .collect();
        Project {
            repository: read.repository,
            url: read.url,
            roadmap,
            tasks,
            pulls: read.pulls.items,
            releases: read.releases.items,
            partial,
            read_at: read.read_at,
            stale: read.stale,
        }
    }

    /// The current milestone: the first open one of the roadmap that still
    /// has issues to do.
    #[must_use]
    pub fn current(&self) -> Option<&Milestone> {
        self.roadmap
            .iter()
            .find(|milestone| milestone.state == ItemState::Open && !milestone.complete())
    }

    /// Its newest published release, when it has one.
    #[must_use]
    pub fn latest_release(&self) -> Option<&Release> {
        self.releases.first()
    }

    /// The issues waiting for the owner.
    pub fn waiting(&self) -> impl Iterator<Item = &Task> {
        self.tasks.iter().filter(|task| task.waiting)
    }

    /// The issues at `stage`.
    pub fn at(&self, stage: Stage) -> impl Iterator<Item = &Task> {
        self.tasks.iter().filter(move |task| task.stage == stage)
    }

    /// The numbers of its one line.
    #[must_use]
    pub fn summary(&self) -> Summary {
        let count = |stage| self.at(stage).count() as u64;
        let current = self.current();
        Summary {
            milestone: current.map(|milestone| milestone.title.clone()),
            progress: current.and_then(Milestone::progress),
            waiting: self.waiting().count() as u64,
            in_progress: count(Stage::InProgress),
            todo: count(Stage::Todo),
            unknown: count(Stage::Unknown),
            failing: self
                .pulls
                .iter()
                .filter(|pull| pull.checks == Checks::Failing)
                .count() as u64,
        }
    }
}

/// Which project: the service that reads it and the repository.
/// Written `service/owner/name`.
///
/// # Examples
///
/// ```
/// use paapeos_core::projects::ProjectRef;
///
/// let project: ProjectRef = "hub/example/site".parse().unwrap();
/// assert_eq!(project.source, "hub");
/// assert_eq!(project.repository, "example/site");
/// assert_eq!(project.to_string(), "hub/example/site");
/// assert!("hub/example".parse::<ProjectRef>().is_err());
/// assert!("hub/example/../site".parse::<ProjectRef>().is_err());
/// ```
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub struct ProjectRef {
    /// The service's id.
    pub source: String,
    /// `owner/name`.
    pub repository: String,
}

impl fmt::Display for ProjectRef {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{}/{}", self.source, self.repository)
    }
}

/// A text that is not `service/owner/name`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, thiserror::Error)]
#[error("a project is written service/owner/name")]
pub struct NotAProject;

/// Whether `text` is `owner/name` as code hosts write a repository: two
/// parts of letters, digits, `-`, `_` and `.`, neither `.` nor `..`.
///
/// # Examples
///
/// ```
/// use paapeos_core::projects::is_repository;
///
/// assert!(is_repository("example/my.site_2"));
/// assert!(!is_repository("example"));
/// assert!(!is_repository("example/site/extra"));
/// assert!(!is_repository("../site"));
/// ```
#[must_use]
pub fn is_repository(text: &str) -> bool {
    let part = |part: &str| {
        !part.is_empty()
            && part.len() <= 100
            && part != "."
            && part != ".."
            && part
                .chars()
                .all(|c| c.is_ascii_alphanumeric() || matches!(c, '-' | '_' | '.'))
    };
    match text.split_once('/') {
        Some((owner, name)) => part(owner) && part(name),
        None => false,
    }
}

impl FromStr for ProjectRef {
    type Err = NotAProject;

    fn from_str(text: &str) -> Result<ProjectRef, NotAProject> {
        let (source, repository) = text.split_once('/').ok_or(NotAProject)?;
        let id = !source.is_empty()
            && source.len() <= 64
            && source
                .chars()
                .all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || c == '-');
        if !id || !is_repository(repository) {
            return Err(NotAProject);
        }
        Ok(ProjectRef {
            source: source.to_string(),
            repository: repository.to_string(),
        })
    }
}

/// One project, in `GET /api/v1/projects`.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct ProjectEntry {
    /// `service/owner/name`: what opens it ([`ProjectRef`]).
    pub id: String,
    /// The service that reads it, by the name people read.
    pub host: String,
    /// `owner/name`.
    pub repository: String,
    /// The label that marks what waits for the owner there.
    pub decision_label: String,
    /// The project, or why it could not be read.
    pub project: Section<Project>,
}

/// `GET /api/v1/projects`: every configured project. Empty when none is.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct ProjectsView {
    /// The projects, in configuration order.
    pub projects: Vec<ProjectEntry>,
}

impl ProjectsView {
    /// How many issues wait for the owner, over every project that was
    /// read.
    #[must_use]
    pub fn waiting(&self) -> u64 {
        self.projects
            .iter()
            .filter_map(|entry| entry.project.ready())
            .map(|project| project.waiting().count() as u64)
            .sum()
    }
}

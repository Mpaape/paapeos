//! The projects' screens (ADR 37), disclosed in steps. The first one is a
//! sentence, what waits for the reader, and one line per project;
//! everything else is one project's own screen, opened from its line.

use super::states::rows;
use super::Texts;
use paapeos_core::model::{time, Health, Module};
use paapeos_core::presentation::figure::{Figure, Lane};
use paapeos_core::presentation::format;
use paapeos_core::presentation::ui::{
    Block, Card, Cell, Column, Fact, Mark, Screen, Status, Target, Tone,
};
use paapeos_core::projects::{
    Checks, ItemState, Milestone, Project, ProjectEntry, ProjectsView, Stage, Summary, Task, Work,
};
use paapeos_core::section::FailureKind;
use paapeos_core::Section;

/// What to add to the configuration for a project.
pub const PROJECTS_HINT: &str = "[[services]]\nid = \"hub\"\nadapter = \"github\"        # or: forgejo, with its url\n# token_file = \"/run/secrets/paapeos/github\"   # only for a private repository\n\n[services.options]\nrepositories = [\"example/site\"]\n# decision_label = \"needs-decision\"";

/// Most issues listed under "to do"; the rest is counted.
const TODO_ROWS: usize = 20;
/// Most closed milestones of a roadmap.
const CLOSED_MILESTONES: usize = 3;

/// The start of a project's line: how far its current milestone is; without
/// one, the latest published release and the work in progress, or how many
/// issues are open when it has no release.
///
/// `cut` is whether the list of open issues was cut: their number is then
/// said as "at least".
fn progress_line(tx: &Texts, project: &Project, summary: &Summary, open: u64, cut: bool) -> String {
    match (&summary.milestone, summary.progress) {
        // The title last: it is the host's text, and must not be read as
        // a placeholder of the sentence.
        (Some(milestone), Some(progress)) => tx
            .t("projects.line.progress")
            .replace("{done}", &progress.done.to_string())
            .replace("{total}", &progress.total.to_string())
            .replace("{milestone}", milestone),
        (Some(milestone), None) => tx
            .t("projects.line.unknown")
            .replace("{milestone}", milestone),
        // No milestone left to do: the newest release and the work in hand.
        (None, _) => match project.latest_release() {
            Some(release) => tx
                .count("projects.line.release", summary.in_progress)
                .replace("{release}", &release.tag),
            None if cut => tx.count("projects.line.open_at_least", open),
            None => tx.count("projects.line.open", open),
        },
    }
}

/// Whether `project`'s list `name` was cut by a limit.
fn cut(project: &Project, name: &str) -> bool {
    project.partial.iter().any(|list| list == name)
}

/// When `project` was read, for people.
fn read_time(project: &Project) -> String {
    format::timestamp(&time::rfc3339(project.read_at))
}

/// A project's one line: "0.12: 3 of 6 done, 1 waiting for you".
#[must_use]
pub fn line(tx: &Texts, project: &Project) -> String {
    let summary = project.summary();
    let mut parts = vec![progress_line(
        tx,
        project,
        &summary,
        project.tasks.len() as u64,
        cut(project, "issues"),
    )];
    // A number that may be short of the truth is said as "at least".
    if cut(project, "decisions") {
        parts.push(tx.count("projects.line.waiting_at_least", summary.waiting));
    } else if summary.waiting > 0 {
        parts.push(tx.count("projects.line.waiting", summary.waiting));
    }
    if summary.failing > 0 {
        parts.push(tx.count("projects.line.failing", summary.failing));
    }
    // What was not read whole, or not now, says so in the line itself.
    if !project.partial.is_empty() {
        parts.push(tx.t("projects.line.partial"));
    }
    if project.stale.is_some() {
        parts.push(
            tx.t("projects.line.older")
                .replace("{time}", &read_time(project)),
        );
    }
    parts.join(", ")
}

fn labels_cell(task: &Task) -> Cell {
    if task.issue.labels.is_empty() {
        Cell::Empty
    } else {
        Cell::Tags {
            tags: task.issue.labels.clone(),
        }
    }
}

fn issue_cell(task: &Task) -> Cell {
    Cell::link(
        format!("#{} {}", task.issue.number, task.issue.title),
        task.issue.url.as_deref(),
    )
}

fn checks_cell(tx: &Texts, checks: Checks) -> Cell {
    Cell::Status {
        health: match checks {
            Checks::Passing => Health::Up,
            Checks::Failing => Health::Down,
            // Running, none and not known are none of them "good".
            _ => Health::Unknown,
        },
        label: tx.t(&format!("projects.checks.{}", checks.slug())),
    }
}

/// What of `project` waits for the reader: one row per issue.
fn waiting_block(tx: &Texts, project: &Project) -> Option<Block> {
    let row = |task: &Task| {
        vec![
            issue_cell(task),
            Cell::optional(task.issue.milestone.as_deref()),
            labels_cell(task),
        ]
    };
    let rows: Vec<Vec<Cell>> = project.waiting().map(row).collect();
    (!rows.is_empty()).then(|| Block::Table {
        title: tx.t("projects.waiting_title"),
        note: None,
        columns: vec![
            Column::text(tx.t("projects.col.issue")),
            Column::text(tx.t("projects.col.milestone")),
            Column::text(tx.t("projects.col.labels")),
        ],
        rows,
    })
}

/// What waits for the reader over all the projects, one row an issue.
fn waiting_rows(tx: &Texts, entries: &[ProjectEntry]) -> Option<Block> {
    let mut cards = Vec::new();
    for entry in entries {
        let Some(project) = entry.project.ready() else {
            continue;
        };
        for task in project.waiting() {
            let number = format!("#{}", task.issue.number);
            let mut said = vec![called(entries, entry).to_string(), number];
            said.extend(task.issue.labels.iter().cloned());
            cards.push(Card {
                title: task.issue.title.clone(),
                subtitle: Some(said.join(" · ")),
                mark: Some(Mark::Waiting),
                url: task.issue.url.clone(),
                ..Card::default()
            });
        }
    }
    let title = tx.count("projects.waiting_count", cards.len() as u64);
    rows(title, cards)
}

/// What a project is called among `entries`: its repository without the owner,
/// or with it when two of them have one name.
fn called<'a>(entries: &[ProjectEntry], entry: &'a ProjectEntry) -> &'a str {
    let short = |repository: &'a str| repository.rsplit('/').next().unwrap_or(repository);
    let own = short(&entry.repository);
    let same = |other: &&ProjectEntry| other.repository.rsplit('/').next() == Some(own);
    if entries.iter().filter(same).count() > 1 {
        &entry.repository
    } else {
        own
    }
}

/// A count as a figure holds it.
fn few(count: u64) -> u32 {
    u32::try_from(count).unwrap_or(u32::MAX)
}

/// How far one project is: of its current milestone when it has one, else of
/// what is open. One that was not read has no count, and says why.
fn lane(tx: &Texts, entry: &ProjectEntry) -> Lane {
    let target = Some(Target::Project {
        project: entry.id.clone(),
    });
    let name = entry.repository.clone();
    let project = match &entry.project {
        Section::Ready(project) => project,
        other => {
            let why = other.failure().map(|failure| match failure.kind {
                FailureKind::Unauthorized => "projects.why.unauthorized",
                FailureKind::Timeout | FailureKind::Unreachable => "projects.why.unreachable",
                FailureKind::NotFound => "projects.why.not_found",
                _ => "projects.why.other",
            });
            return Lane {
                name,
                note: why.map(|key| tx.t(key)),
                counts: Vec::new(),
                waiting: 0,
                failing: 0,
                state: Some(Health::Unknown),
                target,
            };
        }
    };
    let summary = project.summary();
    let counts = match (&summary.milestone, summary.progress) {
        (Some(milestone), Some(progress)) => {
            // Of what is left of the milestone, what somebody is on.
            let own = |task: &&Task| task.issue.milestone.as_ref() == Some(milestone);
            let doing = project.at(Stage::InProgress).filter(own).count() as u64;
            let left = progress.total.saturating_sub(progress.done);
            [left.saturating_sub(doing), doing.min(left), progress.done]
        }
        _ => [summary.todo + summary.unknown, summary.in_progress, 0],
    };
    let current = project
        .roadmap
        .iter()
        .find(|one| Some(&one.title) == summary.milestone.as_ref());
    let due = current.and_then(|one| one.due.as_deref()).and_then(|due| {
        let day = format::day(tx.lang, due.get(..10)?)?;
        Some(tx.with("projects.until", &[("date", &day)]))
    });
    let milestone = summary
        .milestone
        .as_ref()
        .map(|name| tx.with("projects.milestone", &[("name", name)]));
    let note: Vec<String> = [milestone, due].into_iter().flatten().collect();
    Lane {
        name,
        note: (!note.is_empty()).then(|| note.join(" · ")),
        counts: counts.map(few).to_vec(),
        waiting: few(summary.waiting),
        failing: few(summary.failing),
        state: None,
        target,
    }
}

/// The first screen's blocks, without the screen around them: how far each
/// project is, what waits, and one line per project.
#[must_use]
pub fn projects_blocks(tx: &Texts, view: &ProjectsView) -> Vec<Block> {
    let blocks = projects_blocks_plain(tx, view);
    let again = Target::Code {
        tab: paapeos_core::shell::launcher::CodeTab::Projects,
        q: None,
    };
    tx.settle_failures(blocks, "projects.off_what", again)
}

fn projects_blocks_plain(tx: &Texts, view: &ProjectsView) -> Vec<Block> {
    let bare = Figure::Board {
        steps: Vec::new(),
        things: Vec::new(),
    };
    if view.projects.is_empty() {
        let (none, note) = (tx.t("projects.none"), tx.t("projects.none_note"));
        let mut blocks = tx.nothing(bare, none, note, true);
        blocks.push(tx.not_configured(String::new(), PROJECTS_HINT.to_string()));
        return blocks;
    }
    // "Nothing waits" is a fact only when every project answered, now, and
    // its decisions were all read. Anything less is said in the sentence,
    // and the screen is never "all good".
    let read: Vec<&Project> = view
        .projects
        .iter()
        .filter_map(|entry| entry.project.ready())
        .collect();
    let unread: Vec<&ProjectEntry> = view
        .projects
        .iter()
        .filter(|entry| entry.project.ready().is_none())
        .collect();
    let first = unread.first().and_then(|entry| entry.project.failure());
    if let (true, Some(failure)) = (read.is_empty(), first) {
        return tx.silent(bare, (tx.t("projects.off"), None), failure, None);
    }
    let short_of = read
        .iter()
        .any(|project| cut(project, "decisions") || cut(project, "issues"));
    let older = read.iter().filter(|project| project.stale.is_some());
    let oldest = older.min_by_key(|project| project.read_at);
    let unsure = !unread.is_empty() || oldest.is_some() || short_of;
    let waiting = view.waiting();
    let headline = match (waiting, unsure) {
        (0, false) => tx.t("projects.nothing_waiting"),
        (0, true) => tx.t("projects.nothing_found"),
        _ => most_waiting(tx, &view.projects),
    };
    let mut note = Vec::new();
    if let Some(entry) = unread.first() {
        let why = lane(tx, entry).note.unwrap_or_default();
        let names = [
            ("project", called(&view.projects, entry)),
            ("why", why.as_str()),
        ];
        note.push(tx.with("projects.unread", &names));
        if unread.len() > 1 {
            note.push(tx.count("projects.unread_more", unread.len() as u64 - 1));
        }
    }
    if let Some(oldest) = oldest {
        note.push(tx.with("projects.read_at", &[("time", &read_time(oldest))]));
    }
    if short_of {
        note.push(tx.t("projects.read_partly"));
    }
    let figure = Figure::Board {
        steps: vec![
            tx.t("projects.todo"),
            tx.t("projects.in_progress"),
            tx.t("projects.done"),
        ],
        things: view.projects.iter().map(|entry| lane(tx, entry)).collect(),
    };
    let fact = (waiting > 0).then(|| Fact {
        value: waiting.to_string(),
        label: if unsure {
            tx.t("projects.unit_at_least")
        } else {
            tx.count("projects.unit", waiting)
        },
    });
    let mut blocks = vec![
        figure.block(&headline),
        Block::Hero {
            eyebrow: note.join(" "),
            headline,
            health: if waiting > 0 {
                Health::Degraded
            } else if unsure {
                Health::Unknown
            } else {
                Health::Up
            },
            facts: fact.into_iter().collect(),
        },
    ];
    if !unread.is_empty() {
        blocks.extend(tx.see_services());
    }
    blocks.extend(waiting_rows(tx, &view.projects));
    let line = |entry: &ProjectEntry| Card {
        title: entry.repository.clone(),
        subtitle: match &entry.project {
            Section::Ready(project) => Some(line(tx, project)),
            Section::Failed(failure) => Some(tx.why(failure)),
            Section::NotConfigured => None,
        },
        status: entry.project.failure().map(|_| Status {
            health: Health::Unknown,
            label: tx.t("figure.part_unread"),
        }),
        target: Some(Target::Project {
            project: entry.id.clone(),
        }),
        ..Card::default()
    };
    let title = tx.count("projects.count", view.projects.len() as u64);
    blocks.extend(rows(title, view.projects.iter().map(line).collect()));
    blocks
}

/// The project most of what waits is in: `portal: 2 decisions open`.
fn most_waiting(tx: &Texts, entries: &[ProjectEntry]) -> String {
    let mut most = (0, "");
    for entry in entries {
        let project = entry.project.ready();
        let count = project.map_or(0, |project| project.waiting().count() as u64);
        if count > most.0 {
            most = (count, called(entries, entry));
        }
    }
    let said = tx.count("projects.decisions", most.0);
    tx.with("projects.of_one", &[("project", most.1), ("said", &said)])
}

/// The projects as a screen (`GET /api/v1/projects/ui`).
#[must_use]
pub fn projects(tx: &Texts, view: &ProjectsView) -> Screen {
    Screen {
        module: Module::Apps,
        title: tx.t("projects.title"),
        blocks: projects_blocks(tx, view),
    }
}

/// A screen that says there is no such project.
#[must_use]
pub fn not_found(tx: &Texts, id: &str) -> Screen {
    Screen {
        module: Module::Apps,
        title: tx.t("projects.title"),
        blocks: vec![Block::Notice {
            title: String::new(),
            tone: Tone::Failed,
            text: tx.t("projects.no_such_project"),
            detail: None,
            code: Some(id.to_string()),
        }],
    }
}

fn roadmap_block(tx: &Texts, project: &Project) -> Option<Block> {
    let open = project
        .roadmap
        .iter()
        .filter(|milestone| milestone.state != ItemState::Closed);
    let closed = project
        .roadmap
        .iter()
        .filter(|milestone| milestone.state == ItemState::Closed)
        .take(CLOSED_MILESTONES);
    let rows: Vec<Vec<Cell>> = open
        .chain(closed)
        .map(|milestone: &Milestone| {
            let (meter, count) = match milestone.progress() {
                Some(progress) if progress.total > 0 => (
                    Cell::Meter {
                        // Whole numbers of at most a few thousand.
                        #[allow(clippy::cast_precision_loss)]
                        percent: progress.done as f64 * 100.0 / progress.total as f64,
                        label: tx.t("projects.col.progress"),
                        // Progress has no limit: it advances, and never
                        // asks for attention like a full disk (ADR 88).
                        limit: None,
                        usual: None,
                    },
                    Cell::text(
                        tx.t("projects.of")
                            .replace("{done}", &progress.done.to_string())
                            .replace("{total}", &progress.total.to_string()),
                    ),
                ),
                Some(_) => (Cell::Empty, Cell::text(tx.t("projects.no_issues"))),
                // No counts: not known, never a full bar.
                None => (Cell::Empty, Cell::text(tx.t("projects.checks.unknown"))),
            };
            let state = if milestone.complete() {
                Some(tx.t("projects.completed"))
            } else if milestone.state == ItemState::Closed {
                Some(tx.t("projects.closed"))
            } else {
                None
            };
            vec![
                Cell::link(milestone.title.clone(), milestone.url.as_deref()),
                meter,
                count,
                match (state, &milestone.due) {
                    (Some(state), _) => Cell::text(state),
                    (None, Some(due)) => Cell::text(format::timestamp(due)),
                    (None, None) => Cell::Empty,
                },
            ]
        })
        .collect();
    (!rows.is_empty()).then(|| Block::Table {
        title: tx.t("projects.roadmap"),
        note: None,
        columns: vec![
            Column::text(tx.t("projects.col.milestone")),
            Column::text(tx.t("projects.col.progress")),
            Column::text(tx.t("projects.col.issues")),
            Column::text(tx.t("projects.col.due")),
        ],
        rows,
    })
}

fn in_progress_block(tx: &Texts, project: &Project) -> Option<Block> {
    let rows: Vec<Vec<Cell>> = project
        .at(Stage::InProgress)
        .map(|task| {
            let (work, checks) = match &task.work {
                Some(Work::Pull {
                    number,
                    url,
                    checks,
                }) => (
                    Cell::link(
                        tx.t("projects.pull")
                            .replace("{number}", &number.to_string()),
                        url.as_deref(),
                    ),
                    checks_cell(tx, *checks),
                ),
                Some(Work::Branch { name }) => (Cell::code(name.clone()), Cell::Empty),
                _ => (Cell::Empty, Cell::Empty),
            };
            vec![issue_cell(task), work, checks, labels_cell(task)]
        })
        .collect();
    (!rows.is_empty()).then(|| Block::Table {
        title: tx.t("projects.in_progress"),
        note: None,
        columns: vec![
            Column::text(tx.t("projects.col.issue")),
            Column::text(tx.t("projects.col.work")),
            Column::text(tx.t("projects.col.checks")),
            Column::text(tx.t("projects.col.labels")),
        ],
        rows,
    })
}

/// The issues at `stage` that do not wait for the reader, as a table of
/// at most [`TODO_ROWS`] rows that says how many more there are.
fn stage_block(
    tx: &Texts,
    project: &Project,
    stage: Stage,
    title: &str,
    note: Option<String>,
) -> Option<Block> {
    let tasks: Vec<&Task> = project.at(stage).filter(|task| !task.waiting).collect();
    if tasks.is_empty() {
        return None;
    }
    let more = tasks.len().saturating_sub(TODO_ROWS) as u64;
    let note = match (note, more) {
        (note, 0) => note,
        (None, more) => Some(tx.count("projects.more", more)),
        (Some(note), more) => Some(format!("{note} {}", tx.count("projects.more", more))),
    };
    Some(Block::Table {
        title: tx.t(title),
        note,
        columns: vec![
            Column::text(tx.t("projects.col.issue")),
            Column::text(tx.t("projects.col.milestone")),
            Column::text(tx.t("projects.col.labels")),
        ],
        rows: tasks
            .into_iter()
            .take(TODO_ROWS)
            .map(|task| {
                vec![
                    issue_cell(task),
                    Cell::optional(task.issue.milestone.as_deref()),
                    labels_cell(task),
                ]
            })
            .collect(),
    })
}

fn pulls_block(tx: &Texts, project: &Project) -> Option<Block> {
    (!project.pulls.is_empty()).then(|| Block::Table {
        title: tx.t("projects.pulls"),
        note: None,
        columns: vec![
            Column::text(tx.t("projects.col.pull")),
            Column::text(tx.t("projects.col.branch")),
            Column::text(tx.t("projects.col.checks")),
        ],
        rows: project
            .pulls
            .iter()
            .map(|pull| {
                let title = if pull.draft {
                    format!(
                        "#{} {} ({})",
                        pull.number,
                        pull.title,
                        tx.t("projects.draft")
                    )
                } else {
                    format!("#{} {}", pull.number, pull.title)
                };
                vec![
                    Cell::link(title, pull.url.as_deref()),
                    Cell::code(pull.branch.clone()),
                    checks_cell(tx, pull.checks),
                ]
            })
            .collect(),
    })
}

fn releases_block(tx: &Texts, project: &Project) -> Option<Block> {
    (!project.releases.is_empty()).then(|| Block::Table {
        title: tx.t("projects.releases"),
        note: None,
        columns: vec![
            Column::text(tx.t("projects.col.release")),
            Column::text(tx.t("projects.col.published")),
        ],
        rows: project
            .releases
            .iter()
            .map(|release| {
                let mut name = match &release.name {
                    Some(name) => format!("{} ({name})", release.tag),
                    None => release.tag.clone(),
                };
                if release.prerelease {
                    name = format!("{name}, {}", tx.t("projects.prerelease"));
                }
                vec![
                    Cell::link(name, release.url.as_deref()),
                    match &release.published {
                        Some(published) => Cell::text(format::timestamp(published)),
                        None => Cell::Empty,
                    },
                ]
            })
            .collect(),
    })
}

/// One project's blocks: its line as a headline, what waits, then the
/// roadmap, the work in progress, what is to do, the pull requests and
/// the releases, and what was not read.
#[must_use]
pub fn project_blocks(tx: &Texts, entry: &ProjectEntry) -> Vec<Block> {
    let project = match &entry.project {
        Section::Ready(project) => project,
        Section::Failed(failure) => {
            let mut blocks = vec![tx.failed_source(&entry.repository, failure)];
            let again = Target::Project {
                project: entry.id.clone(),
            };
            blocks = tx.settle_failures(blocks, "projects.off_what", again);
            return blocks;
        }
        Section::NotConfigured => {
            return vec![tx.not_configured(entry.repository.clone(), PROJECTS_HINT.to_string())]
        }
    };
    let summary = project.summary();
    let mut facts = vec![
        Fact {
            value: summary.in_progress.to_string(),
            label: tx.t("projects.fact.in_progress"),
        },
        Fact {
            value: summary.todo.to_string(),
            label: tx.t("projects.fact.todo"),
        },
        Fact {
            value: summary.waiting.to_string(),
            label: tx.t("projects.fact.waiting"),
        },
    ];
    if summary.unknown > 0 {
        facts.push(Fact {
            value: summary.unknown.to_string(),
            label: tx.t("projects.fact.unknown"),
        });
    }
    let mut blocks = vec![Block::Hero {
        eyebrow: format!("{} · {}", entry.host, entry.repository),
        headline: progress_line(
            tx,
            project,
            &summary,
            project.tasks.len() as u64,
            cut(project, "issues"),
        ),
        // What is older, or read in part, is never "all good".
        health: if project.stale.is_some() {
            Health::Unknown
        } else if summary.waiting > 0 || summary.failing > 0 {
            Health::Degraded
        } else if !project.partial.is_empty() {
            Health::Unknown
        } else {
            Health::Up
        },
        facts,
    }];
    if let Some(why) = &project.stale {
        blocks.push(Block::Notice {
            title: String::new(),
            tone: Tone::Failed,
            text: tx
                .t("projects.older")
                .replace("{time}", &read_time(project)),
            detail: None,
            code: Some(why.clone()),
        });
    }
    blocks.extend(waiting_block(tx, project));
    blocks.extend(roadmap_block(tx, project));
    blocks.extend(in_progress_block(tx, project));
    blocks.extend(stage_block(tx, project, Stage::Todo, "projects.todo", None));
    blocks.extend(stage_block(
        tx,
        project,
        Stage::Unknown,
        "projects.unknown",
        Some(tx.t("projects.unknown_note")),
    ));
    blocks.extend(pulls_block(tx, project));
    blocks.extend(releases_block(tx, project));
    if blocks.len() == 1 && project.stale.is_none() {
        blocks.push(tx.empty(String::new()));
    }
    if !project.partial.is_empty() {
        let lists: Vec<String> = project
            .partial
            .iter()
            .map(|list| tx.known("projects.list", list))
            .collect();
        blocks.push(Block::Notice {
            title: String::new(),
            tone: Tone::Empty,
            text: tx
                .t("projects.partial")
                .replace("{lists}", &lists.join(", ")),
            detail: Some(tx.t("projects.partial_detail")),
            code: None,
        });
    }
    blocks
}

/// One project as a screen (the place `Target::Project`).
#[must_use]
pub fn project(tx: &Texts, entry: &ProjectEntry) -> Screen {
    Screen {
        module: Module::Apps,
        title: entry.repository.clone(),
        blocks: project_blocks(tx, entry),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use paapeos_core::presentation::i18n::{I18n, Lang};
    use paapeos_core::projects::{Issue, Listed, ProjectRead, Pull, Release, DECISION_LABEL};
    use paapeos_core::section::{Failure, FailureKind};

    fn issue(number: u64, labels: &[&str]) -> Issue {
        Issue {
            number,
            title: format!("Issue {number}"),
            url: Some(format!("https://git.example.org/ana/site/issues/{number}")),
            state: ItemState::Open,
            labels: labels.iter().map(|label| label.to_string()).collect(),
            milestone: Some("0.12".into()),
        }
    }

    fn read() -> ProjectRead {
        ProjectRead {
            repository: "ana/site".into(),
            milestones: Listed::whole(vec![Milestone {
                title: "0.12".into(),
                url: None,
                state: ItemState::Open,
                open: None,
                done: Some(3),
                due: None,
            }]),
            issues: Listed::whole(vec![
                issue(1, &["needs-decision"]),
                issue(2, &[]),
                issue(3, &[]),
            ]),
            pulls: Listed::whole(vec![Pull {
                number: 9,
                title: "Work".into(),
                url: None,
                branch: "topic".into(),
                draft: true,
                closes: vec![2],
                checks: Checks::Unknown,
            }]),
            releases: Listed::whole(vec![Release {
                tag: "v0.11.0".into(),
                name: None,
                url: None,
                published: Some("2026-12-01T10:00:00Z".into()),
                prerelease: false,
            }]),
            read_at: 1_798_761_600,
            ..ProjectRead::default()
        }
    }

    fn entry(read: ProjectRead) -> ProjectEntry {
        ProjectEntry {
            id: "git/ana/site".into(),
            host: "Git".into(),
            repository: "ana/site".into(),
            decision_label: DECISION_LABEL.into(),
            project: Section::Ready(Project::from_read(read, DECISION_LABEL)),
        }
    }

    fn with<T>(lang: Lang, run: impl FnOnce(&Texts) -> T) -> T {
        let i18n = I18n::load().unwrap();
        run(&Texts {
            i18n: &i18n,
            lang,
            site: "lab",
            adapters: &[],
            caller: None,
            asker: &paapeos_core::people::NOBODY,
        })
    }

    fn titles(blocks: &[Block]) -> Vec<String> {
        blocks
            .iter()
            .map(|block| match block {
                Block::Hero { headline, .. } => format!("hero: {headline}"),
                Block::Table { title, .. } | Block::Cards { title, .. } => title.clone(),
                Block::Figure { .. } => "figure".into(),
                Block::Notice { text, .. } => format!("notice: {text}"),
                _ => "other".into(),
            })
            .collect()
    }

    #[test]
    fn the_first_screen_is_a_sentence_what_waits_and_a_line_per_project() {
        let view = ProjectsView {
            projects: vec![
                entry(read()),
                ProjectEntry {
                    id: "git/ana/other".into(),
                    repository: "ana/other".into(),
                    project: Section::Failed(Failure::new(FailureKind::Timeout, "timed out")),
                    ..entry(read())
                },
            ],
        };
        with(Lang::En, |tx| {
            let blocks = projects_blocks(tx, &view);
            assert_eq!(
                titles(&blocks),
                [
                    "figure",
                    "hero: site: 1 decision open",
                    "other",
                    "other",
                    "1 waiting",
                    "2 projects"
                ]
            );
            // One project did not answer: what waits is a floor, and which one
            // it is stands in the line of detail, never in the number.
            assert!(
                matches!(&blocks[1], Block::Hero { facts, eyebrow, health: Health::Degraded, .. }
                if facts.len() == 1 && facts[0].value == "1"
                    && facts[0].label == "wait for you, at least"
                    && eyebrow == "other could not be read: the code host did not answer.")
            );
            let Block::Figure {
                figure: Figure::Board { steps, things },
                ..
            } = &blocks[0]
            else {
                panic!("a board")
            };
            assert_eq!(steps, &["To do", "In progress", "Done"]);
            // Three of the six are done and one is under way.
            assert_eq!(things[0].counts, [2, 1, 3]);
            assert_eq!((things[0].waiting, things[0].failing), (1, 0));
            assert_eq!(things[0].note.as_deref(), Some("milestone 0.12"));
            assert!(
                matches!(&things[0].target, Some(Target::Project { project })
                if project == "git/ana/site")
            );
            // The one that was not read has no count of its own.
            assert_eq!(things[1].state, Some(Health::Unknown));
            assert_eq!(things[1].counts, [0, 0, 0]);
            let Block::Cards { cards, .. } = &blocks[5] else {
                panic!("the projects")
            };
            assert_eq!(
                cards[0].subtitle.as_deref(),
                Some("0.12: 3 of 6 done, 1 waiting for you")
            );
            // A project that could not be read says why, in its own line, and
            // what the host answered is not a sentence.
            assert_eq!(
                cards[1].subtitle.as_deref(),
                Some("It took too long to answer.")
            );
            assert!(cards.iter().all(|card| card.target.is_some()));
            // What waits leads to the issue itself.
            let Block::Cards { cards, .. } = &blocks[4] else {
                panic!("what waits")
            };
            assert_eq!(cards[0].title, "Issue 1");
            assert!(cards[0].url.as_deref().unwrap().ends_with("/issues/1"));
            assert_eq!(
                cards[0].subtitle.as_deref(),
                Some("site · #1 · needs-decision")
            );
        });
        with(Lang::Pt, |tx| {
            let project = Project::from_read(read(), DECISION_LABEL);
            assert_eq!(line(tx, &project), "0.12: 3 de 6 prontas, 1 esperando você");
        });
        with(Lang::Es, |tx| {
            let project = Project::from_read(read(), DECISION_LABEL);
            assert_eq!(
                line(tx, &project),
                "0.12: 3 de 6 listas, 1 esperando por ti"
            );
        });
    }

    #[test]
    fn nothing_waiting_is_said_only_when_every_project_answered() {
        let mut quiet = read();
        quiet.issues.items[0].labels.clear();
        with(Lang::En, |tx| {
            let all = ProjectsView {
                projects: vec![entry(quiet.clone())],
            };
            assert_eq!(
                titles(&projects_blocks(tx, &all))[1],
                "hero: Nothing is waiting for you"
            );
            let some = ProjectsView {
                projects: vec![
                    entry(quiet.clone()),
                    ProjectEntry {
                        project: Section::Failed(Failure::new(FailureKind::Timeout, "timed out")),
                        ..entry(quiet.clone())
                    },
                ],
            };
            let blocks = projects_blocks(tx, &some);
            assert_eq!(
                titles(&blocks)[1],
                "hero: Nothing waiting was found, but not everything was read"
            );
            // Nothing was found: that is no number, and what was not read is
            // named.
            assert!(matches!(
                &blocks[1],
                Block::Hero { health: Health::Unknown, facts, eyebrow, .. }
                    if facts.is_empty() && eyebrow.starts_with("ana/site could not be read:")
            ));
            // None of them answers: the place is off, and says it once.
            let off = ProjectsView {
                projects: vec![some.projects[1].clone(), some.projects[1].clone()],
            };
            let blocks = projects_blocks(tx, &off);
            assert!(matches!(&blocks[0], Block::Figure { figure, .. } if figure.is_bare()));
            assert_eq!(titles(&blocks)[1], "hero: The projects could not be read");
            let json = serde_json::to_string(&blocks).unwrap();
            assert_eq!(json.matches("timed out").count(), 1, "{json}");
            // Nothing configured: how to add one, not an empty list.
            let none = projects_blocks(tx, &ProjectsView::default());
            assert!(matches!(&none[0], Block::Figure { figure, .. } if figure.is_bare()));
            assert!(matches!(
                none.last().unwrap(),
                Block::Notice { tone: Tone::NotConfigured, code: Some(code), .. }
                    if code.contains("github")
            ));
        });
    }

    #[test]
    fn an_older_or_partial_reading_is_never_shown_as_a_fact() {
        let mut quiet = read();
        quiet.issues.items[0].labels.clear();
        with(Lang::En, |tx| {
            // Every reading is older: "nothing waits" was true at that
            // time, and the screen says which time.
            let mut old = quiet.clone();
            old.stale = Some("github: the host limits how often it is asked".into());
            let view = ProjectsView {
                projects: vec![entry(old)],
            };
            let blocks = projects_blocks(tx, &view);
            assert_eq!(
                titles(&blocks)[1],
                "hero: Nothing waiting was found, but not everything was read"
            );
            assert!(matches!(
                &blocks[1],
                Block::Hero { health: Health::Unknown, eyebrow, .. }
                    if eyebrow == "The oldest reading is of 2027-01-01 00:00 UTC."
            ));
            let Block::Cards { cards, .. } = blocks.last().unwrap() else {
                panic!("the projects")
            };
            assert_eq!(
                cards[0].subtitle.as_deref(),
                Some("0.12: 3 of 6 done, as read at 2027-01-01 00:00 UTC")
            );

            // A backlog cut by the limit: a count that is a floor says so,
            // in the line and in the sentence.
            let mut long = quiet.clone();
            long.milestones.items.clear();
            long.issues.complete = false;
            let project = Project::from_read(long.clone(), DECISION_LABEL);
            assert_eq!(line(tx, &project), "v0.11.0: 1 in progress, read in part");
            let view = ProjectsView {
                projects: vec![entry(long.clone())],
            };
            assert!(matches!(
                &projects_blocks(tx, &view)[1],
                Block::Hero {
                    health: Health::Unknown,
                    ..
                }
            ));
            // The same on the project's own screen.
            assert!(matches!(
                &project_blocks(tx, &entry(long.clone()))[0],
                Block::Hero { health: Health::Unknown, headline, .. }
                    if headline == "v0.11.0: 1 in progress"
            ));

            // Not even every decision was read: "1 waiting" is "at least 1".
            long.issues.items[0].labels = vec!["needs-decision".into()];
            long.decisions_cut = true;
            let project = Project::from_read(long.clone(), DECISION_LABEL);
            assert_eq!(
                line(tx, &project),
                "v0.11.0: 1 in progress, at least 1 waiting for you, read in part"
            );
            let view = ProjectsView {
                projects: vec![entry(long)],
            };
            let blocks = projects_blocks(tx, &view);
            assert!(matches!(&blocks[1], Block::Hero { facts, eyebrow, .. }
                if facts[0].value == "1" && facts[0].label == "wait for you, at least"
                    && eyebrow == "Not every issue was read."));
        });
    }

    #[test]
    fn issue_labels_follow_their_task_across_the_project_tables() {
        with(Lang::Pt, |tx| {
            let mut data = read();
            data.issues.items[1].labels = vec!["area:portal".into(), "priority:high".into()];
            let blocks = project_blocks(tx, &entry(data));
            for index in [1, 3, 4] {
                let Block::Table { columns, rows, .. } = &blocks[index] else {
                    panic!("a task table")
                };
                assert_eq!(columns.last().unwrap().label, "Etiquetas");
                assert_eq!(columns.len(), rows[0].len());
            }
            let tags = |index: usize| {
                let Block::Table { rows, .. } = &blocks[index] else {
                    unreachable!()
                };
                rows[0].last().unwrap()
            };
            assert!(matches!(tags(1), Cell::Tags { tags } if tags == &["needs-decision"]));
            assert!(
                matches!(tags(3), Cell::Tags { tags } if tags == &["area:portal", "priority:high"])
            );
            assert!(matches!(tags(4), Cell::Empty));
        });
    }

    #[test]
    fn a_project_opens_into_its_details_and_says_what_it_does_not_know() {
        with(Lang::En, |tx| {
            let blocks = project_blocks(tx, &entry(read()));
            assert_eq!(
                titles(&blocks),
                [
                    "hero: 0.12: 3 of 6 done",
                    "Waiting for you",
                    "Roadmap",
                    "In progress",
                    "To do",
                    "Pull requests",
                    "Releases"
                ]
            );
            // Checks that were not read are "not known", never passing.
            let Block::Table { rows, .. } = &blocks[3] else {
                panic!("a table")
            };
            assert!(matches!(
                &rows[0][2],
                Cell::Status { health: Health::Unknown, label } if label == "not known"
            ));
            // What waits is not listed a second time under "to do".
            let Block::Table { rows, .. } = &blocks[4] else {
                panic!("a table")
            };
            assert_eq!(rows.len(), 1);

            // An older reading, cut lists and a milestone without counts.
            let mut partial = read();
            partial.stale = Some("github: the host limits how often it is asked".into());
            partial.branches.complete = false;
            partial.milestones.items[0].done = None;
            let blocks = project_blocks(tx, &entry(partial));
            let titles = titles(&blocks);
            assert_eq!(titles[0], "hero: 0.12: progress not known");
            assert!(titles[1].starts_with("notice: This is what was read at 2027-01-01 00:00 UTC"));
            assert!(titles.contains(&"Not known".to_string()));
            assert!(!titles.contains(&"To do".to_string()));
            assert!(titles.last().unwrap().contains("branches"));
            let Block::Table { rows, .. } = &blocks[3] else {
                panic!("the roadmap")
            };
            assert_eq!(rows[0][1], Cell::Empty, "no bar without the counts");

            let failed = ProjectEntry {
                project: Section::Failed(Failure::new(FailureKind::Unreachable, "x: HTTP 502")),
                ..entry(read())
            };
            assert!(matches!(
                &project_blocks(tx, &failed)[0],
                Block::Notice {
                    tone: Tone::Failed,
                    ..
                }
            ));
        });
    }

    #[test]
    fn a_complete_milestone_is_completed_and_the_title_names_the_release_and_work() {
        let mut data = read();
        data.milestones.items = vec![Milestone {
            title: "0.13.0".into(),
            url: None,
            state: ItemState::Open,
            open: None,
            done: Some(21),
            due: Some("2026-12-31T00:00:00Z".into()),
        }];
        data.releases.items[0].tag = "v0.18.1".into();
        with(Lang::Pt, |tx| {
            let project = Project::from_read(data.clone(), DECISION_LABEL);
            assert!(line(tx, &project).starts_with("v0.18.1: 1 em andamento"));
            let blocks = project_blocks(tx, &entry(data));
            assert!(matches!(
                &blocks[0],
                Block::Hero { headline, .. } if headline == "v0.18.1: 1 em andamento"
            ));
            let Some(Block::Table { rows, .. }) = blocks
                .iter()
                .find(|block| matches!(block, Block::Table { title, .. } if title == "Roadmap"))
            else {
                panic!("a milestone table")
            };
            assert!(matches!(&rows[0][3], Cell::Text { text } if text == "Concluído"));
            assert!(matches!(
                &rows[0][1],
                Cell::Meter {
                    percent,
                    limit: None,
                    usual: None,
                    ..
                } if (*percent - 100.0).abs() < f64::EPSILON
            ));
            let json = serde_json::to_string(&blocks).unwrap();
            assert!(
                !json.contains("alto") && !json.contains("elevado"),
                "{json}"
            );
        });
    }

    #[test]
    fn a_milestone_named_like_a_placeholder_is_shown_as_it_is() {
        let mut odd = read();
        odd.milestones.items[0].title = "{done} of {total} {milestone}".into();
        for issue in &mut odd.issues.items {
            issue.milestone = Some("{done} of {total} {milestone}".into());
        }
        with(Lang::En, |tx| {
            let project = Project::from_read(odd, DECISION_LABEL);
            assert!(
                line(tx, &project).starts_with("{done} of {total} {milestone}: 3 of 6 done"),
                "{}",
                line(tx, &project)
            );
        });
    }

    #[test]
    fn a_long_backlog_is_counted_not_listed() {
        let mut long = read();
        long.pulls.items.clear();
        long.issues.items = (1..=30).map(|number| issue(number, &[])).collect();
        with(Lang::En, |tx| {
            let blocks = project_blocks(tx, &entry(long));
            let Some(Block::Table { rows, note, .. }) = blocks
                .iter()
                .find(|block| matches!(block, Block::Table { title, .. } if title == "To do"))
            else {
                panic!("to do")
            };
            assert_eq!(rows.len(), TODO_ROWS);
            assert_eq!(note.as_deref(), Some("And 10 more on the host."));
        });
    }
}

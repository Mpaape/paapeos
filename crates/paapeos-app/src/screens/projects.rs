//! The projects' screens (ADR 37), disclosed in steps. The first one is a
//! sentence, what waits for the reader, and one line per project;
//! everything else is one project's own screen, opened from its line.

use super::Texts;
use paapeos_core::model::{time, Health, Module};
use paapeos_core::presentation::format;
use paapeos_core::presentation::ui::{Block, Cell, Column, Fact, Screen, Target, Tone};
use paapeos_core::projects::{
    Checks, ItemState, Milestone, Project, ProjectEntry, ProjectsView, Stage, Summary, Task, Work,
};
use paapeos_core::Section;

/// What to add to the configuration for a project.
pub const PROJECTS_HINT: &str = "[[services]]\nid = \"hub\"\nadapter = \"github\"        # or: forgejo, with its url\n# token_file = \"/run/secrets/paapeos/github\"   # only for a private repository\n\n[services.options]\nrepositories = [\"example/site\"]\n# decision_label = \"needs-decision\"";

/// Most issues listed under "to do"; the rest is counted.
const TODO_ROWS: usize = 20;
/// Most closed milestones of a roadmap.
const CLOSED_MILESTONES: usize = 3;

/// The start of a project's line: how far its current milestone is, or
/// how many issues are open when it has none.
///
/// `cut` is whether the list of open issues was cut: their number is then
/// said as "at least".
fn progress_line(tx: &Texts, summary: &Summary, open: u64, cut: bool) -> String {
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
        (None, _) if cut => tx.count("projects.line.open_at_least", open),
        (None, _) => tx.count("projects.line.open", open),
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

/// What waits for the reader, over `entries`: one row per issue.
fn waiting_block(tx: &Texts, entries: &[&ProjectEntry], with_project: bool) -> Option<Block> {
    let mut rows = Vec::new();
    for entry in entries {
        let Some(project) = entry.project.ready() else {
            continue;
        };
        for task in project.waiting() {
            let mut row = vec![issue_cell(task)];
            if with_project {
                row.push(Cell::text(entry.repository.clone()));
            } else {
                row.push(Cell::optional(task.issue.milestone.as_deref()));
            }
            row.push(labels_cell(task));
            rows.push(row);
        }
    }
    (!rows.is_empty()).then(|| Block::Table {
        title: tx.t("projects.waiting_title"),
        note: None,
        columns: vec![
            Column::text(tx.t("projects.col.issue")),
            Column::text(tx.t(if with_project {
                "projects.col.project"
            } else {
                "projects.col.milestone"
            })),
            Column::text(tx.t("projects.col.labels")),
        ],
        rows,
    })
}

/// The first screen's blocks, without the screen around them: one
/// sentence, what waits, and one line per project.
#[must_use]
pub fn projects_blocks(tx: &Texts, view: &ProjectsView) -> Vec<Block> {
    let title = tx.t("projects.title");
    if view.projects.is_empty() {
        return vec![tx.not_configured(title, PROJECTS_HINT.to_string())];
    }
    let waiting = view.waiting();
    // "Nothing waits" is a fact only when every project answered, now, and
    // its decisions were all read. Anything less is said in the sentence,
    // and the screen is never "all good".
    let unread = view
        .projects
        .iter()
        .filter(|entry| entry.project.ready().is_none())
        .count() as u64;
    let read: Vec<&Project> = view
        .projects
        .iter()
        .filter_map(|entry| entry.project.ready())
        .collect();
    let older: Vec<&Project> = read
        .iter()
        .copied()
        .filter(|project| project.stale.is_some())
        .collect();
    let short = read
        .iter()
        .any(|project| cut(project, "decisions") || cut(project, "issues"));
    let unsure = unread > 0 || !older.is_empty() || short;
    let mut facts = Vec::new();
    if unread > 0 {
        facts.push(Fact {
            value: unread.to_string(),
            label: tx.t("projects.fact.unread"),
        });
    }
    if let Some(oldest) = older.iter().min_by_key(|project| project.read_at) {
        facts.push(Fact {
            value: read_time(oldest),
            label: tx.t("projects.fact.oldest"),
        });
    }
    let mut blocks = vec![Block::Hero {
        eyebrow: title,
        headline: match (waiting, unsure) {
            (0, false) => tx.t("projects.nothing_waiting"),
            (0, true) => tx.t("projects.nothing_found"),
            (waiting, false) => tx.count("projects.waiting", waiting),
            (waiting, true) => tx.count("projects.waiting_at_least", waiting),
        },
        health: if waiting > 0 {
            Health::Degraded
        } else if unsure {
            Health::Unknown
        } else {
            Health::Up
        },
        facts,
    }];
    let entries: Vec<&ProjectEntry> = view.projects.iter().collect();
    blocks.extend(waiting_block(tx, &entries, true));
    blocks.push(Block::Table {
        title: tx.t("projects.list_title"),
        note: None,
        columns: vec![
            Column::text(tx.t("projects.col.project")),
            Column::text(tx.t("projects.col.now")),
        ],
        rows: view
            .projects
            .iter()
            .map(|entry| {
                vec![
                    Cell::Open {
                        text: entry.repository.clone(),
                        target: Target::Project {
                            project: entry.id.clone(),
                        },
                    },
                    match &entry.project {
                        Section::Ready(project) => Cell::text(line(tx, project)),
                        Section::Failed(failure) => Cell::Warning {
                            text: failure.message.clone(),
                        },
                        Section::NotConfigured => Cell::Empty,
                    },
                ]
            })
            .collect(),
    });
    blocks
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
            vec![
                Cell::link(milestone.title.clone(), milestone.url.as_deref()),
                meter,
                count,
                match (milestone.state, &milestone.due) {
                    (ItemState::Closed, _) => Cell::text(tx.t("projects.closed")),
                    (_, Some(due)) => Cell::text(format::timestamp(due)),
                    (_, None) => Cell::Empty,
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
        Section::Failed(failure) => return vec![tx.failed(entry.repository.clone(), failure)],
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
    blocks.extend(waiting_block(tx, &[entry], false));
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
                Block::Table { title, .. } => title.clone(),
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
                    // One project did not answer: what waits is a floor.
                    "hero: At least 1 item is waiting for you; not everything was read",
                    "Waiting for you",
                    "Projects"
                ]
            );
            let Block::Table { rows, .. } = &blocks[2] else {
                panic!("a table")
            };
            assert!(matches!(
                &rows[0][0],
                Cell::Open { text, target: Target::Project { project } }
                    if text == "ana/site" && project == "git/ana/site"
            ));
            assert_eq!(
                rows[0][1],
                Cell::text("0.12: 3 of 6 done, 1 waiting for you")
            );
            // A project that could not be read says why, in its own line.
            assert!(matches!(&rows[1][1], Cell::Warning { text } if text == "timed out"));
            // What waits leads to the issue itself.
            let Block::Table { rows, .. } = &blocks[1] else {
                panic!("a table")
            };
            assert!(matches!(&rows[0][0], Cell::Link { text, url }
                if text == "#1 Issue 1" && url.ends_with("/issues/1")));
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
                titles(&projects_blocks(tx, &all))[0],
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
                titles(&blocks)[0],
                "hero: Nothing waiting was found, but not everything was read"
            );
            assert!(matches!(
                &blocks[0],
                Block::Hero { health: Health::Unknown, facts, .. }
                    if facts[0].value == "1" && facts[0].label == "could not be read"
            ));
            // Nothing configured: how to add one, not an empty list.
            let none = projects_blocks(tx, &ProjectsView::default());
            assert!(matches!(
                &none[0],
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
                titles(&blocks)[0],
                "hero: Nothing waiting was found, but not everything was read"
            );
            assert!(matches!(
                &blocks[0],
                Block::Hero { health: Health::Unknown, facts, .. }
                    if facts[0].value == "2027-01-01 00:00 UTC" && facts[0].label == "oldest reading"
            ));
            let Block::Table { rows, .. } = blocks.last().unwrap() else {
                panic!("the projects")
            };
            assert_eq!(
                rows[0][1],
                Cell::text("0.12: 3 of 6 done, as read at 2027-01-01 00:00 UTC")
            );

            // A backlog cut by the limit: a count that is a floor says so,
            // in the line and in the sentence.
            let mut long = quiet.clone();
            long.milestones.items.clear();
            long.issues.complete = false;
            let project = Project::from_read(long.clone(), DECISION_LABEL);
            assert_eq!(line(tx, &project), "at least 3 open issues, read in part");
            let view = ProjectsView {
                projects: vec![entry(long.clone())],
            };
            assert!(matches!(
                &projects_blocks(tx, &view)[0],
                Block::Hero {
                    health: Health::Unknown,
                    ..
                }
            ));
            // The same on the project's own screen.
            assert!(matches!(
                &project_blocks(tx, &entry(long.clone()))[0],
                Block::Hero { health: Health::Unknown, headline, .. }
                    if headline == "at least 3 open issues"
            ));

            // Not even every decision was read: "1 waiting" is "at least 1".
            long.issues.items[0].labels = vec!["needs-decision".into()];
            long.decisions_cut = true;
            let project = Project::from_read(long.clone(), DECISION_LABEL);
            assert_eq!(
                line(tx, &project),
                "at least 3 open issues, at least 1 waiting for you, read in part"
            );
            let view = ProjectsView {
                projects: vec![entry(long)],
            };
            assert_eq!(
                titles(&projects_blocks(tx, &view))[0],
                "hero: At least 1 item is waiting for you; not everything was read"
            );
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

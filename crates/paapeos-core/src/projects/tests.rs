use super::*;

fn issue(number: u64, labels: &[&str]) -> Issue {
    Issue {
        number,
        title: format!("Issue {number}"),
        url: None,
        state: ItemState::Open,
        labels: labels.iter().map(|label| label.to_string()).collect(),
        milestone: None,
    }
}

fn pull(number: u64, branch: &str, closes: &[u64], checks: Checks) -> Pull {
    Pull {
        number,
        title: format!("Pull {number}"),
        url: None,
        branch: branch.into(),
        draft: false,
        closes: closes.to_vec(),
        checks,
    }
}

fn milestone(title: &str, state: ItemState, due: Option<&str>) -> Milestone {
    Milestone {
        title: title.into(),
        url: None,
        state,
        open: None,
        done: Some(3),
        due: due.map(str::to_string),
    }
}

fn read() -> ProjectRead {
    ProjectRead {
        repository: "example/site".into(),
        issues: Listed::whole(vec![
            issue(1, &[]),
            issue(2, &["Needs-Decision"]),
            issue(3, &[]),
            issue(4, &[]),
        ]),
        pulls: Listed::whole(vec![pull(10, "topic", &[3], Checks::Failing)]),
        branches: Listed::whole(vec![
            "4-issue-page".into(),
            "topic".into(),
            // Numbers that are issues' numbers by chance.
            "release/1-0".into(),
            "1-roadmap".into(),
        ]),
        ..ProjectRead::default()
    }
}

#[test]
fn an_issue_is_in_progress_only_with_a_pull_request_or_a_branch() {
    let project = Project::from_read(read(), DECISION_LABEL);
    let stage = |number| {
        project
            .tasks
            .iter()
            .find(|task| task.issue.number == number)
            .map(|task| (task.stage, task.work.clone()))
            .unwrap()
    };
    assert_eq!(stage(1), (Stage::Todo, None));
    assert_eq!(
        stage(3),
        (
            Stage::InProgress,
            Some(Work::Pull {
                number: 10,
                url: None,
                checks: Checks::Failing
            })
        )
    );
    assert_eq!(
        stage(4),
        (
            Stage::InProgress,
            Some(Work::Branch {
                name: "4-issue-page".into()
            })
        )
    );
    // What waits for the owner comes first, whatever its number.
    assert_eq!(project.tasks[0].issue.number, 2);
    assert!(project.tasks[0].waiting);
    let summary = project.summary();
    assert_eq!(
        (
            summary.waiting,
            summary.in_progress,
            summary.todo,
            summary.failing
        ),
        (1, 2, 2, 1)
    );
    assert!(project.partial.is_empty());
}

#[test]
fn what_was_not_read_is_not_known_and_never_done() {
    let mut cut = read();
    cut.branches.complete = false;
    cut.issues.items.push(Issue {
        state: ItemState::Unknown,
        ..issue(5, &[])
    });
    let project = Project::from_read(cut, DECISION_LABEL);
    let stage = |number| {
        project
            .tasks
            .iter()
            .find(|task| task.issue.number == number)
            .unwrap()
            .stage
    };
    // No link found, but not every branch was read.
    assert_eq!(stage(1), Stage::Unknown);
    // A link that was found is still a link.
    assert_eq!(stage(3), Stage::InProgress);
    // A state the adapter does not recognise.
    assert_eq!(stage(5), Stage::Unknown);
    assert!(project.at(Stage::Done).next().is_none());
    assert_eq!(project.partial, ["branches"]);
    assert_eq!(project.summary().todo, 0);
}

#[test]
fn a_milestone_counts_the_issues_the_lists_show() {
    let mut read = read();
    read.milestones = Listed::whole(vec![
        milestone("0.12", ItemState::Open, None),
        Milestone {
            done: None,
            ..milestone("1.0", ItemState::Open, None)
        },
    ]);
    for (at, issue) in read.issues.items.iter_mut().enumerate() {
        issue.milestone = Some(if at < 3 { "0.12" } else { "1.0" }.to_string());
    }
    // Whatever a host's own counters say, open is what the list holds.
    let project = Project::from_read(read.clone(), DECISION_LABEL);
    assert_eq!(project.roadmap[0].open, Some(3));
    assert_eq!(
        project.roadmap[0].progress(),
        Some(Progress { done: 3, total: 6 })
    );
    assert_eq!(
        project.at(Stage::Todo).count() + project.at(Stage::InProgress).count(),
        4
    );
    // Done issues that were not read: no progress, not "nothing done".
    assert_eq!(project.roadmap[1].open, Some(1));
    assert_eq!(project.roadmap[1].progress(), None);
    // A list of open issues that was cut: how many are open is not known.
    read.issues.complete = false;
    let project = Project::from_read(read, DECISION_LABEL);
    assert_eq!(project.roadmap[0].open, None);
    assert_eq!(project.roadmap[0].progress(), None);
    assert_eq!(project.summary().progress, None);
}

#[test]
fn checks_pass_only_when_every_one_was_read_and_passed() {
    use CheckResult::{Failed, Passed, Pending, Unknown};
    assert_eq!(Checks::of([Passed, Pending], true), Checks::Running);
    assert_eq!(Checks::of([Passed, Unknown], true), Checks::Unknown);
    assert_eq!(Checks::of([Pending, Failed], true), Checks::Failing);
    assert_eq!(Checks::of([Passed], true), Checks::Passing);
    assert_eq!(Checks::of([], false), Checks::Unknown);
    assert_eq!(Checks::Passing.and(Checks::None), Checks::Passing);
    assert_eq!(Checks::Passing.and(Checks::Unknown), Checks::Unknown);
    assert_eq!(Checks::Unknown.and(Checks::Failing), Checks::Failing);
    assert_eq!(Checks::None.and(Checks::None), Checks::None);
    assert_eq!(Checks::Running.and(Checks::Passing), Checks::Running);
    // A word a newer server sends is not known, not passing.
    let read: Checks = serde_json::from_str("\"flaky\"").unwrap();
    assert_eq!(read, Checks::Unknown);
    let state: ItemState = serde_json::from_str("\"merged\"").unwrap();
    assert_eq!(state, ItemState::Unknown);
}

#[test]
fn the_roadmap_leads_with_the_open_milestone_due_first() {
    let mut read = read();
    read.milestones = Listed::whole(vec![
        milestone("0.9", ItemState::Closed, None),
        milestone("1.0", ItemState::Open, None),
        milestone("0.12", ItemState::Open, None),
        milestone("0.11", ItemState::Closed, None),
        milestone("Someday", ItemState::Open, Some("2027-03-01T00:00:00Z")),
    ]);
    // One issue still open in Someday: what is done is not everything.
    read.issues.items[0].milestone = Some("Someday".into());
    let project = Project::from_read(read, DECISION_LABEL);
    let titles: Vec<&str> = project.roadmap.iter().map(|m| m.title.as_str()).collect();
    assert_eq!(titles, ["Someday", "0.12", "1.0", "0.11", "0.9"]);
    assert_eq!(project.current().unwrap().title, "Someday");
    assert_eq!(project.summary().milestone.as_deref(), Some("Someday"));
    // 0.12 has all three of its done issues and no open one left.
    assert!(project.roadmap[1].complete());
}

#[test]
fn a_complete_milestone_is_not_current_even_when_the_host_keeps_it_open() {
    let mut read = read();
    read.milestones = Listed::whole(vec![
        milestone("0.13", ItemState::Open, None),
        Milestone {
            done: Some(1),
            ..milestone("0.14", ItemState::Open, None)
        },
    ]);
    read.issues.items[0].milestone = Some("0.14".into());
    read.releases = Listed::whole(vec![Release {
        tag: "v0.14.0".into(),
        name: None,
        url: None,
        published: None,
        prerelease: false,
    }]);
    let project = Project::from_read(read.clone(), DECISION_LABEL);
    assert!(project.roadmap[0].complete());
    assert!(!project.roadmap[1].complete());
    assert_eq!(project.current().unwrap().title, "0.14");
    assert_eq!(project.summary().milestone.as_deref(), Some("0.14"));
    assert_eq!(
        project.latest_release().map(|release| release.tag.as_str()),
        Some("v0.14.0")
    );
    // With every open milestone complete, none is current.
    read.issues.items[0].milestone = None;
    let project = Project::from_read(read.clone(), DECISION_LABEL);
    assert!(project.roadmap.iter().all(Milestone::complete));
    assert!(project.current().is_none());
    assert_eq!(project.summary().milestone, None);
    // A closed milestone with all its issues done is complete too; one
    // without its counts is not.
    let closed = Milestone {
        state: ItemState::Closed,
        ..project.roadmap[0].clone()
    };
    assert!(closed.complete());
    assert!(!Milestone {
        done: None,
        ..closed
    }
    .complete());
}

#[test]
fn the_decision_label_is_configuration() {
    let project = Project::from_read(read(), "for-the-owner");
    assert_eq!(project.waiting().count(), 0);
    let mut labelled = read();
    labelled.issues.items[0].labels = vec!["For-The-Owner".into()];
    let project = Project::from_read(labelled, " for-the-owner ");
    assert_eq!(project.waiting().count(), 1);
    // Case is not only A to Z: a label in the owner's language matches
    // however the repository capitalises it.
    let mut accented = read();
    accented.issues.items[0].labels = vec!["DECISÃO".into()];
    assert_eq!(Project::from_read(accented, "decisão").waiting().count(), 1);
    assert!(same_label(" Für-Mich ", "FÜR-MICH") && !same_label("decisao", "decisão"));
    // No label is no decision, not every issue.
    assert_eq!(Project::from_read(read(), "").waiting().count(), 0);
}

#[test]
fn closing_words_and_branch_names_are_read_strictly() {
    assert_eq!(
        closing_references("Resolved #5\nFIXES:\t#6, fixes #5, close #0007"),
        vec![5, 6, 7]
    );
    assert!(closing_references("fixes #12abc, fix # 3, fixes#").is_empty());
    assert!(closing_references("café closes").is_empty());
    assert!(branch_names_issue("GH-7-thing", 7, ""));
    assert!(branch_names_issue("user/issues_7", 7, ""));
    assert!(branch_names_issue("issue/7-anything", 7, ""));
    assert!(branch_names_issue(
        "7-Search-Page",
        7,
        "search page, at last"
    ));
    assert!(!branch_names_issue("v7", 7, "v7"));
    assert!(!branch_names_issue("fix-7", 7, "fix"));
    // A number alone, a version, a year: not a branch made for an issue.
    assert!(!branch_names_issue("7", 7, "Search page"));
    assert!(!branch_names_issue("release/7-0", 7, "Search page"));
    assert!(!branch_names_issue("7-roadmap", 7, "Search page"));
    assert!(!branch_names_issue("2026-roadmap", 2026, "Search page"));
    assert!(!branch_names_issue("7-12-search", 7, "Search page"));
}

#[test]
fn a_view_counts_what_waits_over_the_projects_that_answered() {
    let view = ProjectsView {
        projects: vec![
            ProjectEntry {
                id: "hub/example/site".into(),
                host: "Hub".into(),
                repository: "example/site".into(),
                decision_label: DECISION_LABEL.into(),
                project: Section::Ready(Project::from_read(read(), DECISION_LABEL)),
            },
            ProjectEntry {
                id: "hub/example/other".into(),
                host: "Hub".into(),
                repository: "example/other".into(),
                decision_label: DECISION_LABEL.into(),
                project: Section::Failed(crate::section::Failure::new(
                    crate::section::FailureKind::Timeout,
                    "timed out",
                )),
            },
        ],
    };
    assert_eq!(view.waiting(), 1);
    let json = serde_json::to_value(&view).unwrap();
    let back: ProjectsView = serde_json::from_value(json).unwrap();
    assert_eq!(back, view);
}

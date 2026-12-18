//! Projects on GitHub, through its REST API (version `2022-11-28`,
//! `docs.github.com/en/rest`). A public repository is read with no token;
//! a token, when the service has a `token_file`, is sent as
//! `Authorization: Bearer` and needs read access only (fine-grained:
//! Metadata, Issues, Pull requests, Contents, Commit statuses and Checks,
//! all read-only).
//!
//! For one repository `owner/name`, under `/repos/owner/name`:
//!
//! - `GET /milestones?state=open&sort=due_on&direction=asc`: `title`,
//!   `html_url`, `state`, `due_on`, `number` (its own `open_issues` and
//!   `closed_issues` count pull requests and issues closed as not planned,
//!   and are not used);
//! - for the current milestone, and with a token the next two,
//!   `GET /issues?milestone=<number>&state=closed`: what is done is the
//!   issues whose `state_reason` is not `not_planned` or `duplicate`;
//! - `GET /issues?state=open`: issues and pull requests together; an entry
//!   with a `pull_request` key is a pull request and is left out. When the
//!   page limit cuts the list, `GET /issues?state=open&labels=<label>`
//!   adds the ones waiting for a decision;
//! - `GET /pulls?state=open&sort=updated&direction=desc`: `number`,
//!   `title`, `html_url`, `draft`, `body`, `head.ref`, `head.sha`;
//! - `GET /branches`: `name`;
//! - `GET /releases`: `tag_name`, `name`, `html_url`, `published_at`,
//!   `prerelease`, `draft` (drafts are left out);
//! - for the most recently updated pull requests,
//!   `GET /commits/<sha>/check-runs` (`total_count`, and each run's
//!   `status` and `conclusion`) and `GET /commits/<sha>/status`
//!   (`total_count`, and each status's `state`).
//!
//! Without a token GitHub allows 60 requests an hour for one address, and
//! a `304` counts. A reading then costs ten requests when each list fits
//! one page (the repository itself is not asked for: its page is derived
//! from the API's address), only the two newest pull requests have their
//! checks read, and a reading is kept for twelve minutes per repository of
//! the service, twenty at least: about fifty requests an hour however many
//! repositories are named. `ETag` is still sent, since with a token a
//! `304` is free.

use super::fetch::{Auth, Fetch, Shape};
use super::shapes;
use super::{
    address, anonymous, is_commit, link, newest, pages, text, Chosen, Host, Paging, Projects,
    DECISION_PAGES,
};
use async_trait::async_trait;
use futures::future::join_all;
use paapeos_core::ports::{ProviderError, ProviderResult};
use paapeos_core::projects::{
    closing_references, CheckResult, Checks, Issue, ItemState, Listed, Milestone, ProjectRead,
    ProjectSource, Pull, Release,
};
use reqwest::Client;
use serde_json::Value;
use std::path::PathBuf;
use std::sync::Arc;
use std::time::Duration;

const PROVIDER: &str = "github";
/// Where GitHub's API answers, unless the service names another address
/// (GitHub Enterprise Server: `https://<host>/api/v3`).
pub const DEFAULT_URL: &str = "https://api.github.com";
const PAGING: Paging = Paging {
    size_key: "per_page",
    size: 100,
    link_only: true,
};
/// Most pages of milestones (200).
const MILESTONE_PAGES: usize = 2;
/// Most pages of open issues and pull requests together (300).
const ISSUE_PAGES: usize = 3;
/// Most pages of open pull requests (100).
const PULL_PAGES: usize = 1;
/// Most pages of branches (300).
const BRANCH_PAGES: usize = 3;
/// The newest releases shown.
const RELEASES: usize = 5;
/// Most pages of one milestone's closed issues (200).
const DONE_PAGES: usize = 2;
/// Milestones whose done issues are counted, with and without a token.
const COUNTED: (usize, usize) = (3, 1);
/// Pull requests whose checks are read, with and without a token.
const CHECKED: (usize, usize) = (10, 2);
/// The requests of one reading without a token, when each list fits one
/// page: five lists, the current milestone's closed issues, and two kinds
/// of checks for two pull requests.
pub(crate) const ANONYMOUS_READING: u64 = 5 + 1 + 2 * CHECKED.1 as u64;
/// The requests an hour the readings without a token are kept under, of
/// the sixty GitHub allows an address: the rest is for lists longer than
/// a page and for tries after a failure.
const ANONYMOUS_AN_HOUR: u64 = 50;

/// GitHub's API at one address.
pub(crate) struct GitHub {
    url: String,
}

/// The projects of the repositories `chosen` names, on the GitHub at `url`
/// ([`DEFAULT_URL`] when `None`), shown as `name` ("GitHub" when `None`).
pub fn projects(
    client: Client,
    url: Option<&str>,
    name: Option<&str>,
    chosen: Chosen,
    token_file: Option<PathBuf>,
) -> Arc<dyn ProjectSource> {
    Arc::new(build(client, url, name, chosen, token_file))
}

pub(crate) fn build(
    client: Client,
    url: Option<&str>,
    name: Option<&str>,
    chosen: Chosen,
    token_file: Option<PathBuf>,
) -> Projects<GitHub> {
    let url = crate::http::base(url.unwrap_or(DEFAULT_URL));
    let fetch = Fetch::new(
        client,
        PROVIDER,
        vec![
            ("accept", "application/vnd.github+json"),
            ("x-github-api-version", "2022-11-28"),
        ],
        &url,
        anonymous(&chosen, token_file.as_ref()),
    );
    Projects::new(
        GitHub { url },
        fetch,
        name.unwrap_or("GitHub").to_string(),
        chosen,
        token_file,
    )
}

fn state(value: &Value) -> ItemState {
    match value.get("state").and_then(Value::as_str) {
        Some("open") => ItemState::Open,
        Some("closed") => ItemState::Closed,
        _ => ItemState::Unknown,
    }
}

/// Reads the items of `GET /milestones`: each milestone, and the number
/// its issues are asked for by. One without a title is skipped.
///
/// The milestone's own `open_issues` and `closed_issues` are not read:
/// they count pull requests too, and an issue closed as "not planned"
/// among the closed. What is done is counted from the issues
/// ([`parse_done`]).
#[must_use]
pub fn parse_milestones(items: &[Value]) -> Vec<(Milestone, Option<u64>)> {
    items
        .iter()
        .filter_map(|item| {
            let milestone = Milestone {
                title: text(item, "title")?,
                url: link(item, "html_url"),
                state: state(item),
                open: None,
                done: None,
                due: text(item, "due_on"),
            };
            Some((milestone, item.get("number").and_then(Value::as_u64)))
        })
        .collect()
}

/// Counts what is done among the items of
/// `GET /issues?milestone=<number>&state=closed`: the issues (an entry
/// with a `pull_request` key is a pull request) whose `state_reason` is
/// not `not_planned` or `duplicate`.
#[must_use]
pub fn parse_done(items: &[Value]) -> u64 {
    items
        .iter()
        .filter(|item| item.get("pull_request").is_none_or(Value::is_null))
        .filter(|item| {
            !matches!(
                item.get("state_reason").and_then(Value::as_str),
                Some("not_planned" | "duplicate")
            )
        })
        .count() as u64
}

/// Reads the items of `GET /issues`: the issues, without the pull
/// requests the same list carries.
#[must_use]
pub fn parse_issues(items: &[Value]) -> Vec<Issue> {
    items
        .iter()
        .filter(|item| item.get("pull_request").is_none_or(Value::is_null))
        .filter_map(|item| {
            Some(Issue {
                number: item.get("number")?.as_u64()?,
                title: text(item, "title")?,
                url: link(item, "html_url"),
                state: state(item),
                labels: item
                    .get("labels")
                    .and_then(Value::as_array)
                    .map(|labels| {
                        labels
                            .iter()
                            // A label is an object with a name, or, from
                            // older answers, the name itself.
                            .filter_map(|label| {
                                text(label, "name").or_else(|| label.as_str().map(str::to_string))
                            })
                            .collect()
                    })
                    .unwrap_or_default(),
                milestone: item.get("milestone").and_then(|m| text(m, "title")),
            })
        })
        .collect()
}

/// Reads the items of `GET /pulls`: each pull request and the commit at
/// the head of its branch. Its checks are not known yet.
#[must_use]
pub fn parse_pulls(items: &[Value]) -> Vec<(Pull, Option<String>)> {
    items
        .iter()
        .filter_map(|item| {
            let head = item.get("head")?;
            let pull = Pull {
                number: item.get("number")?.as_u64()?,
                title: text(item, "title")?,
                url: link(item, "html_url"),
                branch: text(head, "ref").unwrap_or_default(),
                draft: item.get("draft").and_then(Value::as_bool).unwrap_or(false),
                closes: closing_references(
                    item.get("body").and_then(Value::as_str).unwrap_or_default(),
                ),
                checks: Checks::Unknown,
            };
            Some((pull, text(head, "sha").filter(|sha| is_commit(sha))))
        })
        .collect()
}

/// Reads the items of `GET /branches`: their names.
#[must_use]
pub fn parse_branches(items: &[Value]) -> Vec<String> {
    items.iter().filter_map(|item| text(item, "name")).collect()
}

/// Reads the items of `GET /releases`: the published ones.
#[must_use]
pub fn parse_releases(items: &[Value]) -> Vec<Release> {
    items
        .iter()
        .filter(|item| item.get("draft").and_then(Value::as_bool) != Some(true))
        .filter_map(|item| {
            let tag = text(item, "tag_name")?;
            Some(Release {
                name: text(item, "name").filter(|name| *name != tag),
                tag,
                url: link(item, "html_url"),
                published: text(item, "published_at"),
                prerelease: item
                    .get("prerelease")
                    .and_then(Value::as_bool)
                    .unwrap_or(false),
            })
        })
        .take(RELEASES)
        .collect()
}

/// Reads `GET /commits/<sha>/check-runs`.
///
/// # Errors
///
/// [`ProviderError::Invalid`] when the body has no `check_runs` list.
pub fn parse_check_runs(body: &Value) -> ProviderResult<Checks> {
    let runs = body
        .get("check_runs")
        .and_then(Value::as_array)
        .ok_or_else(|| {
            ProviderError::Invalid(format!(
                "{PROVIDER}: unexpected response, no check run list"
            ))
        })?;
    let total = body.get("total_count").and_then(Value::as_u64);
    let results = runs.iter().map(|run| {
        let conclusion = run.get("conclusion").and_then(Value::as_str);
        match run.get("status").and_then(Value::as_str) {
            Some("completed") => match conclusion {
                Some("success" | "neutral" | "skipped") => CheckResult::Passed,
                Some(
                    "failure" | "cancelled" | "timed_out" | "action_required" | "startup_failure",
                ) => CheckResult::Failed,
                _ => CheckResult::Unknown,
            },
            Some("queued" | "in_progress" | "waiting" | "requested" | "pending") => {
                CheckResult::Pending
            }
            _ => CheckResult::Unknown,
        }
    });
    Ok(Checks::of(
        results,
        total.is_some_and(|total| runs.len() as u64 >= total),
    ))
}

/// Reads a combined commit status, `GET /commits/<sha>/status`, as GitHub,
/// Forgejo and Gitea answer it: `total_count` and each status's `state`.
/// `provider` names the host in an error.
///
/// # Errors
///
/// [`ProviderError::Invalid`] when the body has no `statuses` list.
pub fn parse_combined_status(body: &Value, provider: &str) -> ProviderResult<Checks> {
    // A host with no status for the commit may answer `null` for the list.
    let none: Vec<Value> = Vec::new();
    let statuses = match body.get("statuses") {
        Some(Value::Array(statuses)) => statuses,
        Some(Value::Null) => &none,
        _ => {
            return Err(ProviderError::Invalid(format!(
                "{provider}: unexpected response, no status list"
            )))
        }
    };
    let total = body.get("total_count").and_then(Value::as_u64);
    let results = statuses.iter().map(|status| {
        match status
            .get("state")
            .or_else(|| status.get("status"))
            .and_then(Value::as_str)
        {
            Some("success" | "skipped") => CheckResult::Passed,
            Some("failure" | "error") => CheckResult::Failed,
            Some("pending") => CheckResult::Pending,
            _ => CheckResult::Unknown,
        }
    });
    Ok(Checks::of(
        results,
        total.is_some_and(|total| statuses.len() as u64 >= total),
    ))
}

impl GitHub {
    /// The repository's page for people, from the API's address: asking
    /// the host for it would cost a request of every reading. `None` for
    /// an address that is neither GitHub's nor a GitHub Enterprise
    /// Server's (`https://<host>/api/v3`).
    pub(crate) fn page_of(&self, repository: &str) -> Option<String> {
        if self.url == DEFAULT_URL {
            return Some(format!("https://github.com/{repository}"));
        }
        let site = self.url.strip_suffix("/api/v3")?;
        site.starts_with("https://")
            .then(|| format!("{site}/{repository}"))
    }

    async fn checks(&self, fetch: &Fetch, auth: &Auth, repository: &str, sha: &str) -> Checks {
        let ask = |path: &str, shape: Shape| {
            let url = address(
                PROVIDER,
                &self.url,
                &format!("/repos/{repository}/commits/{sha}/{path}"),
            );
            async move {
                let mut url = url?;
                url.query_pairs_mut().append_pair("per_page", "100");
                fetch.get(url, auth, shape).await
            }
        };
        let (runs, status) = futures::join!(
            ask("check-runs", Shape::One(shapes::check_runs)),
            ask("status", Shape::One(shapes::statuses))
        );
        // What could not be read is not known; it is never "no checks".
        let runs = runs
            .and_then(|page| parse_check_runs(&page.body))
            .unwrap_or(Checks::Unknown);
        let status = status
            .and_then(|page| parse_combined_status(&page.body, PROVIDER))
            .unwrap_or(Checks::Unknown);
        runs.and(status)
    }
}

#[async_trait]
impl Host for GitHub {
    fn provider(&self) -> &'static str {
        PROVIDER
    }

    fn auth(&self, token: String) -> Auth {
        Auth::Bearer(token)
    }

    fn fresh(&self, with_token: bool, repositories: usize) -> Duration {
        if with_token {
            return Duration::from_secs(2 * 60);
        }
        // Without a token every repository of the service shares sixty
        // requests an hour, and a reading costs ANONYMOUS_READING of them
        // when each list fits one page. The more repositories, the longer
        // each reading is kept: about fifty requests an hour in all.
        let minutes = (ANONYMOUS_READING * repositories as u64 * 60)
            .div_ceil(ANONYMOUS_AN_HOUR)
            .max(20);
        Duration::from_secs(minutes * 60)
    }

    fn retry(&self, with_token: bool) -> Duration {
        // Without a token every try is paid from sixty requests an hour.
        Duration::from_secs(if with_token { 60 } else { 10 * 60 })
    }

    async fn read(
        &self,
        fetch: &Fetch,
        auth: &Auth,
        repository: &str,
        decision_label: &str,
    ) -> ProviderResult<ProjectRead> {
        let at = |path: &str, query: &[(&str, &str)]| -> ProviderResult<reqwest::Url> {
            let mut url = address(PROVIDER, &self.url, &format!("/repos/{repository}{path}"))?;
            if !query.is_empty() {
                url.query_pairs_mut().extend_pairs(query);
            }
            Ok(url)
        };
        let list = |url: ProviderResult<reqwest::Url>,
                    max: usize,
                    what: &'static str,
                    item: fn(&mut Value)| async move {
            // Without a token every request is one of sixty an hour.
            let thrifty = matches!(auth, Auth::Anonymous);
            pages(
                fetch, auth, PROVIDER, &url?, PAGING, max, what, item, thrifty,
            )
            .await
        };
        let releases = async {
            newest(
                fetch,
                auth,
                PROVIDER,
                &at("/releases", &[])?,
                "per_page",
                RELEASES * 2,
                "release",
                shapes::release,
            )
            .await
        };
        // Joined, not raced: when one list fails the others still end, so no
        // request is left running on the host beyond its turn.
        let (milestones, issues, pulls, branches, releases) = futures::join!(
            list(
                // Only the open ones, the ones due first at the head: the
                // page limit then cuts the far future, never the current
                // milestone.
                at(
                    "/milestones",
                    &[("state", "open"), ("sort", "due_on"), ("direction", "asc")]
                ),
                MILESTONE_PAGES,
                "milestone",
                shapes::milestone
            ),
            list(
                at("/issues", &[("state", "open")]),
                ISSUE_PAGES,
                "issue",
                shapes::issue
            ),
            list(
                at(
                    "/pulls",
                    &[
                        ("state", "open"),
                        ("sort", "updated"),
                        ("direction", "desc")
                    ]
                ),
                PULL_PAGES,
                "pull request",
                shapes::pull
            ),
            list(at("/branches", &[]), BRANCH_PAGES, "branch", shapes::branch),
            releases,
        );
        let (milestones, issues, pulls, branches, releases) =
            (milestones?, issues?, pulls?, branches?, releases?);
        let mut found = parse_issues(&issues.items);
        let mut decisions_cut = false;
        if !issues.complete {
            // A long backlog must not hide what waits for a decision.
            // GitHub compares a label's name without regard to case.
            let labelled = list(
                at("/issues", &[("state", "open"), ("labels", decision_label)]),
                DECISION_PAGES,
                "issue",
                shapes::issue,
            )
            .await?;
            decisions_cut = !labelled.complete;
            for issue in parse_issues(&labelled.items) {
                if !found.iter().any(|known| known.number == issue.number) {
                    found.push(issue);
                }
            }
        }
        let checked = if matches!(auth, Auth::Anonymous) {
            CHECKED.1
        } else {
            CHECKED.0
        };
        let read_pulls = parse_pulls(&pulls.items);
        let checks = join_all(read_pulls.iter().take(checked).map(|(_, sha)| async move {
            match sha {
                Some(sha) => self.checks(fetch, auth, repository, sha).await,
                None => Checks::Unknown,
            }
        }))
        .await;
        let pull_items = read_pulls
            .into_iter()
            .enumerate()
            .map(|(at, (pull, _))| Pull {
                checks: checks.get(at).copied().unwrap_or(Checks::Unknown),
                ..pull
            })
            .collect();
        // What is done is read for the milestones the first screens show:
        // the current one, and with a token the next ones.
        let mut milestone_items = parse_milestones(&milestones.items);
        milestone_items.sort_by(|a, b| paapeos_core::projects::roadmap_order(&a.0, &b.0));
        let counted = if matches!(auth, Auth::Anonymous) {
            COUNTED.1
        } else {
            COUNTED.0
        };
        let done = join_all(milestone_items.iter().take(counted).map(|(_, number)| {
            let number = number.map(|number| number.to_string());
            async move {
                let number = number?;
                let closed = list(
                    at("/issues", &[("milestone", &number), ("state", "closed")]),
                    DONE_PAGES,
                    "issue",
                    shapes::issue,
                )
                .await
                .ok()?;
                // A list that was cut is not a count.
                closed.complete.then(|| parse_done(&closed.items))
            }
        }))
        .await;
        let milestone_items = milestone_items
            .into_iter()
            .enumerate()
            .map(|(at, (milestone, _))| Milestone {
                done: done.get(at).copied().flatten(),
                ..milestone
            })
            .collect();
        Ok(ProjectRead {
            repository: repository.to_string(),
            url: self.page_of(repository),
            milestones: Listed {
                items: milestone_items,
                complete: milestones.complete,
            },
            issues: Listed {
                items: found,
                complete: issues.complete,
            },
            decisions_cut,
            pulls: Listed {
                items: pull_items,
                complete: pulls.complete,
            },
            branches: Listed {
                items: parse_branches(&branches.items),
                complete: branches.complete,
            },
            // Releases too long to read are left out, and said.
            releases: match &releases {
                Some(releases) => Listed::whole(parse_releases(releases)),
                None => Listed::cut(Vec::new()),
            },
            read_at: 0,
            stale: None,
        })
    }
}

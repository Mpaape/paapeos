//! Projects on a Forgejo or Gitea server, through its REST API
//! (`/api/v1`, the reference each server serves at `/api/swagger`). A
//! token, when the service has a `token_file`, is sent as
//! `Authorization: token` and needs read access to repositories and
//! issues only.
//!
//! For one repository `owner/name`, under `/api/v1/repos/owner/name`:
//!
//! - `GET` the repository itself: `html_url`, `description`,
//!   `default_branch`;
//! - `GET /milestones?state=open`: `id`, `title`, `state`, `open_issues`,
//!   `closed_issues`, `due_on`;
//! - `GET /issues?state=open&type=issues`: `number`, `title`, `html_url`,
//!   `state`, `labels[].name`, `milestone.title`. When the page limit cuts
//!   the list, the same with `labels=<label>` adds the ones waiting for a
//!   decision;
//! - `GET /pulls?state=open&sort=recentupdate`: `number`, `title`,
//!   `html_url`, `draft`, `body`, `head.ref`, `head.sha`;
//! - `GET /branches`: `name`;
//! - `GET /releases`: `tag_name`, `name`, `html_url`, `published_at`,
//!   `prerelease`, `draft` (drafts are left out);
//! - for the most recently updated pull requests,
//!   `GET /commits/<sha>/status`: `total_count`, and each status's
//!   `status` (`success`, `failure`, `error`, `pending`, `warning`; a
//!   `warning` is read as not known).
//!
//! Lists are paged with `limit` and `page`; `X-Total-Count` says how long
//! a list is.

use super::fetch::{Auth, Fetch};
use super::github::{
    parse_branches, parse_combined_status, parse_issues, parse_pulls, parse_releases,
};
use super::{address, link, pages, text, Chosen, Host, Paging, Projects};
use async_trait::async_trait;
use futures::future::join_all;
use paapeos_core::ports::{ProviderError, ProviderResult};
use paapeos_core::projects::{
    Checks, ItemState, Listed, Milestone, ProjectRead, ProjectSource, Pull,
};
use reqwest::Client;
use serde_json::Value;
use std::path::PathBuf;
use std::sync::Arc;
use std::time::Duration;

const PROVIDER: &str = "code host";
const PAGING: Paging = Paging {
    size_key: "limit",
    size: 50,
    link_only: false,
};
/// Most pages of milestones (200).
const MILESTONE_PAGES: usize = 4;
/// Most pages of open issues (300).
const ISSUE_PAGES: usize = 6;
/// Most pages of open pull requests (100).
const PULL_PAGES: usize = 2;
/// Most pages of branches (300).
const BRANCH_PAGES: usize = 6;
/// Pull requests whose checks are read.
const CHECKED: usize = 10;

/// A Forgejo or Gitea server.
pub(crate) struct Forgejo {
    url: String,
}

/// The projects of the repositories `chosen` names, on the server at
/// `url`, shown as `name` ("Forgejo" when `None`).
pub fn projects(
    client: Client,
    url: &str,
    name: Option<&str>,
    chosen: Chosen,
    token_file: Option<PathBuf>,
) -> Arc<dyn ProjectSource> {
    Arc::new(build(client, url, name, chosen, token_file))
}

pub(crate) fn build(
    client: Client,
    url: &str,
    name: Option<&str>,
    chosen: Chosen,
    token_file: Option<PathBuf>,
) -> Projects<Forgejo> {
    Projects::new(
        Forgejo {
            url: crate::http::base(url),
        },
        Fetch::new(client, PROVIDER, Vec::new()),
        name.unwrap_or("Forgejo").to_string(),
        chosen,
        token_file,
    )
}

/// Reads the items of `GET /milestones`. A milestone has no address of
/// its own in the answer: it is `<repository>/milestone/<id>`.
#[must_use]
pub fn parse_milestones(items: &[Value], repository_url: Option<&str>) -> Vec<Milestone> {
    items
        .iter()
        .filter_map(|item| {
            let id = item.get("id").and_then(Value::as_u64);
            Some(Milestone {
                title: text(item, "title")?,
                url: repository_url
                    .zip(id)
                    .map(|(url, id)| format!("{}/milestone/{id}", url.trim_end_matches('/'))),
                state: match item.get("state").and_then(Value::as_str) {
                    Some("open") => ItemState::Open,
                    Some("closed") => ItemState::Closed,
                    _ => ItemState::Unknown,
                },
                open: item.get("open_issues").and_then(Value::as_u64),
                closed: item.get("closed_issues").and_then(Value::as_u64),
                due: text(item, "due_on"),
            })
        })
        .collect()
}

#[async_trait]
impl Host for Forgejo {
    fn provider(&self) -> &'static str {
        PROVIDER
    }

    fn auth(&self, token: String) -> Auth {
        Auth::Token(token)
    }

    fn fresh(&self, _with_token: bool) -> Duration {
        Duration::from_secs(2 * 60)
    }

    async fn read(
        &self,
        fetch: &Fetch,
        auth: &Auth,
        repository: &str,
        decision_label: &str,
    ) -> ProviderResult<ProjectRead> {
        let at = |path: &str, query: &[(&str, &str)]| -> ProviderResult<reqwest::Url> {
            let mut url = address(
                PROVIDER,
                &self.url,
                &format!("/api/v1/repos/{repository}{path}"),
            )?;
            if !query.is_empty() {
                url.query_pairs_mut().extend_pairs(query);
            }
            Ok(url)
        };
        let list = |url: ProviderResult<reqwest::Url>, max: usize, what: &'static str| async move {
            pages(fetch, auth, PROVIDER, &url?, PAGING, max, what).await
        };
        let repo = async { fetch.get(at("", &[])?, auth).await };
        let releases = async { fetch.get(at("/releases", &[("limit", "10")])?, auth).await };
        let open_issues = [("state", "open"), ("type", "issues")];
        let (repo, milestones, issues, pulls, branches, releases) = futures::try_join!(
            repo,
            list(
                at("/milestones", &[("state", "open")]),
                MILESTONE_PAGES,
                "milestone"
            ),
            list(at("/issues", &open_issues), ISSUE_PAGES, "issue"),
            list(
                at("/pulls", &[("state", "open"), ("sort", "recentupdate")]),
                PULL_PAGES,
                "pull request"
            ),
            list(at("/branches", &[]), BRANCH_PAGES, "branch"),
            releases,
        )?;
        let mut found = parse_issues(&issues.items);
        if !issues.complete {
            // A long backlog must not hide what waits for a decision.
            let labelled = list(
                at(
                    "/issues",
                    &[
                        ("state", "open"),
                        ("type", "issues"),
                        ("labels", decision_label),
                    ],
                ),
                1,
                "issue",
            )
            .await?;
            for issue in parse_issues(&labelled.items) {
                if !found.iter().any(|known| known.number == issue.number) {
                    found.push(issue);
                }
            }
        }
        let read_pulls = parse_pulls(&pulls.items);
        let checks = join_all(read_pulls.iter().take(CHECKED).map(|(_, sha)| {
            let url = sha
                .as_deref()
                .map(|sha| at(&format!("/commits/{sha}/status"), &[]));
            async move {
                // What could not be read is not known; never "no checks".
                match url {
                    Some(Ok(url)) => fetch
                        .get(url, auth)
                        .await
                        .and_then(|page| parse_combined_status(&page.body, PROVIDER))
                        .unwrap_or(Checks::Unknown),
                    _ => Checks::Unknown,
                }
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
        let default = text(&repo.body, "default_branch");
        let url = link(&repo.body, "html_url");
        let releases = releases.body.as_array().ok_or_else(|| {
            ProviderError::Invalid(format!("{PROVIDER}: unexpected response, no release list"))
        })?;
        Ok(ProjectRead {
            repository: repository.to_string(),
            description: text(&repo.body, "description").unwrap_or_default(),
            milestones: Listed {
                items: parse_milestones(&milestones.items, url.as_deref()),
                complete: milestones.complete,
            },
            url,
            issues: Listed {
                items: found,
                complete: issues.complete,
            },
            pulls: Listed {
                items: pull_items,
                complete: pulls.complete,
            },
            branches: Listed {
                items: parse_branches(&branches.items, default.as_deref()),
                complete: branches.complete,
            },
            releases: Listed::whole(parse_releases(releases)),
            read_at: 0,
            stale: None,
        })
    }
}

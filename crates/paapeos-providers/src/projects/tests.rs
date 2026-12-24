//! The project adapters against a local server that answers as the hosts
//! document, from `tests/fixtures`: what is asked and how, what is read,
//! and what happens at the limits.

use super::*;
use axum::http::{HeaderMap, StatusCode, Uri};
use axum::response::Response;
use axum::Router;
use paapeos_core::projects::{Checks, Project, Stage, Work, DECISION_LABEL};
use std::sync::atomic::{AtomicBool, Ordering};

/// One request the local server got.
#[derive(Debug, Clone)]
struct Asked {
    path: String,
    query: String,
    authorization: Option<String>,
    if_none_match: Option<String>,
    accept: Option<String>,
}

/// What the local server answers: a status, headers and a body.
struct Reply {
    status: u16,
    headers: Vec<(&'static str, String)>,
    body: String,
}

impl Reply {
    fn json(body: impl Into<String>) -> Reply {
        Reply {
            status: 200,
            headers: Vec::new(),
            body: body.into(),
        }
    }

    fn status(status: u16) -> Reply {
        Reply {
            status,
            headers: Vec::new(),
            body: "{}".into(),
        }
    }

    fn header(mut self, name: &'static str, value: impl Into<String>) -> Reply {
        self.headers.push((name, value.into()));
        self
    }
}

type Log = Arc<Mutex<Vec<Asked>>>;

/// A server on a local port that answers every `GET` with `reply`, and
/// what it was asked.
async fn serve(reply: impl Fn(&Asked) -> Reply + Send + Sync + 'static) -> (String, Log) {
    let log: Log = Arc::default();
    let seen = log.clone();
    let reply = Arc::new(reply);
    let app = Router::new().fallback(move |uri: Uri, headers: HeaderMap| {
        let (seen, reply) = (seen.clone(), reply.clone());
        async move {
            let header = |name: &str| {
                headers
                    .get(name)
                    .and_then(|value| value.to_str().ok())
                    .map(str::to_string)
            };
            let asked = Asked {
                path: uri.path().to_string(),
                query: uri.query().unwrap_or_default().to_string(),
                authorization: header("authorization"),
                if_none_match: header("if-none-match"),
                accept: header("accept"),
            };
            seen.lock().unwrap().push(asked.clone());
            let reply = reply(&asked);
            let mut response = Response::builder()
                .status(StatusCode::from_u16(reply.status).unwrap())
                .header("content-type", "application/json");
            for (name, value) in reply.headers {
                response = response.header(name, value);
            }
            response.body(axum::body::Body::from(reply.body)).unwrap()
        }
    });
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let address = listener.local_addr().unwrap();
    tokio::spawn(async move { axum::serve(listener, app).await.unwrap() });
    (format!("http://{address}"), log)
}

fn fixture(host: &str, name: &str) -> String {
    let path = format!(
        "{}/tests/fixtures/{host}/{name}.json",
        env!("CARGO_MANIFEST_DIR")
    );
    std::fs::read_to_string(&path).unwrap_or_else(|error| panic!("{path}: {error}"))
}

/// GitHub's answers for `example/site`, from the fixtures.
fn github_reply(asked: &Asked) -> Reply {
    let path = asked.path.as_str();
    let name = match path.strip_prefix("/repos/example/site") {
        Some("") => "repository",
        Some("/milestones") => "milestones",
        Some("/issues") if asked.query.contains("state=closed") => "issues-closed",
        Some("/issues") => "issues",
        Some("/pulls") => "pulls",
        Some("/branches") => "branches",
        Some("/releases") => "releases",
        Some(rest) if rest.ends_with("/check-runs") => {
            if rest.contains("6dcb09b5") {
                "check-runs-passed"
            } else {
                "check-runs-failed"
            }
        }
        Some(rest) if rest.ends_with("/status") => "status-none",
        _ => return Reply::status(404),
    };
    Reply::json(fixture("github", name))
}

fn chosen(repository: &str) -> Chosen {
    Chosen::new(vec![repository.to_string()], None).unwrap()
}

fn github_at(url: &str, token_file: Option<PathBuf>) -> Projects<github::GitHub> {
    github::build(
        reqwest::Client::new(),
        Some(url),
        None,
        chosen("example/site"),
        token_file,
    )
}

/// A file holding `content`, removed when dropped.
struct TempFile(
    PathBuf,
    #[expect(dead_code, reason = "removed when dropped")] tempfile::TempDir,
);

impl TempFile {
    fn new(name: &str, content: &str) -> TempFile {
        let guard = tempfile::TempDir::with_prefix(format!("paapeos-projects-{name}-")).unwrap();
        let path = guard.path().join("d");
        std::fs::write(&path, content).unwrap();
        TempFile(path, guard)
    }
}

fn stage_of(project: &Project, number: u64) -> Stage {
    project
        .tasks
        .iter()
        .find(|task| task.issue.number == number)
        .unwrap_or_else(|| panic!("no issue {number}"))
        .stage
}

#[tokio::test]
async fn a_public_github_repository_is_read_with_no_token() {
    let (url, log) = serve(github_reply).await;
    let source = github_at(&url, None);
    assert_eq!(source.name(), "GitHub");
    let read = source.project("example/site").await.unwrap();

    // A server that is not GitHub's own API, nor an Enterprise Server's:
    // no page is made up for it.
    assert_eq!(read.url, None);
    assert!(read.read_at > 0 && read.stale.is_none());
    // The pull request the issue list carries is not an issue, and what
    // has no title is left out.
    let numbers: Vec<u64> = read.issues.items.iter().map(|i| i.number).collect();
    assert_eq!(numbers, [21, 18, 17, 12]);
    assert_eq!(
        read.branches.items,
        ["main", "dark-mode", "chore/toolchain", "17-search-page"]
    );
    // A draft release is not published.
    let tags: Vec<&str> = read.releases.items.iter().map(|r| r.tag.as_str()).collect();
    assert_eq!(tags, ["v0.11.0", "v0.11.0-beta.1"]);
    assert_eq!(read.releases.items[0].name, None);
    assert!(read.releases.items[1].prerelease);
    assert_eq!(read.pulls.items[0].closes, [18]);
    assert_eq!(read.pulls.items[0].checks, Checks::Passing);
    assert!(read.pulls.items[1].draft);
    // A failure is known even while another check still runs.
    assert_eq!(read.pulls.items[1].checks, Checks::Failing);

    let project = Project::from_read(read, DECISION_LABEL);
    let titles: Vec<&str> = project.roadmap.iter().map(|m| m.title.as_str()).collect();
    assert_eq!(titles, ["0.12", "1.0"]);
    // The host's own counters say 4 open and 6 closed: they count the pull
    // requests, and what was closed as not planned or as a duplicate. What
    // counts is the three issues done and the three the list shows.
    assert_eq!(
        (project.roadmap[0].open, project.roadmap[0].done),
        (Some(3), Some(3))
    );
    // Without a token only the current milestone's done issues are read;
    // the next one's progress is not known, not zero.
    assert_eq!(project.roadmap[1].progress(), None);
    assert_eq!(stage_of(&project, 18), Stage::InProgress);
    assert_eq!(stage_of(&project, 17), Stage::InProgress);
    assert_eq!(stage_of(&project, 12), Stage::Todo);
    assert!(matches!(
        &project.tasks.iter().find(|t| t.issue.number == 17).unwrap().work,
        Some(Work::Branch { name }) if name == "17-search-page"
    ));
    let summary = project.summary();
    assert_eq!(summary.milestone.as_deref(), Some("0.12"));
    assert_eq!(summary.progress.map(|p| (p.done, p.total)), Some((3, 6)));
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

    let log = log.lock().unwrap();
    // Five lists, the current milestone's closed issues, and two kinds of
    // checks for each of two pull requests. The repository itself is not
    // asked for: its page is derived from the API's address.
    assert_eq!(log.len() as u64, github::ANONYMOUS_READING, "{log:#?}");
    assert_eq!(log.len(), 10);
    assert!(log.iter().all(|a| a.path != "/repos/example/site"));
    let closed = log
        .iter()
        .find(|a| a.query.contains("state=closed"))
        .unwrap();
    assert!(closed.query.contains("milestone=3"), "{}", closed.query);
    assert!(log.iter().all(|asked| asked.authorization.is_none()));
    assert!(log
        .iter()
        .all(|asked| asked.accept.as_deref() == Some("application/vnd.github+json")));
    let issues = log.iter().find(|a| a.path.ends_with("/issues")).unwrap();
    assert!(issues.query.contains("state=open") && issues.query.contains("per_page=100"));
    // Only open milestones, the ones due first at the head of the list, so
    // a long history never pushes the current one past the page limit.
    let milestones = log
        .iter()
        .find(|a| a.path.ends_with("/milestones"))
        .unwrap();
    assert!(
        milestones.query.contains("state=open")
            && milestones.query.contains("sort=due_on")
            && milestones.query.contains("direction=asc"),
        "{}",
        milestones.query
    );
}

#[tokio::test]
async fn a_token_comes_from_its_file_and_never_reaches_an_error() {
    let (url, log) = serve(|asked| {
        if asked.authorization.as_deref() == Some("Bearer s3cret-value") {
            github_reply(asked)
        } else {
            Reply::status(401)
        }
    })
    .await;
    let token = TempFile::new("token", "s3cret-value\n");
    let source = github_at(&url, Some(token.0.clone()));
    assert!(source.project("example/site").await.is_ok());
    assert!(log
        .lock()
        .unwrap()
        .iter()
        .all(|a| a.authorization.is_some()));

    // The wrong token: the error names the host and nothing else.
    let wrong = TempFile::new("wrong", "other-value");
    let source = github_at(&url, Some(wrong.0.clone()));
    let error = source.project("example/site").await.unwrap_err();
    assert!(matches!(error, ProviderError::Unauthorized(_)), "{error:?}");
    assert!(!error.message().contains("other-value"));

    // No file: said, and not as "no projects".
    let guard = tempfile::TempDir::with_prefix("paapeos-projects-no-such-token-").unwrap();
    let missing = guard.path().join("d");
    let source = github_at(&url, Some(missing.clone()));
    let error = source.project("example/site").await.unwrap_err();
    assert!(matches!(error, ProviderError::Invalid(_)), "{error:?}");
    // The sentence reaches every reader of the section: it says what the
    // file holds, never where the operator keeps it.
    assert!(error.message().contains("code host token"), "{error:?}");
    assert!(
        !error.message().contains("paapeos-projects-no-such-token")
            && !error
                .message()
                .contains(&missing.parent().unwrap().display().to_string()),
        "{error:?}"
    );
}

#[tokio::test]
async fn an_answer_that_did_not_change_is_not_sent_again() {
    let (url, log) = serve(|asked| {
        if asked.if_none_match.as_deref() == Some("\"v1\"") {
            return Reply {
                status: 304,
                headers: Vec::new(),
                body: String::new(),
            };
        }
        github_reply(asked).header("etag", "\"v1\"")
    })
    .await;
    let source = github_at(&url, None).with_fresh(Duration::ZERO);
    let first = source.project("example/site").await.unwrap();
    assert!(log
        .lock()
        .unwrap()
        .iter()
        .all(|a| a.if_none_match.is_none()));
    // Due at once: served as it is, and read again behind.
    let _ = source.project("example/site").await.unwrap();
    source.idle().await;
    let second = source.project("example/site").await.unwrap();
    source.idle().await;
    let log = log.lock().unwrap();
    assert!(log.len() >= 20);
    assert!(log[10..].iter().all(|a| a.if_none_match.is_some()));
    assert_eq!(
        ProjectRead {
            read_at: 0,
            ..first
        },
        // Due at once in this test, so served as an older reading: what
        // it holds is what is compared.
        ProjectRead {
            read_at: 0,
            stale: None,
            ..second
        }
    );
}

/// A host whose second reading panics.
struct PanicsOnce(std::sync::atomic::AtomicUsize);

#[async_trait]
impl Host for PanicsOnce {
    fn provider(&self) -> &'static str {
        "test host"
    }
    fn auth(&self, token: String) -> Auth {
        Auth::Bearer(token)
    }
    fn fresh(&self, _: bool, _: usize) -> Duration {
        Duration::ZERO
    }
    fn retry(&self, _: bool) -> Duration {
        Duration::ZERO
    }
    async fn read(
        &self,
        _: &Fetch,
        _: &Auth,
        repository: &str,
        _: &str,
    ) -> ProviderResult<ProjectRead> {
        let reading = self.0.fetch_add(1, Ordering::SeqCst) + 1;
        assert!(reading != 2, "the second reading goes wrong");
        Ok(ProjectRead {
            repository: repository.to_string(),
            read_at: reading as u64,
            ..ProjectRead::default()
        })
    }
}

/// A host whose readings fail or work as a script says, then work.
struct Scripted(Vec<bool>, std::sync::atomic::AtomicUsize);

#[async_trait]
impl Host for Scripted {
    fn provider(&self) -> &'static str {
        "test host"
    }
    fn auth(&self, token: String) -> Auth {
        Auth::Bearer(token)
    }
    fn fresh(&self, _: bool, _: usize) -> Duration {
        Duration::ZERO
    }
    fn retry(&self, _: bool) -> Duration {
        Duration::from_millis(200)
    }
    async fn read(
        &self,
        _: &Fetch,
        _: &Auth,
        repository: &str,
        _: &str,
    ) -> ProviderResult<ProjectRead> {
        let reading = self.1.fetch_add(1, Ordering::SeqCst);
        if self.0.get(reading).copied().unwrap_or(true) {
            Ok(ProjectRead {
                repository: repository.to_string(),
                ..ProjectRead::default()
            })
        } else {
            Err(ProviderError::Unreachable("test host: HTTP 502".into()))
        }
    }
}

#[tokio::test]
async fn a_reading_that_works_starts_the_wait_over() {
    // Two failures, a reading that works, then a failure again.
    let source = Projects::new(
        Scripted(
            vec![false, false, true, false],
            std::sync::atomic::AtomicUsize::new(0),
        ),
        Fetch::new(
            reqwest::Client::new(),
            "test host",
            Vec::new(),
            "http://192.0.2.1",
            0,
        ),
        "Test".into(),
        chosen("a/b"),
        None,
    );
    let readings = || source.host().1.load(Ordering::SeqCst);
    let pause = |millis| tokio::time::sleep(Duration::from_millis(millis));
    assert!(source.project("a/b").await.is_err());
    pause(250).await; // past the first wait, 200 ms
    assert!(source.project("a/b").await.is_err());
    assert_eq!(readings(), 2);
    pause(450).await; // past the second wait, 400 ms
    assert!(source.project("a/b").await.unwrap().stale.is_none());
    assert_eq!(readings(), 3);
    // Due at once: served, and read again behind; that reading fails. It
    // is the first failure again, so the wait is the first one, not the
    // third (800 ms).
    source.project("a/b").await.unwrap();
    source.idle().await;
    assert_eq!(readings(), 4);
    pause(250).await;
    source.project("a/b").await.unwrap();
    source.idle().await;
    assert_eq!(readings(), 5, "tried again after the first wait");
}

#[tokio::test]
async fn two_services_of_one_host_share_its_turns_and_its_allowance() {
    let (inner, _) = serve(github_reply).await;
    let now = Arc::new(std::sync::atomic::AtomicUsize::new(0));
    let most = Arc::new(std::sync::atomic::AtomicUsize::new(0));
    let (counting, peak) = (now.clone(), most.clone());
    let app = Router::new().fallback(move |uri: Uri| {
        let (now, most, inner) = (counting.clone(), peak.clone(), inner.clone());
        async move {
            let inside = now.fetch_add(1, Ordering::SeqCst) + 1;
            most.fetch_max(inside, Ordering::SeqCst);
            tokio::time::sleep(Duration::from_millis(40)).await;
            let path = uri
                .to_string()
                .replace("/example/a", "/example/site")
                .replace("/example/b", "/example/site");
            let body = reqwest::get(format!("{inner}{path}"))
                .await
                .unwrap()
                .text()
                .await
                .unwrap();
            now.fetch_sub(1, Ordering::SeqCst);
            Response::builder()
                .header("content-type", "application/json")
                .body(axum::body::Body::from(body))
                .unwrap()
        }
    });
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let address = listener.local_addr().unwrap();
    tokio::spawn(async move { axum::serve(listener, app).await.unwrap() });
    // Two services, as two [[services]] entries of the same host: one
    // written with a path and in capitals, which is the same host.
    let build = |url: String, repositories: &[&str]| {
        Arc::new(github::build(
            reqwest::Client::new(),
            Some(&url),
            None,
            Chosen::new(repositories.iter().map(|r| r.to_string()).collect(), None).unwrap(),
            None,
        ))
    };
    let one = build(format!("http://{address}"), &["example/site", "example/a"]);
    let two = build(format!("HTTP://{address}/"), &["example/b"]);

    // Without a token the allowance is the address's, not each service's:
    // both keep a reading as long as three repositories need.
    let three = one.fresh_of(false, 3);
    assert!(three > one.fresh_of(false, 1));
    assert_eq!(one.fresh_now(false), three);
    assert_eq!(two.fresh_now(false), three);

    let reads = [
        (one.clone(), "example/site"),
        (one.clone(), "example/a"),
        (two.clone(), "example/b"),
    ]
    .map(|(source, repository)| async move { source.project(repository).await });
    let reads = futures::future::join_all(reads).await;
    assert!(reads.iter().all(Result::is_ok), "{reads:?}");
    let most = most.load(Ordering::SeqCst);
    assert!(
        (1..=fetch::AT_ONCE).contains(&most),
        "{most} requests were inside the host at once"
    );

    // A service that goes away gives its share back.
    drop(reads);
    drop(two);
    assert_eq!(one.fresh_now(false), one.fresh_of(false, 2));
}

#[tokio::test]
async fn a_reading_behind_that_goes_wrong_does_not_stop_the_next_ones() {
    let source = Projects::new(
        PanicsOnce(std::sync::atomic::AtomicUsize::new(0)),
        Fetch::new(
            reqwest::Client::new(),
            "test host",
            Vec::new(),
            "http://192.0.2.1",
            0,
        ),
        "Test".into(),
        chosen("a/b"),
        None,
    );
    let readings = || source.host().0.load(Ordering::SeqCst);
    source.project("a/b").await.unwrap();
    // Due: served, and read again behind; that reading panics.
    source.project("a/b").await.unwrap();
    tokio::time::timeout(Duration::from_secs(2), source.idle())
        .await
        .expect("the repository is not left marked as being read");
    assert_eq!(readings(), 2);
    // The next visit starts a reading again, and it is kept.
    source.project("a/b").await.unwrap();
    tokio::time::timeout(Duration::from_secs(2), source.idle())
        .await
        .expect("read again");
    assert_eq!(readings(), 3);
}

#[tokio::test]
async fn a_host_that_limits_the_rate_is_left_alone_and_the_last_reading_served() {
    let limited = Arc::new(AtomicBool::new(false));
    let flag = limited.clone();
    let (url, log) = serve(move |asked| {
        if flag.load(Ordering::SeqCst) {
            let reset = time::now_unix() + 600;
            return Reply::status(403)
                .header("x-ratelimit-remaining", "0")
                .header("x-ratelimit-reset", reset.to_string());
        }
        github_reply(asked)
    })
    .await;
    let source = github_at(&url, None).with_fresh(Duration::ZERO);
    let fresh = source.project("example/site").await.unwrap();
    assert!(fresh.stale.is_none());

    limited.store(true, Ordering::SeqCst);
    // The reading before is served while the host is asked, and refuses.
    let _ = source.project("example/site").await.unwrap();
    source.idle().await;
    let older = source.project("example/site").await.unwrap();
    let why = older.stale.clone().expect("an older reading says so");
    assert!(why.contains("limits how often"), "{why}");
    assert_eq!(older.issues, fresh.issues);
    assert_eq!(older.read_at, fresh.read_at);
    let asked = log.lock().unwrap().len();

    // Until the host's own time, it is not asked again, even though the
    // limit was lifted meanwhile.
    limited.store(false, Ordering::SeqCst);
    let again = source.project("example/site").await.unwrap();
    assert!(again.stale.is_some());
    assert_eq!(log.lock().unwrap().len(), asked);

    // With nothing read before, the limit is an error that says so; it is
    // never an empty project.
    limited.store(true, Ordering::SeqCst);
    let new = github_at(&url, None);
    let error = new.project("example/site").await.unwrap_err();
    assert!(error.message().contains("limits how often"), "{error:?}");
    let asked = log.lock().unwrap().len();
    assert!(new.project("example/site").await.is_err());
    assert_eq!(log.lock().unwrap().len(), asked);
}

#[tokio::test]
async fn a_long_backlog_is_cut_and_still_shows_what_waits_for_a_decision() {
    let (url, log) = serve(|asked| {
        if asked.path.ends_with("/issues") && asked.query.contains("state=open") {
            if asked.query.contains("labels=needs-decision") {
                return Reply::json(
                    r#"[{"number": 21, "title": "Pick one", "state": "open",
                         "labels": [{"name": "needs-decision"}]}]"#,
                );
            }
            let page = asked
                .query
                .split('&')
                .find_map(|pair| pair.strip_prefix("page="))
                .unwrap()
                .to_string();
            // There is always a next page.
            return Reply::json(format!(
                r#"[{{"number": {page}00, "title": "Backlog {page}", "state": "open", "labels": []}}]"#
            ))
            .header("link", "<https://api.example.org/next>; rel=\"next\"");
        }
        github_reply(asked)
    })
    .await;
    let source = github_at(&url, None);
    let read = source.project("example/site").await.unwrap();
    assert!(!read.issues.complete);
    let numbers: Vec<u64> = read.issues.items.iter().map(|i| i.number).collect();
    assert_eq!(numbers, [100, 200, 300, 21]);
    let project = Project::from_read(read, DECISION_LABEL);
    assert_eq!(project.partial, ["issues"]);
    assert_eq!(project.summary().waiting, 1);
    let log = log.lock().unwrap();
    let issue_pages = log
        .iter()
        .filter(|a| a.path.ends_with("/issues") && a.query.contains("state=open"))
        .count();
    assert_eq!(issue_pages, 4, "three pages, then the labelled ones");
    // The next page is asked by number at the service's own address, never
    // at the address a header names.
    assert!(log.iter().all(|a| !a.path.contains("next")));
}

#[tokio::test]
async fn a_decision_is_found_whatever_the_case_of_its_label_and_said_when_not_all_were_read() {
    // A Forgejo with a backlog longer than the page limit, whose label is
    // written `Needs-Decision` and compared exactly.
    let (url, log) = serve(|asked| {
        let rest = asked.path.strip_prefix("/api/v1/repos/ana/site");
        match rest {
            Some("/labels") => {
                Reply::json(r#"[{"id": 1, "name": "bug"}, {"id": 3, "name": "Needs-Decision"}]"#)
            }
            Some("/issues") if asked.query.contains("labels=Needs-Decision") => {
                Reply::json(fixture("forgejo-projects", "issues")).header("x-total-count", "2")
            }
            Some("/issues") if asked.query.contains("labels=") => Reply::json("[]"),
            Some("/issues") if asked.query.contains("state=open") => Reply::json(
                r#"[{"number": 900, "title": "Backlog", "state": "open", "labels": []}]"#,
            )
            .header("x-total-count", "100000"),
            Some("/issues") => Reply::json("[]").header("x-total-count", "0"),
            Some("") => Reply::json(fixture("forgejo-projects", "repository")),
            Some("/milestones" | "/pulls" | "/branches" | "/releases") => Reply::json("[]"),
            _ => Reply::status(404),
        }
    })
    .await;
    let source = forgejo::build(reqwest::Client::new(), &url, None, chosen("ana/site"), None);
    let read = source.project("ana/site").await.unwrap();
    assert!(!read.issues.complete && !read.decisions_cut);
    let project = Project::from_read(read, DECISION_LABEL);
    assert_eq!(
        project
            .waiting()
            .map(|t| t.issue.number)
            .collect::<Vec<_>>(),
        [5],
        "{:?}",
        log.lock().unwrap()
    );
    assert_eq!(project.partial, ["issues"]);
    // The label as the repository writes it was asked for, by its exact
    // name, whatever alphabet its capitals are in.
    assert!(paapeos_core::projects::same_label("DECISÃO", "decisão"));
    assert!(log
        .lock()
        .unwrap()
        .iter()
        .any(|a| a.query.contains("labels=Needs-Decision")));

    // A GitHub where even the labelled issues do not end: said, so that
    // "1 waiting" is never read as "only 1".
    let (url, _) = serve(|asked| {
        if asked.path.ends_with("/issues") && asked.query.contains("state=open") {
            let labels = if asked.query.contains("labels=") {
                r#"[{"name": "needs-decision"}]"#
            } else {
                "[]"
            };
            let page = asked
                .query
                .split('&')
                .find_map(|pair| pair.strip_prefix("page="))
                .unwrap();
            return Reply::json(format!(
                r#"[{{"number": {page}, "title": "Pick", "state": "open", "labels": {labels}}}]"#
            ))
            .header("link", "<https://api.example.org/next>; rel=\"next\"");
        }
        github_reply(asked)
    })
    .await;
    let read = github_at(&url, None).project("example/site").await.unwrap();
    assert!(read.decisions_cut);
    let project = Project::from_read(read, DECISION_LABEL);
    assert_eq!(project.partial, ["issues", "decisions"]);
}

#[tokio::test]
async fn a_page_too_long_is_asked_for_again_in_smaller_pages() {
    let (url, log) = serve(|asked| {
        if asked.path.ends_with("/issues") && asked.query.contains("state=open") {
            // A hundred issues with long descriptions do not fit in one
            // answer; twenty-five do.
            if asked.query.contains("per_page=100") {
                let long = "x".repeat(5 * 1024 * 1024);
                return Reply::json(format!(
                    r#"[{{"number": 1, "title": "One", "state": "open", "labels": [], "body": "{long}"}}]"#
                ));
            }
            assert!(asked.query.contains("per_page=25"), "{}", asked.query);
        }
        github_reply(asked)
    })
    .await;
    let source = github_at(&url, None);
    // Before, the project could never be read: every reading failed on the
    // same page.
    let read = source.project("example/site").await.unwrap();
    let numbers: Vec<u64> = read.issues.items.iter().map(|i| i.number).collect();
    assert_eq!(numbers, [21, 18, 17, 12]);
    assert!(read.issues.complete);
    let log = log.lock().unwrap();
    let sizes: Vec<&str> = log
        .iter()
        .filter(|a| a.path.ends_with("/issues") && a.query.contains("state=open"))
        .map(|a| {
            if a.query.contains("per_page=100") {
                "100"
            } else {
                "25"
            }
        })
        .collect();
    assert_eq!(sizes, ["100", "25"]);
}

#[tokio::test]
async fn a_host_is_asked_a_few_things_at_a_time() {
    let (inner, _) = serve(github_reply).await;
    let now = Arc::new(std::sync::atomic::AtomicUsize::new(0));
    let most = Arc::new(std::sync::atomic::AtomicUsize::new(0));
    let (counting, peak) = (now.clone(), most.clone());
    // A front door that counts how many requests are inside at once.
    let app = Router::new().fallback(move |uri: Uri| {
        let (now, most, inner) = (counting.clone(), peak.clone(), inner.clone());
        async move {
            let inside = now.fetch_add(1, Ordering::SeqCst) + 1;
            most.fetch_max(inside, Ordering::SeqCst);
            tokio::time::sleep(Duration::from_millis(40)).await;
            // Every repository answers as the one of the fixtures.
            let path = uri
                .to_string()
                .replace("/example/a", "/example/site")
                .replace("/example/b", "/example/site");
            let body = reqwest::get(format!("{inner}{path}"))
                .await
                .unwrap()
                .text()
                .await
                .unwrap();
            now.fetch_sub(1, Ordering::SeqCst);
            Response::builder()
                .header("content-type", "application/json")
                .body(axum::body::Body::from(body))
                .unwrap()
        }
    });
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let address = listener.local_addr().unwrap();
    tokio::spawn(async move { axum::serve(listener, app).await.unwrap() });
    // Three repositories of one host, all asked for at once.
    let repositories = vec![
        "example/site".to_string(),
        "example/a".to_string(),
        "example/b".to_string(),
    ];
    let source = Arc::new(github::build(
        reqwest::Client::new(),
        Some(&format!("http://{address}")),
        None,
        Chosen::new(repositories.clone(), None).unwrap(),
        None,
    ));
    let reads = repositories.iter().map(|repository| {
        let source = source.clone();
        async move { source.project(repository).await }
    });
    let reads = futures::future::join_all(reads).await;
    assert!(reads.iter().all(Result::is_ok), "{reads:?}");
    let most = most.load(Ordering::SeqCst);
    assert!(
        (1..=fetch::AT_ONCE).contains(&most),
        "{most} requests were inside the host at once"
    );
}

#[tokio::test]
async fn a_part_too_long_is_left_out_and_said_not_the_whole_project() {
    let long = || format!(r#"[{{"x": "{}"}}]"#, "x".repeat(5 * 1024 * 1024));
    // Releases with notes too long to read, at any page size, and check
    // runs too long: the rest of the project is still read.
    let (url, log) = serve(move |asked| {
        if asked.path.ends_with("/releases") {
            return Reply::json(long());
        }
        if asked.path.ends_with("/check-runs") {
            return Reply::json(format!(
                r#"{{"total_count": 1, "check_runs": [], "x": "{}"}}"#,
                "x".repeat(5 * 1024 * 1024)
            ));
        }
        github_reply(asked)
    })
    .await;
    let read = github_at(&url, None).project("example/site").await.unwrap();
    assert_eq!(read.issues.items.len(), 4);
    assert!(read.releases.items.is_empty() && !read.releases.complete);
    assert_eq!(read.pulls.items[0].checks, Checks::Unknown);
    let project = Project::from_read(read, DECISION_LABEL);
    assert_eq!(project.partial, ["releases"]);
    let releases = log
        .lock()
        .unwrap()
        .iter()
        .filter(|a| a.path.ends_with("/releases"))
        .count();
    assert_eq!(releases, 2, "asked once more, smaller, and no more");

    // Without a token, issues too long are asked for again smaller once,
    // not down to the smallest page: every request is one of sixty an
    // hour. What does not fit is left out, and said.
    let (url, log) = serve(move |asked| {
        if asked.path.ends_with("/issues") && asked.query.contains("state=open") {
            return Reply::json(long());
        }
        github_reply(asked)
    })
    .await;
    let read = github_at(&url, None).project("example/site").await.unwrap();
    assert!(read.issues.items.is_empty() && !read.issues.complete);
    assert_eq!(read.pulls.items.len(), 2);
    let asked: Vec<String> = log
        .lock()
        .unwrap()
        .iter()
        .filter(|a| a.path.ends_with("/issues") && a.query.contains("state=open"))
        .map(|a| a.query.clone())
        .collect();
    // The list twice (100, then 25), and the labelled ones the same way.
    assert_eq!(asked.len(), 4, "{asked:?}");
    assert!(log.lock().unwrap().len() <= 16);
}

#[tokio::test]
async fn checks_that_cannot_be_read_are_not_known() {
    let (url, _) = serve(|asked| {
        if asked.path.ends_with("/check-runs") {
            return Reply::status(500);
        }
        github_reply(asked)
    })
    .await;
    let read = github_at(&url, None).project("example/site").await.unwrap();
    // The statuses say "none", the runs could not be read: not "none",
    // and never "passing".
    assert_eq!(read.pulls.items[0].checks, Checks::Unknown);
    assert_eq!(read.pulls.items[1].checks, Checks::Unknown);
}

#[tokio::test]
async fn a_reading_ends_even_when_whoever_asked_stopped_waiting() {
    let (url, log) = serve(github_reply).await;
    let slow = Arc::new(AtomicBool::new(true));
    let (slow_url, _) = {
        let slow = slow.clone();
        // A front door that waits before passing the request on.
        let target = url.clone();
        let app = Router::new().fallback(move |uri: Uri| {
            let (slow, target) = (slow.clone(), target.clone());
            async move {
                if slow.load(Ordering::SeqCst) {
                    tokio::time::sleep(Duration::from_millis(300)).await;
                }
                let body = reqwest::get(format!("{target}{uri}"))
                    .await
                    .unwrap()
                    .text()
                    .await
                    .unwrap();
                Response::builder()
                    .header("content-type", "application/json")
                    .body(axum::body::Body::from(body))
                    .unwrap()
            }
        });
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let address = listener.local_addr().unwrap();
        tokio::spawn(async move { axum::serve(listener, app).await.unwrap() });
        (format!("http://{address}"), ())
    };
    let source = github_at(&slow_url, None);
    let gave_up =
        tokio::time::timeout(Duration::from_millis(50), source.project("example/site")).await;
    assert!(gave_up.is_err(), "the first asker stops waiting");
    tokio::time::sleep(Duration::from_millis(1500)).await;
    let asked = log.lock().unwrap().len();
    assert_eq!(asked, 10, "the reading went on to its end");
    // The next asker gets it at once, and the host is not asked again.
    let read = tokio::time::timeout(Duration::from_millis(50), source.project("example/site"))
        .await
        .expect("kept")
        .unwrap();
    assert_eq!(read.issues.items.len(), 4);
    assert_eq!(log.lock().unwrap().len(), asked);
}

#[tokio::test]
async fn only_the_repositories_named_are_ever_asked() {
    let (url, log) = serve(github_reply).await;
    let source = github_at(&url, None);
    let error = source.project("example/other").await.unwrap_err();
    assert!(matches!(error, ProviderError::NotFound(_)));
    assert!(log.lock().unwrap().is_empty());

    // A repository the host does not have: an error, kept for a moment so
    // every screen does not ask again.
    let gone = github::build(
        reqwest::Client::new(),
        Some(&url),
        None,
        chosen("example/gone"),
        None,
    );
    let error = gone.project("example/gone").await.unwrap_err();
    assert!(matches!(error, ProviderError::NotFound(_)), "{error:?}");
    let asked = log.lock().unwrap().len();
    assert!(gone.project("example/gone").await.is_err());
    assert_eq!(log.lock().unwrap().len(), asked);
}

#[tokio::test]
async fn a_repository_that_keeps_failing_is_asked_less_and_less() {
    let (url, log) = serve(github_reply).await;
    let asked = || log.lock().unwrap().len();
    // A repository that is not there: every reading fails the same way.
    let gone = github::build(
        reqwest::Client::new(),
        Some(&url),
        None,
        chosen("example/gone"),
        None,
    )
    .with_retry(Duration::from_millis(300));
    assert!(gone.project("example/gone").await.is_err());
    let first = asked();
    assert!(first > 0);
    // After the first wait it is tried again...
    tokio::time::sleep(Duration::from_millis(350)).await;
    assert!(gone.project("example/gone").await.is_err());
    let second = asked();
    assert!(second > first, "tried again after the wait");
    // ...and then the wait is twice as long: the same pause is not enough.
    tokio::time::sleep(Duration::from_millis(350)).await;
    assert!(gone.project("example/gone").await.is_err());
    assert_eq!(asked(), second, "not asked again within the longer wait");
    tokio::time::sleep(Duration::from_millis(350)).await;
    assert!(gone.project("example/gone").await.is_err());
    assert!(asked() > second, "asked again once the longer wait passed");

    // The waits, as they are without the test's short one.
    let minute = Duration::from_secs(60);
    assert_eq!(backoff(minute, 1), minute);
    assert_eq!(backoff(minute, 2), 2 * minute);
    assert_eq!(backoff(minute, 5), 16 * minute);
    assert_eq!(backoff(minute, 12), MAX_RETRY);
    assert_eq!(backoff(minute, u32::MAX), MAX_RETRY);
    // Without a token GitHub is tried again much later than with one:
    // each try costs requests of the sixty an hour.
    let host = github::build(reqwest::Client::new(), None, None, chosen("a/b"), None);
    assert!(host.retry_of(false) >= 10 * host.retry_of(true));
}

#[test]
fn without_a_token_the_readings_of_a_service_fit_the_hosts_allowance() {
    let host = github::build(reqwest::Client::new(), None, None, chosen("a/b"), None);
    for repositories in 1..=MAX_REPOSITORIES {
        let kept = host.fresh_of(false, repositories).as_secs();
        let an_hour = github::ANONYMOUS_READING * repositories as u64 * 3600 / kept;
        assert!(
            an_hour <= 50,
            "{repositories} repositories ask {an_hour} times an hour, of the 60 allowed"
        );
    }
    // With a token the allowance is thousands: a reading is kept briefly.
    assert_eq!(host.fresh_of(true, 20), Duration::from_secs(120));
    // GitHub's own pages, an Enterprise Server's, and no guess otherwise.
    let page = |url: Option<&str>| {
        let host = github::build(reqwest::Client::new(), url, None, chosen("a/b"), None);
        host.host().page_of("example/site")
    };
    assert_eq!(
        page(None).as_deref(),
        Some("https://github.com/example/site")
    );
    assert_eq!(
        page(Some("https://git.example.org/api/v3/")).as_deref(),
        Some("https://git.example.org/example/site")
    );
    assert_eq!(page(Some("http://192.0.2.7:8080")), None);
}

#[tokio::test]
async fn a_reading_that_is_due_is_served_while_it_is_read_again() {
    let slow = Arc::new(AtomicBool::new(false));
    let (inner, log) = serve(github_reply).await;
    let wait = slow.clone();
    let app = Router::new().fallback(move |uri: Uri| {
        let (wait, inner) = (wait.clone(), inner.clone());
        async move {
            if wait.load(Ordering::SeqCst) {
                tokio::time::sleep(Duration::from_millis(400)).await;
            }
            let body = reqwest::get(format!("{inner}{uri}"))
                .await
                .unwrap()
                .text()
                .await
                .unwrap();
            Response::builder()
                .header("content-type", "application/json")
                .body(axum::body::Body::from(body))
                .unwrap()
        }
    });
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let address = listener.local_addr().unwrap();
    tokio::spawn(async move { axum::serve(listener, app).await.unwrap() });
    let source = github_at(&format!("http://{address}"), None).with_fresh(Duration::ZERO);
    let first = source.project("example/site").await.unwrap();
    let asked = log.lock().unwrap().len();

    // The reading is due and the host is slow: the screen does not wait.
    slow.store(true, Ordering::SeqCst);
    let again = tokio::time::timeout(Duration::from_millis(100), source.project("example/site"))
        .await
        .expect("the reading before is served at once")
        .unwrap();
    assert_eq!(again.read_at, first.read_at);
    // It is an older reading and says so: nothing reads projects on a
    // clock, so this may be days old, and a screen must not show it as
    // what the host says now.
    let why = again
        .stale
        .clone()
        .expect("a due reading is marked as older");
    assert!(why.contains("read again"), "{why}");
    // Asking again meanwhile starts no second reading.
    let _ = source.project("example/site").await.unwrap();
    // Behind, it was read again, once.
    source.idle().await;
    assert_eq!(log.lock().unwrap().len(), 2 * asked);
    // And what was read behind is served as fresh.
    slow.store(false, Ordering::SeqCst);
    let fresh = github_at(&format!("http://{address}"), None);
    let _ = fresh.project("example/site").await.unwrap();
    let kept = fresh.project("example/site").await.unwrap();
    assert!(
        kept.stale.is_none(),
        "a reading within its time is not older"
    );
}

#[tokio::test]
async fn a_forgejo_repository_is_read_with_its_token() {
    let (url, log) = serve(|asked| {
        let name = match asked.path.strip_prefix("/api/v1/repos/ana/site") {
            Some("") => "repository",
            Some("/milestones") => "milestones",
            // What is done in a milestone: one issue, and the count.
            Some("/issues") if asked.query.contains("state=closed") => {
                return Reply::json("[]").header("x-total-count", "1")
            }
            Some("/issues") => "issues",
            Some("/pulls") => "pulls",
            Some("/branches") => "branches",
            Some("/releases") => "releases",
            Some(rest) if rest.ends_with("/status") => "status",
            _ => return Reply::status(404),
        };
        // Each list says how long it is, as the server does.
        let total = if matches!(name, "pulls" | "milestones") {
            "1"
        } else {
            "2"
        };
        Reply::json(fixture("forgejo-projects", name)).header("x-total-count", total)
    })
    .await;
    let token = TempFile::new("forgejo-token", "abc123");
    let source = forgejo::build(
        reqwest::Client::new(),
        &url,
        Some("Git"),
        chosen("ana/site"),
        Some(token.0.clone()),
    );
    assert_eq!(source.name(), "Git");
    let read = source.project("ana/site").await.unwrap();
    assert_eq!(read.branches.items, ["main", "front-page"]);
    assert_eq!(
        read.url.as_deref(),
        Some(format!("{url}/ana/site").as_str())
    );
    assert_eq!(
        read.milestones.items[0].url.as_deref(),
        Some(format!("{url}/ana/site/milestone/11").as_str())
    );
    // One status passed and one still runs.
    assert_eq!(read.pulls.items[0].checks, Checks::Running);
    let project = Project::from_read(read, DECISION_LABEL);
    assert_eq!(project.current().unwrap().title, "Spring");
    assert_eq!(
        project
            .current()
            .unwrap()
            .progress()
            .map(|p| (p.done, p.total)),
        Some((1, 3))
    );
    // The label's case does not matter.
    assert_eq!(
        project
            .waiting()
            .map(|t| t.issue.number)
            .collect::<Vec<_>>(),
        [5]
    );
    assert_eq!(stage_of(&project, 6), Stage::InProgress);
    assert_eq!(project.releases[0].name.as_deref(), Some("Winter"));

    let log = log.lock().unwrap();
    assert_eq!(log.len(), 7, "{log:#?}");
    let closed = log
        .iter()
        .find(|a| a.query.contains("state=closed"))
        .unwrap();
    assert!(
        closed.query.contains("milestones=Spring") && closed.query.contains("type=issues"),
        "{}",
        closed.query
    );
    assert!(log
        .iter()
        .all(|a| a.authorization.as_deref() == Some("token abc123")));
    let milestones = log
        .iter()
        .find(|a| a.path.ends_with("/milestones"))
        .unwrap();
    assert!(
        milestones.query.contains("state=open"),
        "{}",
        milestones.query
    );
    let issues = log.iter().find(|a| a.path.ends_with("/issues")).unwrap();
    assert!(
        issues.query.contains("type=issues")
            && issues.query.contains("limit=50")
            && issues.query.contains("page=1"),
        "{}",
        issues.query
    );
}

#[test]
fn what_a_service_names_is_checked() {
    assert!(Chosen::new(vec![], None).is_err());
    assert!(Chosen::new(vec!["a/b".into(); 2], None).is_err());
    let many: Vec<String> = (0..=MAX_REPOSITORIES).map(|n| format!("a/r{n}")).collect();
    assert!(Chosen::new(many, None).is_err());
    assert!(Chosen::new(vec!["a/b".into()], Some("x\ny".into())).is_err());
    // A comma would ask a host for two labels.
    assert!(Chosen::new(vec!["a/b".into()], Some("needs,decision".into())).is_err());
    let chosen = Chosen::new(vec!["a/b".into()], Some(" for-me ".into())).unwrap();
    assert_eq!(chosen.decision_label, "for-me");
    assert!(is_commit("6dcb09b5b57875f334f61aebed695e2e4193db5e"));
    assert!(!is_commit("main") && !is_commit("6dcb09b/../x"));
}

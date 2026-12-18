//! What the project adapters read of each kind of answer. A code host
//! sends, with every issue or pull request, whole users, repositories,
//! reactions and descriptions; only the fields named here are kept, so a
//! reading stays small in memory however much the host says.
//!
//! GitHub, Forgejo and Gitea name these fields alike, so both adapters
//! share the functions.

use paapeos_core::projects::closing_references;
use serde_json::Value;

/// Drops every key of the object `item` that is not in `keys`.
fn keep(item: &mut Value, keys: &[&str]) {
    if let Value::Object(map) = item {
        map.retain(|key, _| keys.contains(&key.as_str()));
    }
}

/// Applies `keep` to the object at `key`, or to each object of the list
/// at `key`.
fn keep_in(item: &mut Value, key: &str, keys: &[&str]) {
    match item.get_mut(key) {
        Some(Value::Array(items)) => items.iter_mut().for_each(|item| keep(item, keys)),
        Some(inner) => keep(inner, keys),
        None => {}
    }
}

/// The repository itself.
pub(crate) fn repository(item: &mut Value) {
    keep(item, &["html_url", "description", "default_branch"]);
}

/// A milestone.
pub(crate) fn milestone(item: &mut Value) {
    keep(
        item,
        &["id", "number", "title", "html_url", "state", "due_on"],
    );
}

/// An issue, or a pull request listed among the issues: of its
/// `pull_request` only that it is one.
pub(crate) fn issue(item: &mut Value) {
    keep(
        item,
        &[
            "number",
            "title",
            "html_url",
            "state",
            "state_reason",
            "labels",
            "milestone",
            "pull_request",
        ],
    );
    keep_in(item, "labels", &["name"]);
    keep_in(item, "milestone", &["title"]);
    if let Some(pull) = item.get_mut("pull_request") {
        if !pull.is_null() {
            *pull = Value::Bool(true);
        }
    }
}

/// An item of which only the count matters.
pub(crate) fn counted(item: &mut Value) {
    keep(item, &[]);
}

/// A pull request: of its description only the issues it says it closes,
/// written back as closing words.
pub(crate) fn pull(item: &mut Value) {
    keep(
        item,
        &["number", "title", "html_url", "draft", "body", "head"],
    );
    keep_in(item, "head", &["ref", "sha"]);
    if let Some(body) = item.get_mut("body") {
        let closes: Vec<String> = closing_references(body.as_str().unwrap_or_default())
            .into_iter()
            .map(|number| format!("closes #{number}"))
            .collect();
        *body = Value::String(closes.join(" "));
    }
}

/// A branch.
pub(crate) fn branch(item: &mut Value) {
    keep(item, &["name"]);
}

/// A label.
pub(crate) fn label(item: &mut Value) {
    keep(item, &["name"]);
}

/// A release.
pub(crate) fn release(item: &mut Value) {
    keep(
        item,
        &[
            "tag_name",
            "name",
            "html_url",
            "published_at",
            "prerelease",
            "draft",
        ],
    );
}

/// The check runs of a commit.
pub(crate) fn check_runs(body: &mut Value) {
    keep(body, &["total_count", "check_runs"]);
    keep_in(body, "check_runs", &["status", "conclusion"]);
}

/// The combined status of a commit.
pub(crate) fn statuses(body: &mut Value) {
    keep(body, &["total_count", "statuses"]);
    keep_in(body, "statuses", &["state", "status"]);
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn only_what_is_read_is_kept() {
        let mut item = json!({
            "number": 18, "title": "Dark mode", "state": "open", "html_url": "https://git.example.org/i/18",
            "body": "x".repeat(60_000),
            "user": {"login": "ana", "avatar_url": "https://git.example.org/a.png"},
            "labels": [{"id": 3, "name": "enhancement", "description": "long", "color": "fff"}],
            "milestone": {"number": 3, "title": "0.12", "description": "long", "creator": {"login": "ana"}},
            "reactions": {"+1": 4},
            "pull_request": {"url": "https://git.example.org/api/p/18", "merged_at": null}
        });
        issue(&mut item);
        assert_eq!(
            item,
            json!({
                "number": 18, "title": "Dark mode", "state": "open", "html_url": "https://git.example.org/i/18",
                "labels": [{"name": "enhancement"}],
                "milestone": {"title": "0.12"},
                "pull_request": true
            })
        );
        // An issue that is not a pull request stays one.
        let mut plain = json!({"number": 1, "title": "t", "pull_request": null, "milestone": null});
        issue(&mut plain);
        assert_eq!(plain["pull_request"], Value::Null);

        let mut request = json!({
            "number": 30, "title": "Dark mode", "draft": false,
            "body": format!("{}\n\nCloses #18, fixes #7.", "words ".repeat(10_000)),
            "head": {"ref": "dark-mode", "sha": "6dcb09b5", "repo": {"full_name": "example/site", "owner": {}}},
            "base": {"ref": "main", "repo": {}}
        });
        pull(&mut request);
        assert_eq!(
            request,
            json!({
                "number": 30, "title": "Dark mode", "draft": false,
                "body": "closes #18 closes #7",
                "head": {"ref": "dark-mode", "sha": "6dcb09b5"}
            })
        );

        let mut runs = json!({"total_count": 1, "check_runs": [
            {"status": "completed", "conclusion": "success", "output": {"text": "long"}, "app": {}}
        ]});
        check_runs(&mut runs);
        assert_eq!(
            runs,
            json!({"total_count": 1, "check_runs": [{"status": "completed", "conclusion": "success"}]})
        );
    }
}

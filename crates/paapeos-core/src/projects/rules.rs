//! The pure rules of projects (ADR 37): how text and branch names link an
//! issue to work, and how a roadmap is ordered.

use super::{ItemState, Milestone, Pull, Work};
use std::cmp::Ordering;

/// The words that, before `#N`, say a pull request closes an issue.
const CLOSING: [&str; 9] = [
    "close", "closes", "closed", "fix", "fixes", "fixed", "resolve", "resolves", "resolved",
];

/// The issues of the same repository a text says it closes: a closing word
/// (`closes`, `fixes`, `resolves` and their forms, in any case), an
/// optional colon, then `#N`. In the order found, each once.
///
/// # Examples
///
/// ```
/// use paapeos_core::projects::closing_references;
///
/// assert_eq!(closing_references("Fixes #12 and closes: #7."), vec![12, 7]);
/// // A mention is not a link, and neither is another repository's issue.
/// assert!(closing_references("See #12; fixes example/site#3; prefixes #4").is_empty());
/// ```
#[must_use]
pub fn closing_references(text: &str) -> Vec<u64> {
    let lower = text.to_ascii_lowercase();
    let bytes = lower.as_bytes();
    let word_byte = |byte: u8| byte.is_ascii_alphanumeric() || byte == b'_';
    let mut found = Vec::new();
    let mut at = 0;
    while at < bytes.len() {
        if !bytes[at].is_ascii_alphabetic() {
            at += 1;
            continue;
        }
        let start = at;
        while at < bytes.len() && bytes[at].is_ascii_alphabetic() {
            at += 1;
        }
        let bounded = start == 0 || !word_byte(bytes[start - 1]);
        if !bounded || !CLOSING.contains(&&lower[start..at]) {
            continue;
        }
        let mut next = at;
        if bytes.get(next) == Some(&b':') {
            next += 1;
        }
        while matches!(bytes.get(next), Some(b' ' | b'\t')) {
            next += 1;
        }
        if bytes.get(next) != Some(&b'#') {
            continue;
        }
        let digits = next + 1;
        let mut end = digits;
        while bytes.get(end).is_some_and(u8::is_ascii_digit) {
            end += 1;
        }
        let ends = !bytes.get(end).copied().is_some_and(word_byte);
        if end > digits && end - digits <= 9 && ends {
            if let Ok(number) = lower[digits..end].parse::<u64>() {
                if !found.contains(&number) {
                    found.push(number);
                }
            }
        }
    }
    found
}

/// Whether a branch's name names the issue `number`, titled `title`. A
/// number alone is not enough: `release/2-0` and `2026-roadmap` name no
/// issue. The name must have the shape of a branch made for an issue, in
/// one of its parts (the parts are separated by `/`):
///
/// - the number, then words of which the first is a word of the issue's
///   title, as a code host names the branch it makes for an issue
///   (`12-dark-mode` for "Dark mode");
/// - or the number said outright: `issue-12`, `issues-12`, `gh-12`, or the
///   part `issue` or `issues` followed by a part that starts with it
///   (`issue/12-anything`).
///
/// # Examples
///
/// ```
/// use paapeos_core::projects::branch_names_issue;
///
/// assert!(branch_names_issue("12-dark-mode", 12, "Dark mode"));
/// assert!(branch_names_issue("feat/12_dark_mode", 12, "Dark mode"));
/// assert!(branch_names_issue("fix/issue-12", 12, "Dark mode"));
/// // A number that happens to be an issue's is not a link.
/// assert!(!branch_names_issue("release/12-0", 12, "Dark mode"));
/// assert!(!branch_names_issue("12-roadmap", 12, "Dark mode"));
/// assert!(!branch_names_issue("123-dark-mode", 12, "Dark mode"));
/// ```
#[must_use]
pub fn branch_names_issue(branch: &str, number: u64, title: &str) -> bool {
    let number = number.to_string();
    let title = title.to_lowercase();
    let in_title = |word: &str| {
        word.starts_with(|c: char| c.is_alphabetic())
            && title
                .split(|c: char| !c.is_alphanumeric())
                .any(|own| own == word)
    };
    let branch = branch.to_lowercase();
    let parts: Vec<Vec<&str>> = branch
        .split('/')
        .map(|part| part.split(['-', '_']).collect())
        .collect();
    parts.iter().enumerate().any(|(at, words)| {
        let made_for_it =
            words.first() == Some(&number.as_str()) && words.get(1).is_some_and(|w| in_title(w));
        let said = words
            .windows(2)
            .any(|pair| matches!(pair[0], "issue" | "issues" | "gh") && pair[1] == number.as_str());
        let after_issue = at > 0
            && matches!(parts[at - 1].as_slice(), ["issue" | "issues"])
            && words.first() == Some(&number.as_str());
        made_for_it || said || after_issue
    })
}

/// What links the issue `number`, titled `title`, to work: an open pull
/// request that closes it or comes from a branch that names it, else a
/// branch that names it.
pub(super) fn work_for(
    number: u64,
    title: &str,
    pulls: &[Pull],
    branches: &[String],
) -> Option<Work> {
    pulls
        .iter()
        .find(|pull| pull.closes.contains(&number))
        .or_else(|| {
            pulls
                .iter()
                .find(|pull| branch_names_issue(&pull.branch, number, title))
        })
        .map(|pull| Work::Pull {
            number: pull.number,
            url: pull.url.clone(),
            checks: pull.checks,
        })
        .or_else(|| {
            branches
                .iter()
                .find(|branch| branch_names_issue(branch, number, title))
                .map(|branch| Work::Branch {
                    name: branch.clone(),
                })
        })
}

/// A title cut into runs of digits and runs of anything else.
fn runs(text: &str) -> Vec<&str> {
    let mut runs = Vec::new();
    let mut start = 0;
    let mut digit = None;
    for (at, c) in text.char_indices() {
        let is_digit = c.is_ascii_digit();
        if digit.is_some_and(|was| was != is_digit) {
            runs.push(&text[start..at]);
            start = at;
        }
        digit = Some(is_digit);
    }
    if start < text.len() {
        runs.push(&text[start..]);
    }
    runs
}

/// Orders titles as versions where they are: runs of digits compare as
/// numbers (`0.9` before `0.12`), a leading `v` before a digit is ignored,
/// the rest compares as text without regard to case.
///
/// # Examples
///
/// ```
/// use paapeos_core::projects::version_order;
/// use std::cmp::Ordering;
///
/// assert_eq!(version_order("0.9", "0.12"), Ordering::Less);
/// assert_eq!(version_order("v1.0", "0.12"), Ordering::Greater);
/// assert_eq!(version_order("Backlog", "backlog"), Ordering::Equal);
/// ```
#[must_use]
pub fn version_order(a: &str, b: &str) -> Ordering {
    fn bare(text: &str) -> &str {
        let text = text.trim();
        match text.strip_prefix(['v', 'V']) {
            Some(rest) if rest.starts_with(|c: char| c.is_ascii_digit()) => rest,
            _ => text,
        }
    }
    let (a, b) = (runs(bare(a)), runs(bare(b)));
    for (left, right) in a.iter().zip(&b) {
        let numbers = (
            left.trim_start_matches('0').to_string(),
            right.trim_start_matches('0').to_string(),
        );
        let digits = |run: &str| run.starts_with(|c: char| c.is_ascii_digit());
        let order = if digits(left) && digits(right) {
            numbers
                .0
                .len()
                .cmp(&numbers.1.len())
                .then_with(|| numbers.0.cmp(&numbers.1))
        } else {
            left.to_lowercase().cmp(&right.to_lowercase())
        };
        if order != Ordering::Equal {
            return order;
        }
    }
    a.len().cmp(&b.len())
}

/// The roadmap's order: open milestones first (the one due first, then the
/// lowest version), then those in a state that is not known, then closed
/// ones, highest version first.
#[must_use]
pub fn roadmap_order(a: &Milestone, b: &Milestone) -> Ordering {
    let rank = |state| match state {
        ItemState::Open => 0,
        ItemState::Unknown => 1,
        ItemState::Closed => 2,
    };
    rank(a.state).cmp(&rank(b.state)).then_with(|| {
        if a.state == ItemState::Closed {
            return version_order(&b.title, &a.title);
        }
        match (&a.due, &b.due) {
            (Some(a_due), Some(b_due)) => a_due.cmp(b_due),
            (Some(_), None) => Ordering::Less,
            (None, Some(_)) => Ordering::Greater,
            (None, None) => Ordering::Equal,
        }
        .then_with(|| version_order(&a.title, &b.title))
    })
}

# Projects reference

What the Projects section reads, how it judges it, and its limits. The
decision is [ADR 37](../adr/0037-projects.md); setting it up is in
[how to follow your projects](../how-to/follow-your-projects.md). The types
are `paapeos_core::projects`.

paapeOS stores nothing about projects and writes nothing to a code host.
Every answer is what the host says, read now or kept in memory from the
last reading.

## Configuration

A project is one repository named in `options.repositories` of a `github`
or `forgejo` service ([adapters](adapters.md#github)).

| Key | Type | Default | Meaning |
|---|---|---|---|
| `options.repositories` | list of strings | none | The repositories, each `owner/name`: letters, digits, `-`, `_` and `.`. From 1 to 20, none twice. Required for `github`; on `forgejo` its absence means the service only lists repositories for the Code module. |
| `options.decision_label` | string | `needs-decision` | The label that marks an issue as waiting for the owner. Compared without regard to case. 1 to 50 characters. Needs `repositories`. |
| `url` | string | `https://api.github.com` for `github`; required for `forgejo` | The API's address. For GitHub Enterprise Server, `https://<host>/api/v3`. |
| `token_file` | path | none | A read-only token. Optional: a public repository is read without one. |

A project's id is `service/owner/name`, such as `hub/example/site`.

## What is read

| Thing | From the host | Kept |
|---|---|---|
| Milestones | title, state, due date, address | the open ones. The host's own issue counters are not used |
| Done issues of a milestone | its closed issues | a count: issues only, without those closed as not planned or as a duplicate. Read for the current milestone and, with a token (always on Forgejo), the next two |
| Issues | number, title, state, labels, milestone, address | the open ones; pull requests are not issues |
| Pull requests | number, title, draft, branch, description, newest commit | the open ones; of the description only the issues it says it closes |
| Checks | every check run and commit status of a pull request's newest commit | one state per pull request |
| Branches | name | all |
| Releases | tag, name, date, pre-release, address | the five newest published ones; drafts are left out |

Titles, labels and names are text from the host: untrusted everywhere,
drawn as text and never as markup. An address is kept only when it is
`http` or `https`. Everything else a host sends with an item (users,
descriptions, the repository itself) is dropped as the answer is read.

The issue tables show the labels supplied by the host, including those on issues waiting for a decision.

## Rules

Every rule is a pure function of `paapeos_core::projects`, the same for
every host.

**Stage of an issue** (`stage`):

| Stage | When |
|---|---|
| `in_progress` | Open, and an open pull request closes it or comes from a branch that names it, or a branch names it. `work` says which: `{"kind": "pull", number, url, checks}` first, else `{"kind": "branch", name}`. |
| `todo` | Open, no such link, and both the pull requests and the branches were read whole. |
| `unknown` | Open with no link found while pull requests or branches were cut by a limit; or a state the adapter does not recognise. |
| `done` | Closed. (Only open issues are listed, so the lists show none; the roadmap counts them.) |

A pull request **closes** an issue when its description has `close`,
`closes`, `closed`, `fix`, `fixes`, `fixed`, `resolve`, `resolves` or
`resolved`, in any case, then an optional `:`, then `#N`. A mention
(`see #12`) and another repository's issue (`fixes owner/name#3`) are not
links. A branch **names** an issue when a part of its name between `/`
is the number followed by a word of the issue's title, as a code host
names the branch it makes for an issue (`12-dark-mode` or
`feat/12_dark_mode` for "Dark mode"), or says the number outright:
`issue-12`, `issues-12`, `gh-12`, or `issue/12-anything`. A number alone
is not a link: `release/12-0` and `12-roadmap` name no issue.

**Checks of a pull request** (`checks`):

| State | When |
|---|---|
| `failing` | Any result failed, was cancelled, timed out or needs an action. Known even when other results were not read. |
| `unknown` | Otherwise, when a result is not recognised, not every result was read, the host could not be asked, or the pull request is beyond the number whose checks are read. |
| `running` | Otherwise, when a result is queued or in progress. |
| `passing` | Every result was read and passed, or was skipped or neutral. |
| `none` | The host says the commit has no checks at all. |

On GitHub both check runs and commit statuses are read and joined by the
same order.

**Roadmap.** The open milestones: the one due first, then, among those
without a date, the lowest title read as a version (`0.9` before `0.12`, a
leading `v` ignored). A milestone with every issue done is **completed**,
even when the host still has it open, and is not current. The first open one
that is not complete is the **current** milestone. When none is current, the
project's line names its newest published release and how many issues are in
progress.

**Progress of a milestone.** `done` out of `done + open`, issues only.
`open` is how many issues of the project's own list of open issues carry
the milestone, so the number agrees with the lists beside it. `done` is
the milestone's closed issues, without those closed as "not planned" or as
a duplicate (Forgejo and Gitea have no such reason: every closed issue is
done). The host's own `open_issues` and `closed_issues` of a milestone are
never used: they count pull requests too. A milestone whose done issues
were not read (`done` is `null`), or a project whose open issues were cut
(`open` is `null`), has no progress.

**Waiting for the owner.** An open issue with the decision label, compared
without the blanks around it and without regard to case, in any alphabet
(`DECISÃO` is `decisão`).

**Partial and stale.** `partial` lists which of `milestones`, `issues`,
`pulls`, `branches`, `releases` were cut by a page limit or left out for
being too long, and `decisions` when even the issues with the decision
label were not all read. `stale` is set, with the reason, when the answer
is an older reading: the host could not be asked, or the reading is due
and is being read again behind. `read_at` is when it was read, in seconds
since 1970. Nothing reads projects on a clock, so the first visit after a
long while shows an older reading, marked, and the next one the new. On the
screens, a count that a cut list may make short is "at least", a line says
"read in part" and "as read at" with the time, and the state is never
"all good".

## Limits

| | `github` | `forgejo` |
|---|---|---|
| Page size | 100 | 50 |
| Open milestones | 2 pages (200), due first | 4 pages (200) |
| Milestones whose done issues are counted | 3 with a token, 1 without; 2 pages (200) of closed issues each | 3, by the list's length |
| Open issues | 3 pages (300, pull requests included) | 6 pages (300) |
| Open pull requests | 1 page (100) | 2 pages (100) |
| Branches | 3 pages (300) | 6 pages (300) |
| Pull requests whose checks are read | 10 with a token, 2 without, most recently updated first | 10 |
| Issues with the decision label, when the open issues were cut | 3 pages (300) | 3 pages (150) for each way the repository writes the label |
| A reading is kept for | 2 minutes with a token; without, 12 minutes for each repository read from that host without a token over every service, 20 at least | 2 minutes |
| First wait after a failed reading | 1 minute with a token, 10 without | 1 minute |
| Requests to the host at the same time, over every service of that scheme, host and port | 4 | 4 |
| One whole reading | 45 seconds | 45 seconds |
| One answer | 4 MiB | 4 MiB |

When the open issues are cut, the ones with the decision label are asked
for on their own, so what waits for the owner is not hidden by a long
backlog. GitHub compares a label's name without regard to case. Forgejo and
Gitea compare it exactly, so the repository's labels are listed first and
the label is asked for in every case the repository writes it, and as
configured too (for a label of the organisation). A label with a comma is
refused in the configuration.

- **Waiting.** Only the first reading of a repository is waited for, at
  most `[http] timeout_seconds`; it goes on in a task of its own and is
  kept, so the next visit shows it. After that a reading that is due is
  served, marked as an older reading with when it was read, and read
  again behind.
- **Without a token on GitHub.** A reading costs ten requests when each
  list fits one page, of the sixty an hour GitHub allows an address, and an
  unchanged answer counts too. Keeping a reading twelve minutes for each
  repository of the service keeps all of them at about fifty an hour.
- **A page too long.** An answer is read up to 4 MiB. A page of a list
  longer than that is asked for again from the start of the list in pages
  a quarter of the size, down to five items (once only on GitHub without a
  token). What still does not fit is left out, as are releases too long at
  five items, and the project is `partial` for that list; checks too long
  are `unknown`.
- **`ETag`.** Every answer is cut down to the fields that are read. Those
  that carry an `ETag` are kept in memory, at most 4 MiB in all and 512 KiB
  each, the oldest leaving first, and asked again with `If-None-Match`; a
  `304` is served from memory.
- **Rate limits.** On `429`, or `403` with `Retry-After` or
  `X-RateLimit-Remaining: 0`, the host is not asked again until the time it
  gives (`Retry-After`, or `X-RateLimit-Reset`; ten minutes when it gives
  none, at most six hours). The same when a successful answer says no
  request is left. Meanwhile the last reading is served with `stale`; with
  no reading yet, the project fails with that reason.
- **Failures.** A reading that failed is tried again after its first wait
  (above), doubled for each failure in a row, at most an hour; a reading
  that works starts it over. A repository that is not there costs a few
  requests an hour, not a few a minute. One project failing does not hide
  the others, and an error about the token file never says where it is.
- A next page is always asked at the service's own address, by page number;
  an address in a `Link` header is never followed.

## Who reads it

Viewers and operators. A member reads it only when a declared section with
id `projects` has an `audience` and readers that admit them
([configuration](configuration.md#sections)); otherwise every route answers
`404`. A machine never. An agent's credential reads it as its role allows.
An installed app granted `projects` reads the same view.

## Where it shows

| Front end | Where |
|---|---|
| Web | `/code` and `/projects` (the projects tab of Code), `/projects/{service}/{owner}/{name}`, and before the apps of a declared section with id `projects` |
| API | `GET /api/v1/projects`, `GET /api/v1/projects/{service}/{owner}/{name}` (JSON); `GET /api/v1/projects/ui`, `GET /api/v1/ui/code`, and `POST /api/v1/ui/open` with `{"kind": "project", "project": "service/owner/name"}` or `{"kind": "code", "tab": "projects"}` (screens) |
| MCP | the read tool `projects`, with an optional `project` |
| Command line | `paapeos projects`, `paapeos projects show <service/owner/name>`, both with `--json` |
| Terminal interface | module **code**, its projects tab |

## `GET /api/v1/projects`

```json
{
  "projects": [
    {
      "id": "hub/example/site",
      "host": "GitHub",
      "repository": "example/site",
      "decision_label": "needs-decision",
      "project": {
        "state": "ready",
        "data": {
          "repository": "example/site",
          "url": "https://github.com/example/site",
          "roadmap": [
            { "title": "0.12", "url": "https://github.com/example/site/milestone/3",
              "state": "open", "open": 3, "done": 3, "due": "2027-01-15T08:00:00Z" }
          ],
          "tasks": [
            { "number": 21, "title": "Which licence for the artwork?",
              "url": "https://github.com/example/site/issues/21", "state": "open",
              "labels": ["needs-decision", "question"], "milestone": "0.12",
              "stage": "todo", "work": null, "waiting": true },
            { "number": 18, "title": "Dark mode",
              "url": "https://github.com/example/site/issues/18", "state": "open",
              "labels": ["enhancement"], "milestone": "0.12",
              "stage": "in_progress",
              "work": { "kind": "pull", "number": 30,
                        "url": "https://github.com/example/site/pull/30", "checks": "passing" },
              "waiting": false }
          ],
          "pulls": [
            { "number": 30, "title": "Dark mode, first pass",
              "url": "https://github.com/example/site/pull/30", "branch": "dark-mode",
              "draft": false, "closes": [18], "checks": "passing" }
          ],
          "releases": [
            { "tag": "v0.11.0", "name": null,
              "url": "https://github.com/example/site/releases/tag/v0.11.0",
              "published": "2026-12-01T10:00:00Z", "prerelease": false }
          ],
          "partial": [],
          "read_at": 1797501600,
          "stale": null
        }
      }
    }
  ]
}
```

`project` is a section as everywhere in the API: `ready` with `data`,
`failed` with the reason and its kind, or `not_configured`. A client reads a
`stage`, a `checks` or a `state` it does not know as `unknown`.

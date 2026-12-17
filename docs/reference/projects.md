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
| Milestones | title, state, open and closed issue counts, due date, address | all, open and closed |
| Issues | number, title, state, labels, milestone, address | the open ones; pull requests are not issues |
| Pull requests | number, title, draft, branch, description, newest commit | the open ones; the description is only searched for closing words |
| Checks | every check run and commit status of a pull request's newest commit | one state per pull request |
| Branches | name | all but the default branch |
| Releases | tag, name, date, pre-release, address | the five newest published ones; drafts are left out |

Titles, labels, names and descriptions are text from the host: untrusted
everywhere, drawn as text and never as markup. An address is kept only when
it is `http` or `https`.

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
starts with the number (`12-title`, `feat/12_title`) or says `issue-12`,
`issues-12` or `gh-12`.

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

**Roadmap.** Open milestones first: the one due first, then, among those
without a date, the lowest title read as a version (`0.9` before `0.12`, a
leading `v` ignored). Then closed ones, highest version first. The first
open one is the **current** milestone. Progress is `closed` out of
`open + closed` as the host counts them; a milestone without both counts
has no progress.

**Waiting for the owner.** An open issue with the decision label.

**Partial and stale.** `partial` lists which of `milestones`, `issues`,
`pulls`, `branches` were cut by a page limit. `stale` is set, with the
reason, when the answer is an older reading; `read_at` is when it was read,
in seconds since 1970.

## Limits

| | `github` | `forgejo` |
|---|---|---|
| Page size | 100 | 50 |
| Milestones | 2 pages (200) | 4 pages (200) |
| Open issues | 3 pages (300, pull requests included) | 6 pages (300) |
| Open pull requests | 1 page (100) | 2 pages (100) |
| Branches | 3 pages (300) | 6 pages (300) |
| Pull requests whose checks are read | 10 with a token, 3 without, most recently updated first | 10 |
| A reading is served again for | 2 minutes with a token, 20 without | 2 minutes |
| One whole reading | 45 seconds | 45 seconds |
| One answer | 4 MiB | 4 MiB |

When the open issues are cut, the ones with the decision label are asked on
their own (one more page), so what waits for the owner is still complete up
to 100 issues.

- **Waiting.** A screen waits for a reading at most `[http]
  timeout_seconds`. The reading goes on in a task of its own and is kept:
  the next visit shows it.
- **`ETag`.** Every answer that carries one is kept in memory (at most 512)
  and asked again with `If-None-Match`; a `304` is served from memory.
- **Rate limits.** On `429`, or `403` with `Retry-After` or
  `X-RateLimit-Remaining: 0`, the host is not asked again until the time it
  gives (`Retry-After`, or `X-RateLimit-Reset`; ten minutes when it gives
  none, at most six hours). The same when a successful answer says no
  request is left. Meanwhile the last reading is served with `stale`; with
  no reading yet, the project fails with that reason.
- **Failures.** A reading that failed is not tried again for 30 seconds.
  One project failing does not hide the others.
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
| Web | `/projects`, `/projects/{service}/{owner}/{name}`, and before the apps of a declared section with id `projects` |
| API | `GET /api/v1/projects`, `GET /api/v1/projects/{service}/{owner}/{name}` (JSON); `GET /api/v1/projects/ui` and `POST /api/v1/ui/open` with `{"kind": "project", "project": "service/owner/name"}` (screens) |
| MCP | the read tool `projects`, with an optional `project` |
| Command line | `paapeos projects`, `paapeos projects show <service/owner/name>`, both with `--json` |
| Terminal interface | the **projects** tab |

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
          "description": "The site of the example project",
          "roadmap": [
            { "title": "0.12", "url": "https://github.com/example/site/milestone/3",
              "state": "open", "open": 5, "closed": 3, "due": "2027-01-15T08:00:00Z" }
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

# 37. Projects: progress read from where the work already lives

Date: 2026-12-17. Status: proposed.

## Context

Whoever owns a project wants to know how it is going without asking anyone:
what the next version still needs, what is being worked on, whether the
open pull requests pass their tests, what was released, and above all what
is stopped waiting for a decision of theirs. That information already
exists, kept by the people who do the work, in the code host: milestones,
issues, pull requests, branches, check results and releases.

The premises bound how paapeOS may show it:

- **Agnostic.** The core names no code host. GitHub, Forgejo and Gitea are
  adapters behind a port; another host is another adapter.
- **Nothing mocked, and "not known" is never "done".** A list cut by a
  limit, a check whose result could not be read and a state the adapter
  does not recognise are said as such.
- **Nothing private.** A public repository needs no credential. A token is
  only ever read from a file the operator keeps.
- **The shell holds no logic.** Every front end draws the same blocks.
- A code host is on the internet, limits how often it is asked, and may be
  slow. A screen must not wait for it, and paapeOS must not be the client
  that gets an address blocked.

## Decision

1. **paapeOS keeps no tasks.** There is no task, board or roadmap type of
   its own, nothing is stored, and nothing is written to a host. The
   Projects section is a reading of what the host holds; what is wrong
   there is fixed there. Version 0.12 only reads.
2. **A neutral port.** `paapeos_core::projects::ProjectSource` answers, for
   one repository, a `ProjectRead`: milestones (title, state, how many
   issues are open and closed, when due), open issues (number, title,
   labels, milestone), open pull requests (branch, draft, the issues its
   text closes, the state of its checks), branch names and the newest
   releases. Every list says whether it is `complete`. A new capability,
   `projects`, names it in the registry.
3. **The rules are pure, in the core.** An adapter only translates;
   `Project::from_read` derives the rest, so two hosts cannot disagree:
   - A **project** is one repository. Its **roadmap** is its milestones;
     how much is left is the host's own count of open and closed issues. A
     milestone whose counts were not read has no progress, never "all
     done". The **current** milestone is the open one due first, then the
     first by name read as a version (`0.9` before `0.12`).
   - An open issue is **in progress** when an open pull request says it
     closes it (`closes`, `fixes`, `resolves` and their forms, followed by
     `#N`) or a branch names it (`12-title`, `feat/12-title`,
     `issue-12`); otherwise it is **to do**. When the pull requests or the
     branches were not all read, an issue with no link found is
     **not known**, not "to do". A closed issue is **done**; a state the
     adapter does not recognise is **not known**.
   - A pull request's **checks** are `failing` when any result failed;
     else `unknown` when any result is not recognised or not all results
     were read; else `running` when any is pending; else `passing`; `none`
     when the host says there are no checks at all. Only then is a pull
     request shown as passing.
   - What **waits for the owner** is an open issue carrying the decision
     label, `needs-decision` unless the service's `options.decision_label`
     says otherwise, compared without regard to case. A label is something
     every host has, anyone working on the project can set, and it is
     visible where the work is discussed. When the list of open issues is
     cut by the page limit, the adapter asks for the labelled ones on
     their own, so a decision is never hidden by a long backlog.
4. **Two first adapters.** `github` (the REST API, `https://api.github.com`
   unless `url` says otherwise, for GitHub Enterprise) and `forgejo`
   (Forgejo and Gitea, which already lists repositories for the Code
   module and now also provides `projects` when `options.repositories`
   names some). Both take `options.repositories = ["owner/name", ...]`:
   the owner chooses what is a project; nothing is discovered. A public
   repository on GitHub is read with no token. A token comes only from
   `token_file`, read at each refresh.
5. **Bounded, cached, polite.** Each list is read up to a fixed number of
   pages; checks are read for the most recently updated pull requests up
   to a fixed number, the rest are `unknown`. A whole refresh of one
   repository has a deadline. A reading is kept in memory and served again
   for a few minutes (longer without a token, since GitHub then allows 60
   requests an hour); it is refreshed in a task of its own, so a screen
   that gave up waiting does not lose the work. Every answer with an
   `ETag` is kept and asked again with `If-None-Match`. When a host limits
   the rate (`429`, or `403` with the limit's headers), that host is not
   asked again until the time it gives, and the last reading is served,
   marked as older with when it was read. Nothing is written to disk.
6. **One screen, disclosed in steps.** The first screen is one sentence
   ("2 things are waiting for you"), what waits for the owner, and one
   line per project ("0.12: 3 of 8 done, 1 waiting for you"). Everything
   else (roadmap, in progress, to do, pull requests with their checks,
   releases) is one project's place, `Target::Project`, opened from its
   line. The screens are built in `paapeos-app` from the generic blocks
   (ADR 19); the web pages, `GET /api/v1/projects` and
   `/api/v1/projects/ui`, `POST /api/v1/ui/open`, the MCP read tool
   `projects`, `paapeos projects` and a tab of the terminal interface show
   the same thing. A declared section whose id is `projects` leads with
   it, as `games` and `updates` do (ADR 26).
7. **Who reads it.** Viewers and operators, as the Code module. A member
   only through a declared `projects` section whose audience and readers
   admit them: it becomes one of the household's shared sections (ADR 31),
   decided in the use case. Projects are not sensitive in the sense of ADR
   25; an agent's credential reads them like a viewer. Titles and labels
   come from the host and are untrusted text everywhere.

## Consequences

- The owner sees progress without anyone reporting it, and the people who
  work on a project keep one place to maintain. A project with no
  milestones or no labels shows less; paapeOS does not invent structure.
- "Waiting for you" depends on a convention (a label). It is documented in
  the how-to, and the label is configuration.
- Without a token GitHub's limit is low: a few projects fit, refreshed
  every twenty minutes, and only the three newest pull requests have their
  checks read. The screen says when a reading is older. A token lifts
  this; it needs read access only.
- A reading can be a few minutes old. The screen says when it was read.
- Links between issues and work are inferred from text and branch names. A
  pull request that names no issue leaves the issue "to do"; this is said
  in the reference.
- Adding a host is an adapter and a registry entry. No front end changes.

## Alternatives

- **A task store in paapeOS.** Rejected: a second place to keep tasks is
  the thing nobody maintains, and it would disagree with the host.
- **GitHub Projects (boards) or the GraphQL API.** Boards are one host's
  product and need a token even for public data; the linked-issue fields
  exist only in GraphQL. Milestones, labels and text links exist on every
  host and are read without a credential.
- **Webhooks instead of polling.** They need the server to be reachable
  from the host, which a house's server usually is not, and a secret per
  repository. Polling with `ETag` and a pause is enough for a screen read a
  few times a day.
- **Reusing `CodeProvider`.** It lists the repositories of a server for the
  Code module. A project is a chosen repository read in depth; one port
  for both would make every code host adapter answer for issues.
- **Discovering every repository of an account.** Rejected: most
  repositories are not projects someone follows, and each one costs
  requests against the limit.
- **Deciding "in progress" from assignees or a label.** Assignment says who
  may work on something, not that work exists; a branch or a pull request
  is evidence.

# How to follow your projects

The Projects section answers, without asking anyone: what does the next
version still need, what is being worked on, do the open pull requests pass
their tests, what was released, and what is stopped waiting for you. paapeOS
reads it from the code host where the work already lives (GitHub, Forgejo
or Gitea) and keeps no tasks of its own. The decision behind it is
[ADR 37](../adr/0037-projects.md); every field and limit is in
[the reference](../reference/projects.md).

## Before you start

- You know which repositories are projects you follow, as `owner/name`.
- For a private repository, or more than a few public ones on GitHub, you
  have a read-only token (step 2).

## 1. Name the repositories

A public repository on GitHub needs nothing else:

```toml
[[services]]
id = "hub"
adapter = "github"

[services.options]
repositories = ["example/site", "example/docs"]
```

On your own Forgejo or Gitea, add the same option to its service (the one
that already lists repositories for the Code module, if you have it):

```toml
[[services]]
id = "git"
adapter = "forgejo"
url = "https://git.example.org"
token_file = "/etc/paapeos/forgejo-token"

[services.options]
repositories = ["ana/site"]
```

Check the file and restart:

```sh
paaped --check --config /etc/paapeos/config.toml
```

## 2. Add a token, when you need one

Without a token GitHub answers 60 requests an hour for your address. So
that every project you name fits in that, each is read again every twelve
minutes times the number of repositories of the service (twenty minutes at
least: an hour for five), with the checks of the two newest pull requests
and the progress of the current milestone only. With a token a project is
read every two minutes, the ten newest pull requests have their checks
read, and three milestones their progress.

On GitHub, create a fine-grained personal access token limited to the
repositories you named, with **read-only** access to Metadata, Issues, Pull
requests, Contents, Commit statuses and Checks. On Forgejo or Gitea, create
an access token with read access to repositories and issues. Keep it in a
file only paapeOS can read:

```sh
sudo install -m 600 /dev/null /etc/paapeos/github-token
sudo sh -c "printf '%s' 'PASTE-THE-TOKEN' > /etc/paapeos/github-token"
```

```toml
[[services]]
id = "hub"
adapter = "github"
token_file = "/etc/paapeos/github-token"
```

The token is read from the file at each reading, so a new one is picked up
without a restart. paapeOS never writes to the host.

## 3. Show the section

Declare a section whose id is `projects`:

```toml
[[sections]]
id = "projects"
icon = "projects"
order = 45
names = { en = "Projects", es = "Proyectos", pt = "Projetos" }
```

Viewers and operators see it. For someone of the household who is a member,
add `audience = "member"`, and `[sections.readers]` to name who, as for the
home and the games ([give users access](open-the-household-to-its-people.md)).

The same screen is at `/projects`, `paapeos projects`, the Projects tab of
`paapeos tui`, `GET /api/v1/projects` and, for an agent, the MCP tool
`projects`.

## 4. Mark what waits for you

paapeOS cannot guess that something is stopped until you decide. Whoever
works on the project says so with a label on the issue: `needs-decision`.
Create that label once in each repository. Every open issue that carries it
shows at the top of the first screen, under "Waiting for you", with a link
to the issue; remove the label (or close the issue) once you answered.

To use another label, name it on the service:

```toml
[services.options]
repositories = ["example/site"]
decision_label = "for-the-owner"
```

## Reading the screen

The first screen is short on purpose: one sentence, what waits for you, and
one line per project, such as `0.12: 3 of 8 done, 1 waiting for you`. Open a
project for the rest.

- **The line** counts the issues of the current milestone: the open
  milestone due first that still has issues to do, or the lowest version
  when none has a date. Give your milestones a due date to choose. A
  milestone with everything done says "Completed" and is not current, even
  if the host keeps it open. Pull requests in the milestone are not counted,
  and an issue closed as "not planned" is not done, so the number can differ
  from the one on the host's own milestone page. With no current milestone,
  the line names the newest published release and what is in progress.
- **In progress** means an open pull request says it closes the issue
  (`Closes #12` in its description) or a branch is named for it: the
  number then a word of its title, as the host names the branch it makes
  from the issue (`12-dark-mode` for "Dark mode"), or `issue-12`. An issue
  someone works on with neither shows as "to do": link the work and it
  moves.
- **Checks** say `passing` only when every check of the pull request's
  newest commit was read and passed.
- **Not known** is said whenever something was not read: a list longer than
  the limits, checks that could not be asked, a milestone whose done
  issues were not counted. It is never shown as done.
- **"At least", "read in part", "as read at"** mean a list was longer than
  paapeOS reads, or you are looking at an earlier reading: the host could
  not be asked, or the reading was due and is being read again while you
  look (open the screen again for the new one). The first screen is then
  never shown as all good.

## When something is wrong

| The screen says | What to do |
|---|---|
| Not configured, with a snippet | No service names `options.repositories`: step 1. |
| `github: HTTP 404` on a project | The repository's name is wrong, or it is private and there is no token, or the token cannot read it. It is tried again less and less often, up to once an hour; restart paapeOS after fixing the configuration. |
| `HTTP 401` or `HTTP 403` | The token is wrong or expired. Replace the file's content. |
| "as read at", "the host limits how often it is asked" | The host's rate limit was reached. paapeOS waits until the time the host gives and shows the last reading. Add a token, or name fewer repositories. |
| `timed out` on the first visit | The host was slow. The reading goes on by itself: open the screen again. |
| An issue is "to do" though someone works on it | No pull request closes it and no branch is named for it. |
| `options.decision_label must be one label's name ... without a comma` | A host separates labels by commas, so a label with one cannot be asked for. Use another label. |

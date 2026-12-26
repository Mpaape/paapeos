# How to set up personal sections

A personal section shows data about your own life next to the homelab:
your money, your health, what you read, your news. Each one is a section
you declare, with what it shows and who may see it. The decision behind it
is [ADR 25](../adr/0025-personal-modules.md).

| Section shows | Capability | Adapter | Sensitive |
|---|---|---|---|
| Accounts and balances | `finance` | `firefly-iii` | yes |
| Body weight and workouts | `fitness` | `wger` | yes |
| Books, comics and manga in progress | `reading` | `kavita` | no |
| Unread news from your feeds | `news` | `miniflux` | no |

A **sensitive** section admits nobody until you name who may see it, is
never shown to someone who did not sign in, and never reaches an agent
unless you say so.

## Before you start

- paapeOS signs people in (`[auth] mode = "token"`, or single sign-on). On
  a server without sign-in a sensitive section is never shown.
- You know the name each person signs in with: an API token's `name`, or
  the name your identity provider gives them (`paapeos whoami` prints it).

## 1. Add the service

Create a Personal Access Token in Firefly III (Options, Profile, OAuth,
Personal Access Tokens) and keep it in a file only paapeOS can read:

```sh
sudo install -m 600 /dev/null /etc/paapeos/firefly-token
sudo sh -c "printf '%s' 'PASTE-THE-TOKEN' > /etc/paapeos/firefly-token"
```

Then add the service:

```toml
[[services]]
id = "money"
adapter = "firefly-iii"
url = "http://finance.example.internal:8080"
token_file = "/etc/paapeos/firefly-token"
```

A health section works the same way, with a wger permanent API key (User
settings, API key):

```toml
[[services]]
id = "health"
adapter = "wger"
url = "http://health.example.internal:8000"
token_file = "/etc/paapeos/wger-key"
```

A library uses the auth key of a Kavita user (User settings); it shows what
that user reads:

```toml
[[services]]
id = "books"
adapter = "kavita"
url = "http://books.example.internal:5000"
token_file = "/etc/paapeos/kavita-key"
```

News uses a Miniflux API key (Settings, API Keys):

```toml
[[services]]
id = "news"
adapter = "miniflux"
url = "http://news.example.internal:8080"
health_path = "/healthcheck"
token_file = "/etc/paapeos/miniflux-key"
```

## 2. Declare the section and who may see it

```toml
[[sections]]
id = "money"
icon = "wallet"
order = 35
names = { en = "Money", es = "Dinero", pt = "Dinheiro" }
shows = "finance"

[sections.readers]
people = ["alice"]
```

| Key | What it does |
|---|---|
| `people` | The people who may read it, by the name they sign in with. |
| `roles` | `["member"]` lets everyone signed in read it, the household too; `["viewer"]` viewers and operators; `["operator"]` only operators. |
| `agents` | `true` lets an agent read it over MCP, with the token of someone the section admits. `false` by default. |

For health, the same with `id = "health"`, `icon = "heart"` and
`shows = "fitness"`: it shows your newest weight first, then your weighings
and workouts (never their notes).

What a richer health screen (PaapeFit, the name chosen for the health app) could show (planned against done, zones,
readiness) is written down as
[inspiration](../explanation/paapefit-inspiration.md); it is not built.

A library section (`shows = "reading"`) shows the title you read last
first, then what is in progress and the libraries; a news section
(`shows = "news"`) shows how many entries are unread first, then the
newest of them and the feeds. Neither is sensitive:
without `[sections.readers]` everyone the section's `audience` lets in reads
it, as the built-in modules, and agents may read it over MCP; write the
table to narrow it.

Without `[sections.readers]`, a finance or health section admits nobody.
When the table is there, it is the whole rule: what it leaves out is not
granted. The section's `audience` (`"viewer"` when absent) still applies
first: for someone of the household with the `member` role, write
`audience = "member"` on the section and name them in `readers.people`.

Check the file and restart:

```sh
paaped --config /etc/paapeos/config.toml --check
```

## 3. See it

| Where | How |
|---|---|
| Web | The section in the navigation, for the people it admits: the total first, then the accounts. |
| Command line | `paapeos sections money`; `paapeos sections money --data` prints the JSON. |
| Terminal interface | `paapeos tui`: a tab after the modules. |
| API | `GET /api/v1/sections/money/screen` (blocks) and `/data` (JSON, amounts as text such as `"1234.56"`). |
| Agents | The MCP tool `section_data` with `{"section": "money"}`, only with `agents = true`. Never in `/context.md`. |

Someone the section does not admit does not see it in the navigation, and
its address answers `404`, as for a section that does not exist.

## What paapeOS never does with it

- It never writes an amount, an account's name, a weight or an answer of a
  service to a log or to the audit log, and an error says only what went wrong
  (`firefly-iii: HTTP 401`).
- It never adds amounts of two currencies, and never rounds the value: a
  screen rounds only the text it shows, to the currency's places.
- It never lets an installed app read it, whatever the app was granted.
- It only reads: nothing in Firefly III or wger is changed.

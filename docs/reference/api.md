# HTTP API reference

Every route the server answers, from the route catalog
(`paapeos_web::routes::catalog`) and kept in step with it by a test
(`crates/paapeos-web/tests/api_reference.rs`): a route that is added or
removed, or whose kind or access rule changes, fails the build until this
page says so. The same table, as JSON, is served at `GET /api/v1/routes`.

paapeOS answers four kinds of client from one process:

| Client | Entry | Format |
|---|---|---|
| People | pages such as `/` and `/infra` | HTML; no script but the service worker |
| Native clients and scripts | `/api/v1/*` | JSON |
| Other front ends (phone, TV, desktop, the terminal) | `/api/v1/ui/{module}` | JSON: the screen as generic blocks, translated |
| AI agents | `/api/v1/context` and `/mcp` | Markdown, Model Context Protocol ([MCP reference](mcp.md)) |

Reading is open by default; `[auth] mode = "token"` puts every route that is
not `public` behind a token. Routes that change something (`act`) always
need a token or a session, and the use case checks the role and audits.

## Routes

**Kind** says what the route is for. **Access** says who may call it:

| Access | Open mode | Token mode |
|---|---|---|
| `public` | anyone | anyone |
| `read` | anyone | a token or a session |
| `act` | a token or a session | a token or a session |
| `machine` | nobody (the pool is off) | a machine of the pool, with its own credential |
| `app` | an installed app, with its own secret | an installed app, with its own secret |

Whether the caller may carry out an action (the `operator` role) is decided
by the action itself, which records the refusal.

### Native media playback

The media catalogue requires a signed-in person or their program: a viewer
or an operator reads every source the [access rules](configuration.md#access)
leave them, a member only those a rule grants them to read.
`GET /api/v1/media/catalog` lists the configured direct-play
sources and their libraries. Each source says in `plays_here` whether
paapeOS can play its titles itself; when `false` (a Jellyfin) they play only
in that server's own application, `play` below refuses them, and no client
offers to play them here. A server that does not send it plays them.
`GET /api/v1/media/catalog/{source}/{library}` returns `items` with opaque
ids and titles, and `next_offset` if another page is available. It accepts
`offset` and `limit` (at most 100).

To open an item, an approved device sends `POST
/api/v1/media/catalog/{source}/play` with `{"library":"…","item":"…"}` and
its device bearer credential. The answer contains a relative `path`, a
`cookie` of the form `paapeos_media=…`, and `expires_in` in seconds. Pass that
cookie to the native player over HTTPS. The stream path accepts a single
byte range, including suffix and open-ended ranges, and returns `206` or
`416` as appropriate. Its route is public at the ordinary API guard so
that a native player does not need the device bearer credential; only the
separate playback cookie grants access to that one stream. The cookie
expires after at most four hours, and stops authorizing bytes when the
device session ends or another playback is started by the same device. A
change of settings ends it only when it concerns the entry of the source, the
person, or a rule of access that names either.
The source's credentials stay on the server. The initial implementation
supports direct play of supported movie and episode files from Plex.

### The catalogue a television draws

Beside the flat catalogue above, five routes answer what a screen of
pictures needs ([ADR 48](../adr/0048-media-direct-play.md#the-catalogues-shape)).
They admit the same callers, and a member sees only the sources a rule grants
them. The first adapter is Plex.

A **title** is `{"id", "kind", "title", "ids", "pictures"}`, where `kind` is
`film`, `series`, `season` or `episode`, `ids` holds `tmdb`, `tvdb` and `imdb`
(of a season or an episode, the series'), and `pictures` names those that
exist: `poster`, `backdrop`, `still`. What the source does not tell is left
out: `library`, `year`, `summary`, `minutes`, `series`, `series_id`,
`season`, `episode`, `children` (seasons of a series, episodes of a season),
`unwatched`, `watched`, `position_secs` (the point reached) and `added` (Unix
seconds).

`GET /api/v1/media/home` returns `hero` (`{"source", "title"}`: the first
title to continue, else the first added with a backdrop), `shelves` and
`sources`. A shelf is `{"id", "kind", "source", "title", "library",
"library_kind", "items", "more"}` with at most 20 titles: `continue`, `recent`
and one `library` shelf for each library that holds something. A source in
`sources` that failed has its `error`.

`GET /api/v1/media/catalog/{source}/titles/{library}` returns the films of a
film library or the series of a series library, never loose episodes, as
`items` and `next_offset` (`offset`, and `limit` at most 100, default 30).
`GET /api/v1/media/catalog/{source}/title/{item}` returns `title`, `children`
(the seasons of a series, the episodes of a season) and, for a series or a
season, `next`: the episode to watch next.

`GET /api/v1/media/catalog/{source}/picture/{item}?kind=poster&width=320`
returns the picture's bytes (JPEG, PNG or WebP, at most 2 MiB), which the
caller may keep for a day. The widths are 160, 320, 480, 1280 and 1920.
`GET /api/v1/media/catalog/{source}/pictures?kind=poster&width=320&items=a,b,c`
returns up to 24 of them as `{"pictures": [{"item", "type", "data"}],
"missing": [...]}`, `data` in base64; an item the source could not be asked
about is in neither list, to be asked again. No answer holds an address or a
token of the media server. The same route gives the pictures of titles the
house does not have, with a request manager as `source` and `movie-<id>` or
`tv-<id>` as items ([below](#pictures-of-what-the-house-does-not-have)).

### Watching in the media server's own application

paapeOS tells the application of the media server to play
([ADR 62](../adr/0062-the-house-around-the-players.md)); `play`, above, is
for a device that has no such application.

`GET /api/v1/media/players` lists, for each source of the catalogue, the
players there now and the application to open on each kind of device:

```json
{ "sources": [ { "id": "films", "name": "Films", "error": null,
  "players": [ { "id": "p1", "name": "Living room", "product": "Player for TV",
                 "platform": "tizen", "controllable": true } ],
  "apps": [ { "platform": "tizen", "id": "<application id>" } ],
  "application": "Player" } ] }
```

`application` is what the application is called on a device, whatever the
house calls the source; absent when the source does not say. `platform` is `tizen`, `android-tv`, `android`, `webos` or `desktop`, and
absent when the source does not say.

`POST /api/v1/media/catalog/{source}/watch` asks for a title:

```json
{ "item": "812", "player": "p1", "own": true, "platform": "tizen", "resume": true }
```

- `own: true`: on the caller's own device, which is about to open the
  application. It takes an approved device's credential, as `play` does,
  and `platform`; `player` is the one the device remembers, if any. Whoever
  browses the source may.
- `own: false` (the default): on the device `player` names. An operator, or
  whom a rule grants `operate` on the source.
- `resume` goes on from where the title was left; `true` when absent.

It answers `202` while the watch goes on, also when the named player is there
and took the command. `200` is a watch that ended at once: `state` is
`failed`, with its `reason`, and the application is not worth opening.

```json
{ "watch": "w_3f9a1c0d2e4b5a67", "state": "waiting",
  "app": { "platform": "tizen", "id": "<application id>" },
  "player": null, "wait_secs": 25 }
```

The server then looks once a second, for `wait_secs`. It takes the player
that was named or, for the caller's own device, the one of its platform that
appears; never one that was already there and was not named. It tells the
player to start the title and then asks the media server, for up to ten
seconds more, whether it plays there. On the caller's own device a command
that came to nothing is sent again while the time lasts, three times in all.
A newer request for the same device replaces one that still waits.

`GET /api/v1/media/watch/{id}` says where it stands, to the caller that
asked, on the device that asked; anybody else gets `404`:

```json
{ "state": "open", "player": null, "reason": "several", "players": [ ], "resume": true }
```

| `state` | Means |
|---|---|
| `waiting` | The server looks for the player, or for the title on it |
| `playing` | The media server shows the title on the player: its `id` is the one to remember. An adapter that [does not confirm](adapters.md) leaves the player's own answer |
| `open` | The person chooses in the application. `reason` is `no_player`; `several`, with the `players` to choose from, one included; or `unconfirmed`: the player took the command and nothing played |
| `failed` | `reason` is `refused` (the player did not take it) or `unreachable` (the player or the media server did not answer). Also in the answer to the request, when it failed at once |

`player` is the one the title was sent to (`id`, `name` and the application's
`product`), in every state once there is one: only `playing` says that it
plays. `resume` is what was asked, so that trying again asks the same.

Every attempt is limited and audited as `media.watch`, with ids and no title.
Watches are kept in memory for ten minutes, 64 at most. `422` is a request
that breaks a rule, or a source without players.

### Media requests

Whoever signed in can search with `GET /api/v1/media/requests/search?q=…`; a
member finds only the request services a rule grants them to read, and none
without one. A title is submitted with `POST /api/v1/media/requests/{source}`
by an operator, by whom a rule grants `operate` on that source (a member
too), or, the older way, by a viewer's explicitly
[enabled device](../how-to/try-the-tv-prototype.md). Send the
selected `id` and `kind` with `confirm: true`. For a series, say which seasons:
`all_seasons: true`, or `seasons` with a list of 1 to 100 numbers, none twice
(`400` otherwise, and for a film with either). A season that is not missing any
more is left out, and one the series does not have is `400`. Submission is
audited and rate limited. A new device session needs its own authorization.

`subtitle` is optional: the two-letter code of a language the title's own
answer (below) offers, `400` for another. It is kept with the request, and once
all that was asked for arrived one search starts, as the person who asked, for
the film or for each episode of those seasons; what comes with the language
starts none. It needs `[state] path` to outlive a restart. The answer is
`{"id":1399,"state":"requested","request":"asks/42","subtitle":"pt"}`;
`request` is left out when nothing was asked, because all of it is there or on
its way.

`GET /api/v1/media/requests/{source}/title/{item}` reads one title before it is
asked for, for whoever may search; `item` is `movie-<id>` or `tv-<id>`:

```json
{"id":1399,"kind":"tv","title":"A Series","year":"2021","summary":"","state":"partial",
 "tvdb":121361,"imdb":"tt0944947","date":"2027-01-14",
 "seasons":[{"number":1,"episodes":10,"date":"2021-01-14","state":"available"},
   {"number":2,"episodes":8,"date":"2027-01-14","state":"missing"}],
 "picture":"/api/v1/media/requests/asks/picture/tv-1399?kind=poster&width=320",
 "can_request":true,"subtitles":[{"code":"pt","name":"Portuguese"}]}
```

The `state` of a season is `available`, `partial`, `requested` or `missing`,
and only a missing one can be asked for; specials and seasons without episodes
are left out. `date` is the day the manager gives, of a film's release or of a
series' next episode: a date, never a promise. `subtitles` is there only when
the caller may ask a subtitle manager. `404` is a title that cannot be asked
for, `501` a manager that does not tell titles; `requests/search` says before
which does, with `tells_titles` in each source.

`DELETE /api/v1/media/requests/{source}/{request}` takes a request back
(`204`), and the action `media_request_cancel` does the same with
`request: "asks/42"` and `confirm: true`. Only the person who asked through
paapeOS, or an operator, and only while nothing of it arrived (`409` after
that, or once it was refused). Somebody else's request is `404`, as one that
does not exist; one nobody is known to have made is an operator's. It is audited as
`media.request.cancel`. Nothing that was downloaded is deleted, and the title
may still arrive: a media manager that was already told of it keeps looking for
it.

The action `media_request` of the [catalog](#action-catalog) asks the same way
with no device, so a button, an MCP tool and `paapeos actions run` can ask:
who may by their role or by a rule, with the same `confirm`. Its operation's
`detail` is a sentence for a person, in the caller's language ("Asked for A
Film.", or why nothing was asked), and it is audited once, as `media.request`.
`media_subtitle` does the same for [subtitles](#subtitles), and its operation
ends when the search does.

A title found, or asked for, whose poster the request manager has says in
`picture` where paapeOS serves it (below).

`GET /api/v1/media/search?q=…` is one search over what the house has and what
can be asked for, for whoever signed in (a member in their view), with the same
text rules (`400` otherwise):

```json
{"house":[{"source":"films","name":"Films",
   "items":[{"id":"123","kind":"film","title":"A Film","ids":{"tmdb":603},"pictures":["poster"]}],
   "error":null}],
 "ask":{"sources":[{"id":"asks","name":"Requests","url":null,"error":null,
   "items":[{"id":550,"kind":"movie","title":"Another Film","year":"1999","summary":"",
     "state":"available","tmdb":550,"open":{"source":"films","item":"200"},
     "picture":"/api/v1/media/requests/asks/picture/movie-550?kind=poster&width=320"}]}],
   "can_request":true}}
```

`house` has one entry for each catalogue source that searches: at most 20
films and series, each a [title](#the-catalogue-a-television-draws), opened
with its `source` and `id`; never loose episodes. A source that fails keeps its
entry with `error`, and one whose adapter does not search has none. `ask` is
the answer of `requests/search`, without the titles the house lists: the same
kind of work with the same TMDB or TVDB id, never by name alone. In both, a
match that is `available` or `partial` says in `open` which catalogue item
opens it, when a catalogue you may read has one with its id; `tmdb`, `tvdb`,
`open` and `picture` are left out when unknown. Plex and Jellyfin search and open.

`GET /api/v1/media/requests` follows the newest 50 requests of every request
manager, newest first, for whoever may search them:

```json
{"can_request":true,
 "items":[{"id":"asks/42","source":"asks","kind":"movie","title":"A Film","year":"2024",
   "state":"downloading","percent":37,"eta_secs":1260,"reason":null,"detail":null,
   "asked_by":"ana","asked_at":"2026-12-20T18:00:00Z","tmdb":603,"tvdb":null,
   "open":null,
   "picture":"/api/v1/media/requests/asks/picture/movie-603?kind=poster&width=320",
   "subtitle":{"code":"pt","state":"waiting"},"can_cancel":true}],
 "errors":[{"source":"series-manager","error":"queue unavailable"}]}
```

`state` is `asked` (waiting for approval), `approved`, `searching`,
`downloading`, `stuck`, `partial`, `available`, `declined` or `failed`. An
approved request is joined with the media managers' queues, a film by its
TMDB id and a series by its TVDB id: `downloading` with `percent` and
`eta_secs` (each `null` when not known), or `stuck` with `reason`, and the
manager's sentence in `detail`, cut before any address or path. Without an
entry it is `searching`, which only the queues that follow its kind can say:
films, or series. It stays `approved` when no such queue is configured (a
download client knows no titles) or the request manager does not give that id,
and also carries `reason` `manager_unreachable` when one of them did not answer
or holds more than 1,000 entries.
`reason` is `stalled`, `import_blocked`, `client_error`, `no_release`,
`declined` or `manager_unreachable`. `open` is
`{"source":"films","item":"123"}` when the title is `available` or `partial`
and a catalogue you may read has an item with its id, which Plex and Jellyfin answer. A source
that did not answer is listed in `errors` and the others still answer.
`picture` is `null` when the request manager has no poster. `partial` is a
request of which some arrived; one whose every season asked for is there is
`available`, whatever other seasons the series lacks.

`seasons` lists the seasons asked for, `date` is as in the title above, and
`subtitle` is the one asked for with it, `waiting` for the title, `searching`,
`found`, `not_found` (for some of it) or `failed`: that never changes the
request's own state. Each is left out when there is none. `can_cancel` says
whether the caller may take the request back now.

#### Pictures of what the house does not have

`GET /api/v1/media/requests/{source}/picture/{item}?kind=poster&width=320`
returns the picture of a title a request manager knows, with the kinds
`poster` and `backdrop`, the widths, the limits and the headers of the
[catalogue's pictures](#the-catalogue-a-television-draws). `item` is
`movie-<id>` or `tv-<id>`. paapeOS asks the request manager alone for it, never
the site the picture comes from.

It answers only for a title that a search showed the same person in the last
hour, or that is in a request they may read; any other is `404`, whether or not
the manager knows it and whoever else searched for it. `422` is a manager that
serves no pictures: the client keeps its own tile.

### Subtitles

Whoever browses media reads which subtitles a title has with
`GET /api/v1/media/subtitles`. A film is `?kind=film` with one id or more of
`tmdb`, `tvdb` and `imdb` (`tt…`); an episode is `?kind=episode` with the ids
**of its series**, `season` and `episode`. Send every id you know: a manager
looks titles up by the ones it lists, and says so in `error` when none of
them was sent.

```json
{"sources":[{"id":"subs","name":"Subtitles","known":true,
  "has":[{"code":"en","name":"English","forced":false,"hi":false}],
  "missing":[{"code":"pt","name":"Portuguese","forced":false,"hi":false}],
  "asks":[{"code":"pt","state":"searching"}],
  "can_ask":true,"error":null}]}
```

`known` is `false` when the manager does not have the title. `missing` holds
only the languages the manager's own profile wants for it; another language is
added there. `forced` subtitles translate only what is spoken in another
language, and `hi` ones are written for people who do not hear well.

`POST /api/v1/media/subtitles/{source}` takes the same fields as JSON, with
`language` (a `code` of the lists: two letters, or three) and `confirm: true`,
and answers `202` with `{"state":"searching"}`. The manager takes the best
subtitle it finds; choosing among its results is not offered. How it ended is
read in `asks`: `found`, `not_found` or `failed`, kept in memory for an hour,
the newest 64, and gone when the server restarts. A search is waited for at
most two minutes. Asking again while it goes on starts no other search and
records nothing. Who may ask is who may
[request media](#media-requests), with `operate` on the subtitle manager; each
ask and its end are audited as `media.subtitle`, by ids and never by title, and
rate limited with the caller's other actions.

### Member access

A **member** (the role below `viewer`, ADR 22) reaches only the routes the
catalog opens to members (`"members": true` in `GET /api/v1/routes`); every
other route answers a member `403`, whatever its access, so a new route is
closed to members until it says otherwise. Those routes are: `POST /logout`,
`GET /sessions`, `POST /sessions/revoke`, `GET /device`, `POST /device`,
`GET /credentials`, `POST /credentials`, `POST /credentials/revoke`,
`/api/v1/credentials` (`GET`, `POST`) and `DELETE /api/v1/credentials/{id}`
(a person's own programs, [ADR 52](../adr/0052-what-a-program-of-ones-own-reads.md)),
`GET /sections/{id}`, `GET /apps/{id}/screens/{widget}`, `GET /api/v1/whoami`, `POST /api/v1/device/approve`, `POST /api/v1/device/lookup`,
`/api/v1/device/requests` (`GET`), `/api/v1/device/requests/{id}` (`GET`, `POST`),
`POST /api/v1/device/approvals/{id}/undo`, `/api/v1/device/offer` (`POST`, `DELETE`),
`POST /sessions/approves`, `GET /api/v1/sessions`,
`DELETE /api/v1/sessions/{id}`, `GET /api/v1/ui/{module}`,
`GET /api/v1/sections`, `GET /api/v1/sections/{id}/apps`, `GET /api/v1/sections/{id}/data`, `GET /api/v1/sections/{id}/screen`,
`GET /api/v1/apps/installed/{id}/screens/{widget}`, `GET /api/v1/apps/search`,
`GET /api/v1/apps/requests`, `GET /api/v1/notifications`, `POST /api/v1/notifications/read`,
`/api/v1/notifications/subscriptions` (`GET`, `PUT`), `GET /notifications`,
`POST /api/v1/ui/open`, `POST /api/v1/commands` and `POST /mcp`; their use
cases show a member only the sections, apps, screens and tools whose
audience is `member`. The household's routes are open to members too
([ADR 31](../adr/0031-household-people.md)): the home, the games and the
projects (`/api/v1/home`, `/api/v1/games`, `/api/v1/projects` and their
screens, `404` unless the declared section `home`, `games` or `projects`
admits them; `POST /api/v1/home/actions`
for the people `[home] people` names), their own messages, study decks and
photos (`/api/v1/messages...`, `/api/v1/study...`,
`/api/v1/studio/photos...`), the places of a conversation and a deck
(`GET /messages/{inbox}/thread`, `GET /study/decks/{deck}`,
`.../manage`, `.../cards/{card}` and `.../review`), the pages of films and series (`GET /media/titles`,
`GET /media/titles/{source}/{library}` and `GET /media/title/{source}/{item}`,
over the sources of their view), the pages of the requests and of the one
search (`GET /media/requests` and `GET /media/ask`), and the routes that press a screen's buttons
(`POST /actions/command`, `POST /api/v1/actions/{id}`,
`GET /api/v1/operations/{id}`). Whose things each shows is decided in its
use case: a person's own, never anyone else's. And what a rule of access
grants them is read through `GET /api/v1/services`, `GET /api/v1/apps`, the
media catalogue (`GET /api/v1/media/catalog`,
`GET /api/v1/media/catalog/{source}/{library}`,
`POST /api/v1/media/catalog/{source}/play` and the
[five routes of the richer catalogue](#the-catalogue-a-television-draws)), its
players (`GET /api/v1/media/players`,
`POST /api/v1/media/catalog/{source}/watch` and
`GET /api/v1/media/watch/{id}`), the media requests
(`GET /api/v1/media/requests`, `GET /api/v1/media/requests/search`,
`GET /api/v1/media/requests/{source}/title/{item}`,
`GET /api/v1/media/requests/{source}/picture/{item}`,
`POST /api/v1/media/requests/{source}` and
`DELETE /api/v1/media/requests/{source}/{request}`), the one
[search](#media-requests) (`GET /api/v1/media/search`) and the subtitles
(`GET /api/v1/media/subtitles` and
`POST /api/v1/media/subtitles/{source}`): a member is answered from a
[view](../adr/0049-access-to-services.md) that holds nothing else, so without
a rule each answers as if nothing were configured. A test walks the whole catalog as a member
(`crates/paapeos-web/src/audience_tests.rs`). A machine's credential
reaches only the `machine` routes, about that machine (see
[Machine pool](#machine-pool)). An app's secret (`paapeos_app_...`) reaches
only the `app` route, and the use case decides what the app may read (see
[Apps](#apps)); on any other route, and on every route while
`[app_platform] enabled` is off, it is a bearer token that is not valid
(401 `invalid_token`), even where reading is open.

### Pages (HTML for people)

| Method | Path | Kind | Access | Summary |
|---|---|---|---|---|
| `GET` | `/` | page | read | The home of whoever is signed in: the visual shell where it is on, else the overview |
| `GET` | `/overview` | page | read | Overview: overall health and what needs attention |
| `GET` | `/apps` | page | read | Every web app, with whether it answers |
| `GET` | `/media` | page | read | Media libraries and what is playing |
| `GET` | `/code` | page | read | Code: the active projects, with the repositories in their own tab |
| `GET` | `/code/repositories` | page | read | Every repository of every code host, with a filter (?q=) |
| `GET` | `/agents` | page | read | AI agents and the workloads that run them |
| `GET` | `/infra/topology` | page | read | Lab topology, direct neighbours and SVG download |
| `GET` | `/infra` | page | read | Machines, cluster nodes and workloads |
| `GET` | `/infra/machines/{name}` | page | read | One machine against its limits, and what fills its memory (?measure=processor, memory or disk) |
| `GET` | `/workloads/{source}/{scope}/{name}` | page | read | One workload: why it is or is not running, what to do first; its logs for an operator who asks (?logs=) |
| `GET` | `/storage` | page | read | Filesystems, disks, replicated volumes and backups with their last copy |
| `GET` | `/network` | page | read | Every name, as each DNS server resolves it |
| `GET` | `/networking` | page | read | Ports, bandwidth, speed tests and network health checks |
| `GET` | `/security` | page | read | Who may reach each service, what publishes it, and the server's certificates (ADR 33) |
| `GET` | `/security/services/{id}` | page | read | One service's reach: declared, seen, each finding with its correction; forms for operators |
| `GET` | `/trust` | page | public | Trust this server: its authority, its fingerprint, the one right step for the reader's system |
| `GET` | `/trust/house.crt` | page | public | The server's authority certificate (PEM); 404 when none is known |
| `GET` | `/trust/house.mobileconfig` | page | public | A configuration profile with the server's authority, for iPhone, iPad and Mac; signed (CMS) when `[exposure] profile_certificate` is set |
| `GET` | `/network/filters/{id}` | page | read | One DNS filter: what it blocks most, its local records, its lists and its leases; forms for operators |
| `GET` | `/media/titles` | page | act | Films and series: what the caller was watching, then a row for each library (ADR 64) |
| `GET` | `/media/titles/{source}/{library}` | page | act | The films or series of one library, a page at a time (offset=) |
| `GET` | `/media/title/{source}/{item}` | page | act | One film, series, season or episode |
| `GET` | `/media/requests` | page | act | What was asked of the request managers, each followed to where it is now, under the search (ADR 64) |
| `GET` | `/media/ask` | page | act | One search over what the library has and what can be asked for, with the button that asks (q=) |
| `GET` | `/media/ask/{source}/{item}` | page | act | One title that may be asked for: its seasons and the language of a subtitle to choose, and the button that asks |
| `GET` | `/packages` | page | read | Packages and images: how much room they take, what takes it, and each repository (ADR 91) |
| `GET` | `/packages/{repository}` | page | read | One repository of packages, and with `package` one thing of it with its versions |
| `GET` | `/packages/{repository}/use` | page | read | The exact lines a device uses a repository of packages with, for each system |
| `GET` | `/projects` | page | read | Projects: one sentence, what waits for the owner, one line per project (ADR 37) |
| `GET` | `/projects/{service}/{owner}/{name}` | page | read | One project: what waits, its roadmap, what is in progress and to do, pull requests with their checks, releases |
| `GET` | `/updates` | page | read | Updates: one sentence, what is available, everything installed and whether it was checked |
| `GET` | `/updates/items/{*item}` | page | read | One item of updates: what changes, the vulnerabilities it fixes, its history and the actions |
| `GET` | `/network/firewalls/{id}` | page | read | One firewall, read only: what is open to the outside in plain words, its certificates, zones, rules, forwards and leases |
| `GET` | `/network/access/{id}` | page | read | One way into the lab from outside: whether it can work, its devices, and letting one in (operators) |
| `GET` | `/monitoring` | page | read | The last 24 hours with its failures, what needs attention, and how many health checks are in order |
| `GET` | `/monitoring/checks` | page | read | The health checks of one group (`?group=`), opened from its count |
| `GET` | `/ml` | page | read | Models served and published |
| `GET` | `/vault` | page | read | Whether the password vault answers |
| `GET` | `/services` | page | read | The service map: every registered service, what it feeds and whether it answers |
| `GET` | `/pool` | page | read | The machine pool: its machines, the capacity they offer now and the newest tasks |
| `GET` | `/pool/enrol` | page | read | Form that creates a single-use enrolment token for a machine (operators) |
| `GET` | `/pool/phone` | page | public | The page a phone's enrolment code opens (its token in the fragment): the same for everyone, with the line for the terminal app; spends and reveals nothing |
| `GET` | `/pool/tasks/new` | page | read | Form that submits a task to the pool (operators) |
| `GET` | `/studio/{part}` | page | read | One part of the Studio (photos, images, videos, games), with its details (ADR 29) |
| `GET` | `/settings` | page | act | Settings: services, network, certificates, people, communications, interface and history, changed here over the configuration file (ADR 30), and the failures reported (ADR 60) |
| `GET` | `/settings/{part}` | page | act | One part of the settings, with where each value comes from and, for operators, its forms |
| `GET` | `/settings/{part}/{item}` | page | act | One item of the settings: a service, or the form that adds one of an adapter |
| `GET` | `/pool/tasks/{id}` | page | read | One task of the pool: its attempts, how the scheduler saw each machine, its output |
| `GET` | `/files/search` | page | act | What a search of the caller's folders by name found (`?q=`, `&source=` for one of them), with the search form to go on (ADR 36) |
| `GET` | `/files/{source}` | page | act | A folder or a file of the caller's source (?path=, &offset=): its entries, or opening and downloading it (ADR 36) |
| `GET` | `/messages/{inbox}/thread` | page | act | One conversation of the caller's own inbox (?conversation=): its messages, mark read, reply (ADR 32) |
| `GET` | `/study/decks/{deck}` | page | act | One of the caller's study decks: what is due, add a card, its cards and the way to its menu (ADR 32) |
| `GET` | `/study/decks/{deck}/manage` | page | act | One of the caller's study decks in its own menu: remove it, asked first (ADR 32) |
| `GET` | `/study/decks/{deck}/cards/{card}` | page | act | One card of the caller's deck: its front and back, change it or remove it (ADR 32) |
| `GET` | `/study/decks/{deck}/review` | page | act | Review a deck one card at a time (?card= shows its answer and the grades) |
| `GET` | `/notifications` | page | act | The caller's own notifications, and the form that chooses what they are told of (ADR 63) |
| `GET` | `/outbox` | page | read | The outbox of communications (?state=): each delivery's state and why it failed; subjects and sending again for operators (ADR 32) |
| `GET` | `/sections/{id}` | page | read | A section: the apps installed in it and the widgets they place there |
| `GET` | `/apps/{id}/screens/{widget}` | page | read | A screen of an app's own (?item= names one thing of a list); 404 for an app the caller does not see (ADR 87) |
| `GET` | `/lang/{code}` | page | public | Choose the interface language (en, es, pt) and go back |
| `GET` | `/theme/{mode}` | page | public | Choose the theme (auto, light, dark) and go back |
| `GET` | `/refresh/{state}` | page | public | Turn the automatic refresh of pages on or off for this browser, and go back |
| `GET` | `/login` | page | public | Sign in (next, why; with: `device`, `server` or `token`), or the initial setup of a new server. In `oidc` mode it answers `302` at a host other than the one the provider comes back to, to the same page there. `why=prove` asks who is signed in to prove who they are, before an account is added or a program is approved as an administrator |
| `POST` | `/login` | page | public | Sign in form (name and password, or token; next, remember): sets an HttpOnly session cookie |
| `GET` | `/password` | page | act | Where a signed-in user chooses their password (ADR 89) |
| `POST` | `/password` | page | act | Keeps the new password of the signed-in user (form: csrf, current, password, next); same site only |
| `GET` | `/login/code` | page | public | Asks for the code of the authenticator app after the right password, or for a recovery code (?with=recovery) (ADR 90) |
| `POST` | `/login/code` | page | public | The code of a sign-in whose password was right (form: code, with): sets the session cookie; same site only |
| `GET` | `/second-factor` | page | act | Where a signed-in user turns their second factor on and off (ADR 90) |
| `POST` | `/second-factor` | page | act | A step of turning the second factor of the signed-in user on or off (form: csrf, step = begin, later, password, create, prove, on or off, next, username, password, code); same site only |
| `POST` | `/login/known` | page | public | The browser of a signed-out, remembered session opens it again or forgets it (form: csrf, next, forget); same site only |
| `POST` | `/logout` | page | act | Sign out form (csrf, forget): a remembered browser is signed out and kept, to come back with one button; `forget`, or any other session, ends it |
| `GET` | `/sessions` | page | act | Devices: the signed-in sessions the caller may see, to sign out or revoke |
| `GET` | `/get` | page | public | Applications: the project's own for the reader's device first, then the others (ADR 59, ADR 86); signed in, also every other program this server keeps |
| `GET` | `/get/{device}` | page | public | The steps that install the application on one kind of device: `android`, `iphone`, `tv` or `computer`; `start=1` starts the download |
| `GET` | `/get/{key}/{platform}` | page | public | The kept file of one of the project's own clients, over https only; 6 a minute and 30 an hour from one address, then `429` |
| `POST` | `/sessions/approves` | page | act | Whether this device answers the requests of others (csrf; `never` to answer none): for the browser that asks, alone |
| `POST` | `/sessions/revoke` | page | act | Revoke button of the Devices page (id, csrf); audited |
| `GET` | `/credentials` | page | act | Programs: the credentials of agents, clients and other programs, to issue and revoke (operators every one, anyone else in person their own) |
| `POST` | `/credentials` | page | act | Issue form of the Programs page (name, kind, role, expires_in_days, reads_messages, reads_photos, reads_study, reads_files, reads_apps, csrf): shows the token once; audited |
| `POST` | `/credentials/revoke` | page | act | Revoke button of the Programs page (id, csrf); audited |
| `POST` | `/login/sso` | page | public | Sign in with the identity provider (next, remember, fresh: prove at the provider again that it is you, choose: let the person choose another account there): a page that moves on there by itself (a `Refresh` header and a link, not a redirect), with PKCE, state and nonce; same site only |
| `GET` | `/login/provider/{file}` | system | public | What a page of signing in draws the provider's own button with, when it prescribes one: button.css, mark.png, font.woff2 and its licence, font-OFL.txt |
| `GET` | `/login/sso/callback` | page | public | Where the identity provider sends the browser back (state, code, iss, error): checks the ID token and opens a session |
| `POST` | `/login/sso/logout` | api | public | Back-channel logout from the identity provider (form: logout_token): ends the sessions it names |
| `GET` | `/openid/authorize` | page | public | Sign in to an [application that signs people in with paapeOS](#openid-connect-provider): a page that moves on there with a code, else to sign in or type a code first |
| `POST` | `/openid/authorize` | page | public | The same, asked with a form of the application's page |
| `GET` | `/openid/confirm` | page | public | The code of an authenticator app that such an application asks for |
| `POST` | `/openid/confirm` | page | public | That code (form: `csrf`, `code`, `with` = `recovery`): on to the application, or another one; same site only |
| `GET` | `/openid/sign-out` | page | public | Such an application sends its person here to sign out (`post_logout_redirect_uri`, `client_id`, `state`): they are asked |
| `POST` | `/openid/sign-out` | page | public | Sign out (form: `csrf`) and go on to where the application said, when it is declared; same site only |
| `GET` | `/login/continue` | page | public | Go on to an [application behind the reverse proxy](#applications-behind-the-reverse-proxy) (`to`, `try`): a page that moves on there with a ticket for whoever is signed in and granted it, else to sign in first |
| `GET` | `/login/device` | page | public | The page of a browser that waits to be let in: its verification code, looked at again until answered (`every`: the command for each kind of installation) |
| `GET` | `/login/device/state` | page | public | How the request of this browser stands, for the waiting page's script: `{"state": "waiting"}`, `quiet` (nobody answered for a minute), `answered`, `none`, or `removed` for a browser whose approval was undone |
| `POST` | `/login/administrator` | page | public | Create the first administrator (name), for the browser that `paaped approve` let in; same site only, audited |
| `POST` | `/login/device` | page | public | Ask to be let in (name, or `add` with the marker of an address shown by `/api/v1/device/offer`; next; `server` to be approved by the server's own command); `again` tells the approvers once more, `cancel` gives the request up; same site only |
| `GET` | `/device/enrol` | page | public | The page an invitation's link opens (its ticket in the fragment): the same for every invitation, with a button; spends and reveals nothing |
| `POST` | `/device/enrol` | page | public | Redeem a single-use invitation (form: ticket) for a remembered browser session; same site only, the same answer for an unknown, spent or expired ticket |
| `POST` | `/device/enrol/name` | page | public | The display name of whom a live invitation is for (form: ticket), and nothing else: `{"name": ...}`; same site only, `410` alike for an unknown, spent or expired ticket, `429` past the limit of the downloads |
| `POST` | `/device/enrol/app` | page | public | Download the kept Android application with a live invitation (form: ticket, platform), which stays good; same site only, one same page for any other ticket or when nothing is kept |
| `GET` | `/device/invite` | page | act | Invite a person's device by QR code (`for`, operators): what it does and its button; makes nothing |
| `POST` | `/device/invite` | page | act | Make a single-use invitation for a person of the roster (person, csrf) and show its QR code once, with its link for a member; audited |
| `GET` | `/device` | page | act | Approve a device: what asks to sign in, the request `code` names or the newest one (`for`, an operator letting it in for a person of the roster, ADR 44); changes nothing |
| `POST` | `/device` | page | act | Answer a request (code, csrf; `choice` or `typed` with the verification code; who: `me`, `new` or `person:<name>`; role; `term=today`; name for a program and reads_messages, reads_photos, reads_study, reads_files, reads_apps for what it reads of one's own), or `decision=deny`; one answer each, audited |
| `POST` | `/actions/restart` | page | act | Restart button of the Infra page (source, scope, kind, name, csrf); audited |
| `POST` | `/actions/command` | page | act | Any command or form of a screen (csrf, command as JSON, the form's fields; one with a file as multipart/form-data); the use case checks the role and audits |

### JSON API (clients, scripts and agents)

| Method | Path | Kind | Access | Summary |
|---|---|---|---|---|
| `GET` | `/api/v1/context` | api | read | Markdown for agents: the owner's notes, then the live state of every module |
| `GET` | `/context.md` | api | read | Same document as /api/v1/context |
| `GET` | `/api/v1/routes` | api | read | This catalog |
| `GET` | `/api/v1/version` | api | public | Server name and version, the contract's major version (`api`), the oldest client served in full (`min_client`), the `features` and the Android client it hands out (`android`) ([compatibility](compatibility.md)) |
| `GET` | `/api/v1/schema` | api | public | JSON Schema (draft 2020-12) of the public JSON types: screens, events, sections, the error envelope |
| `GET` | `/api/v1/docs` | api | public | Every reference page compiled into this server: `{"pages": [{"slug", "title"}]}` |
| `GET` | `/api/v1/docs/{slug}` | api | public | One reference page, as Markdown; 404 with the error envelope for a page it does not have |
| `GET` | `/api/v1/failures` | api | public | What can go wrong and what to do about it, in the caller's language ([ADR 60](../adr/0060-failures-and-reports.md)): `kinds` (`kind`, `letters`, `remedies` with the one in front first, `recovers`, `title`, `text`, where `{service}` is the service's name), `statuses` (the kind of an HTTP status, by itself or by class such as `4xx`), `clients` (the letter each code begins with), the labels in `do`, `empty`, `slow`, `code`, `reports`: whether this server takes reports, `sent`: what to say once one is sent, and `version`: the server's |
| `POST` | `/api/v1/reports` | api | act | Send a report of a failure to this server ([ADR 60](../adr/0060-failures-and-reports.md)): `client`, `version`, `system`, `place`, `code`, `at`, `steps` (at most ten), `note` (at most 500 characters), `ended` (the file and line of the application's own source where it ended by itself, when it did); every person who signed in. Cleaned again here; answers `201` with `id` and `key` (`code@place`). A field over 200 bytes, or a report with no code or place, is `422`; too many at once is `429` |
| `GET` | `/api/v1/reports` | api | act | The reports of the last 30 days (at most 500), grouped by `key`, newest first: `groups` (`key`, `code`, `client`, `place`, `count`, `first`, `last`, `versions`, `systems`, `ended`, `notes` at most five, `solved`, `issue`: the address of a new issue of the project with the facts written, which the server never opens). Operators |
| `POST` | `/api/v1/reports/{key}/solved` | api | act | Mark the reports of one failure solved; a later report of it opens it again. Operators; audited as `reports.solve` |
| `GET` | `/api/v1/whoami` | api | read | Who the caller is: the access mode, and the caller's name, role and kind |
| `GET` | `/api/v1/device/requests` | api | act | What waits for the caller to answer, and what else of other devices their home shows ([below](#answering-a-request-from-the-home)); browser sessions only |
| `GET` | `/api/v1/device/requests/{id}` | api | act | One request as it would be approved with `who`, `role` and `term`, and the users and roles to choose from; browser sessions only |
| `POST` | `/api/v1/device/requests/{id}` | api | act | The one answer to a request; browser sessions only, audited |
| `POST` | `/api/v1/device/approvals/{id}/undo` | api | act | Undo an approval of the last day: its device is out, with what it approved, and the user it created when nothing else is theirs; browser sessions only, audited |
| `POST` | `/api/v1/device/offer` | api | act | Show an address for another device of the caller: `url`, `address`, `qr` and `expires_in`; browser sessions only |
| `DELETE` | `/api/v1/device/offer` | api | act | End the address the caller shows |
| `POST` | `/api/v1/device/invitations` | api | act | Invite a person ({name, role}), created when the name is new; `url` only for a member; operators, browser sessions only, audited |
| `DELETE` | `/api/v1/device/invitations/{id}` | api | act | Take back an invitation that waits; operators, browser sessions only, audited |
| `POST` | `/api/v1/device/invite` | api | act | Create a single-use device invitation with a personal operator token: of one's own ({name, role}), or of a person of the roster ({person}, ADR 44) |
| `POST` | `/api/v1/device/enrol` | api | public | Redeem a single-use invitation for a native device credential |
| `POST` | `/api/v1/device/approve` | api | act | Approve a short code with a personal API token; `reads` grants a program one's own things (ADR 52); with `person`, an operator lets it in for that person of the roster (ADR 44) |
| `POST` | `/api/v1/device/lookup` | api | act | What waits with a short code (kind, name, address, when), to see before approving it, with a personal API token ({code}) |
| `POST` | `/api/v1/device/code` | api | public | Ask to sign in from another device (RFC 8628, form: device_name): device code, user code, approval link, QR code |
| `POST` | `/api/v1/device/token` | api | public | Collect an approved device's credential (RFC 8628, form: grant_type, device_code); errors as RFC 6749 |
| `GET` | `/api/v1/settings` | api | act | The settings that can be changed here ([ADR 30](../adr/0030-settings.md)): `version`, `applied` (whether all of it is in force), `ignored` (why it is not), `left_out` (each setting that [does not fit the file](configuration.md#a-change-that-does-not-fit-the-file): `key`, `why`), `named_in_file` (for an operator person, what the file gives by name to [users made in Settings](configuration.md#names-of-users-made-in-settings): `person`, `key`, `written`), `changed` (the keys changed here), and `values`: each `key` with its `value` now, its `origin` (`default`, `file`, `here`) and the `file`'s value. Viewers and operators who signed in read general settings; `people.*` and `access.*` values are shown only to an operator person, and the key of a service that is gone only to who administers the server; never a secret |
| `GET` | `/api/v1/settings/history` | api | act | The versions of the settings kept (the last 100), newest first: `version`, `at`, `by`, `keys`; `people.*` and `access.*` keys are shown only to an operator person, and the key of a service that is gone only to who administers the server |
| `POST` | `/api/v1/session/password` | api | public | Sign in on a program with a name and a password ({name, password, device}): a credential of its own, as an approved device collects (ADR 89) |
| `POST` | `/api/v1/session/code` | api | public | The second step of that sign-in, for a user with a second factor ({ticket, code}): answers as the first (ADR 90) |
| `POST` | `/api/v1/session/application` | api | act | Go on to an [application behind the reverse proxy](#applications-behind-the-reverse-proxy) in a window of paapeOS on a person's own device (`{to, try}`): its address with a ticket |
| `GET` | `/api/v1/sessions` | api | act | Signed-in sessions: all for an operator, the caller's token's otherwise; never a secret |
| `DELETE` | `/api/v1/sessions/{id}` | api | act | Revoke one session the caller may see; audited |
| `GET` | `/api/v1/audit` | api | read | The audit log, newest first (?limit= at most 1000, ?actor= ?action= ?target= ?since= ?outcome=): who did what, when, through which front end, and how it ended |
| `GET` | `/api/v1/credentials` | api | act | Credentials of programs, newest first: name, kind, role, owner, expiry, last use; never a token (operators every one, anyone else in person their own) |
| `POST` | `/api/v1/credentials` | api | act | Issue a credential (name, kind, role up to the caller's, expires_in_days, reads): the token is answered once; audited |
| `DELETE` | `/api/v1/credentials/{id}` | api | act | Revoke a credential: its next request is refused; audited |
| `GET` | `/api/v1/history/{service}` | api | read | One service's health samples, newest first (?limit=, at most 10000) |
| `GET` | `/api/v1/actions` | api | read | The action catalog: every action this server offers now (native, and those granted to apps), with its parameters, role, confirmation, whether it is destructive and can be dry run |
| `POST` | `/api/v1/actions/{id}` | api | act | Run an action of the catalog ({arguments, dry_run?}; Idempotency-Key runs it once): answers its operation, or what a dry run would do; refusals are the error envelope |
| `GET` | `/api/v1/operations/{id}` | api | act | Where an operation of the caller stands (requested, running, succeeded, failed, refused, uncertain) |
| `POST` | `/api/v1/actions/restart` | api | act | Rolling restart of a workload ({source, scope, kind, name}; namespace still read for scope); an operator, or whom a rule lets operate the source, in an allowed scope, audited |
| `GET` | `/api/v1/workloads/{source}/{scope}/{name}` | api | read | Why a workload is or is not running: instances with phase, reason, restarts and last end, and recent events; outside text |
| `GET` | `/api/v1/workloads/{source}/{scope}/{name}/logs` | api | act | A workload's last lines (?tail=, at most 1000), bounded in bytes and time, secrets redacted; operator only, audited; outside text |
| `GET` | `/api/v1/overview` | api | read | Overall health and the list of what needs attention |
| `GET` | `/api/v1/apps` | api | read | Apps with URL, source and health; one that `[forward_auth.apps]` names also with [`sign_in`](#how-the-sign-in-of-an-application-stands) |
| `GET` | `/api/v1/media` | api | read | Media servers: libraries and current playback |
| `GET` | `/api/v1/media/requests/search` | api | act | Find films and series that may be requested |
| `GET` | `/api/v1/media/requests` | api | act | The newest media requests, each followed to where it is now |
| `GET` | `/api/v1/media/search` | api | act | Find films and series in the library's catalogues and among those that may be requested |
| `POST` | `/api/v1/media/requests/{source}` | api | act | Submit one confirmed media request |
| `GET` | `/api/v1/media/requests/{source}/title/{item}` | api | act | One title that may be requested, with its seasons and the languages of a subtitle |
| `DELETE` | `/api/v1/media/requests/{source}/{request}` | api | act | Take a media request back, before anything of it arrived |
| `GET` | `/api/v1/media/requests/{source}/picture/{item}` | api | act | A picture of a title that may be requested or was |
| `GET` | `/api/v1/media/catalog` | api | act | Libraries available for direct playback |
| `GET` | `/api/v1/media/home` | api | act | The home screen of the media sources: continue watching, recently added and a shelf for each library |
| `GET` | `/api/v1/media/catalog/{source}/titles/{library}` | api | act | A page of the films or series of a library |
| `GET` | `/api/v1/media/catalog/{source}/title/{item}` | api | act | A title with its seasons or episodes and the next to watch |
| `GET` | `/api/v1/media/catalog/{source}/picture/{item}` | api | act | A picture of a title at a given width |
| `GET` | `/api/v1/media/catalog/{source}/pictures` | api | act | Up to 24 pictures of titles in one answer |
| `GET` | `/api/v1/media/catalog/{source}/{library}` | api | act | A page of playable media |
| `POST` | `/api/v1/media/catalog/{source}/play` | api | act | Open a direct-play stream with a device-scoped authorization |
| `GET` | `/api/v1/media/players` | api | act | The devices that can play for each media source, and its applications |
| `POST` | `/api/v1/media/catalog/{source}/watch` | api | act | Play a title in the media server's own application, on this device or another |
| `GET` | `/api/v1/media/watch/{id}` | api | act | Where a title asked for with watch stands, for whoever asked |
| `GET` | `/api/v1/media/stream/{id}` | api | public | Media bytes; requires the stream-specific authorization cookie |
| `GET` | `/api/v1/media/subtitles` | api | act | The subtitles a film or an episode has, misses and was asked for |
| `POST` | `/api/v1/media/subtitles/{source}` | api | act | Ask a subtitle manager for one subtitle |
| `GET` | `/api/v1/code` | api | read | Code hosts and their repositories |
| `GET` | `/api/v1/agents` | api | read | Agents with workload and health |
| `GET` | `/api/v1/infra/topology` | api | read | Resources, layers, observed health, connections and sources |
| `GET` | `/api/v1/ui/infra/topology` | api | read | Topology as translated tables |
| `GET` | `/api/v1/infra` | api | read | Machines, cluster nodes, workloads |
| `GET` | `/api/v1/storage` | api | read | Filesystems, pools, disks, volumes and backups with their last copy |
| `GET` | `/api/v1/network` | api | read | DNS servers and how each resolves every name |
| `GET` | `/api/v1/networking` | api | read | Probed ports and health checks, interface throughput and speed test results |
| `GET` | `/api/v1/security` | api | read | Every service's declared and seen reach, the server's certificates, what to look at |
| `GET` | `/api/v1/security/services/{id}` | api | read | One service's reach: declared, seen, routes, findings, what is not known |
| `GET` | `/api/v1/trust` | api | public | The server's authority, public data only: subject, SHA-256 fingerprint, end, PEM |
| `GET` | `/api/v1/monitoring` | api | read | What needs attention and how many health checks are in order |
| `GET` | `/api/v1/ml` | api | read | Model sources and their models |
| `GET` | `/api/v1/vault` | api | read | Vault status; never secrets |
| `GET` | `/api/v1/services` | api | read | Registered services: adapter, capabilities, modules fed, where each runs, `url` and whether it is a page (`url_is_page`), health |
| `GET` | `/api/v1/inventory` | api | read | Machines and devices as the owner declared them: address, role, hardware, how to reach each |
| `GET` | `/api/v1/adapters` | api | read | Kinds of service this build can talk to, with the options each accepts |
| `GET` | `/api/v1/ui/{module}` | api | read | One module's screen as generic blocks, translated (Accept-Language): for any front end |

### Machine pool (operators, viewers and machines)

| Method | Path | Kind | Access | Summary |
|---|---|---|---|---|
| `POST` | `/api/v1/pool/enrolments` | api | act | A single-use enrolment token for a machine to join the pool ({ttl_seconds?, note?}); operator only, audited |
| `GET` | `/api/v1/pool/machines` | api | read | Machines of the pool: what each is, connectivity, live load and free capacity |
| `GET` | `/api/v1/pool/machines/{id}` | api | read | One machine of the pool |
| `DELETE` | `/api/v1/pool/machines/{id}` | api | act | Remove a machine and revoke its credential; what it ran becomes uncertain; operator only, audited |
| `POST` | `/api/v1/pool/machines/{id}/drain` | api | act | Drain a machine ({drain: true}) or let it take work again ({drain: false}); operator only, audited |
| `PUT` | `/api/v1/pool/machines/{id}/labels` | api | act | Replace a machine's operator labels ({labels}); self.* labels come from the machine; operator only, audited |
| `POST` | `/api/v1/tasks` | api | act | Submit a task under a [pool.profiles] profile: it declares what it needs, the scheduler picks the machine; operator only, audited |
| `GET` | `/api/v1/tasks` | api | read | Tasks, newest first (?active=true, ?before=<id>, ?limit=, at most 500); sensitive values redacted |
| `GET` | `/api/v1/tasks/{id}` | api | read | One task, its attempts, and what the scheduler thought of every machine |
| `GET` | `/api/v1/tasks/{id}/logs` | api | read | A task's output, oldest first (?after_generation=&after_seq=, ?limit=, at most 1000); sensitive values redacted |
| `GET` | `/api/v1/tasks/{id}/artifacts` | api | read | The files a task's attempts left, oldest attempt first, with their size and SHA-256 (ADR 29) |
| `GET` | `/api/v1/tasks/{id}/artifacts/{generation}/{*name}` | api | read | One complete artifact, as a download |
| `POST` | `/api/v1/tasks/{id}/cancel` | api | act | Cancel a task; one that runs stops when its machine confirms; operator only, audited |
| `POST` | `/api/v1/tasks/{id}/retry` | api | act | Run again a task whose last attempt is uncertain, knowing it may run twice; operator only, audited |
| `PUT` | `/api/v1/pool/bundles/{digest}` | api | act | A piece of an input bundle, named sha256:<hex> (?offset=, &last=true with the last), at most 1 MiB; operator only, audited |
| `GET` | `/api/v1/pool/bundles` | api | read | The input bundles the server keeps, with their size and whether they are complete |
| `DELETE` | `/api/v1/pool/bundles/{digest}` | api | act | Remove an input bundle no unfinished task names; operator only, audited |
| `POST` | `/api/v1/pool/join` | api | public | A machine joins with an enrolment token and gets its own credential, shown once |
| `POST` | `/api/v1/pool/session` | api | machine | The machine's agent started: a new incarnation; what the previous start held is settled |
| `POST` | `/api/v1/pool/heartbeat` | api | machine | The machine's load and the attempts it holds; renews leases, names what to kill or cancel |
| `POST` | `/api/v1/pool/work` | api | machine | Long poll for an attempt to run on this machine (at most [pool.timing] poll_seconds) |
| `POST` | `/api/v1/pool/attempts/start` | api | machine | May the machine run the attempt it fetched now; its lease starts |
| `POST` | `/api/v1/pool/attempts/logs` | api | machine | Output of the machine's current attempt, in numbered pieces |
| `PUT` | `/api/v1/pool/attempts/artifacts` | api | machine | A piece of a file the machine's current attempt left (?task=&generation=&machine=&incarnation=&name=&offset=, &sha256= with the last), at most 1 MiB |
| `GET` | `/api/v1/pool/attempts/bundles/{digest}` | api | machine | An input bundle named by the machine's current attempt, as a download |
| `POST` | `/api/v1/pool/attempts/report` | api | machine | How the machine's current attempt ended |

### Apps, sections, events and notifications

| Method | Path | Kind | Access | Summary |
|---|---|---|---|---|
| `GET` | `/api/v1/sections` | api | read | Every section of the navigation, built-in and declared, in order |
| `GET` | `/api/v1/sections/{id}/apps` | api | read | The apps of a section and the widgets they place there, as blocks; `404` for a section the caller does not see (its audience, or its readers for a personal one) |
| `GET` | `/api/v1/sections/{id}/data` | api | read | What a personal section shows (`{"shows": "finance", "sources": [...]}`), amounts as exact decimal text; `404` for a section the caller does not see (its audience and its readers decide) or that shows nothing personal ([ADR 25](../adr/0025-personal-modules.md)) |
| `GET` | `/api/v1/sections/{id}/screen` | api | read | A section's screen as blocks, translated: what it shows first, then its apps; `404` for a section the caller does not see |
| `GET` | `/api/v1/apps/installed` | api | read | Every installed app: its manifest, state, grants and health |
| `POST` | `/api/v1/apps/installed` | api | act | Install an app (endpoint or manifest, grants); operators; audited; answers its secret once |
| `GET` | `/api/v1/apps/installed/{id}` | api | read | One installed app and every manifest it was installed with |
| `PUT` | `/api/v1/apps/installed/{id}` | api | act | Update an app to a newer manifest, or change its grants; operators; audited |
| `DELETE` | `/api/v1/apps/installed/{id}` | api | act | Remove an app; operators; audited |
| `POST` | `/api/v1/apps/installed/{id}/enable` | api | act | Enable an app; operators; audited |
| `POST` | `/api/v1/apps/installed/{id}/disable` | api | act | Disable an app: kept, but never contacted nor shown; operators; audited |
| `GET` | `/api/v1/apps/installed/{id}/screens/{widget}` | api | read | One widget of an app as blocks (?item= names one thing of a list), read from the app as untrusted data |
| `GET` | `/api/v1/apps/installed/{id}/pictures/{picture}` | api | read | A picture an app shows in a card, asked of the app for the person who looks and kept nowhere: JPEG, PNG or WebP of at most 2 MiB, by its bytes; 404 otherwise |
| `POST` | `/api/v1/apps/installed/{id}/actions/{action}` | api | act | Run an app's action it was granted (params): an operator, whom a rule lets operate the app, or a viewer when the app declares it for members (a member runs it with `/api/v1/actions/{id}`); audited |
| `GET` | `/api/v1/apps/search` | api | read | Ask every app that offers search (q) |
| `GET` | `/api/v1/apps/requests` | api | act | The installed apps' requests that wait for the caller: the app, what is asked, since when, and where it opens; a program's credential reads none |
| `GET` | `/api/v1/apps/self/capabilities/{capability}` | api | app | An app reads back a capability it was granted, with its own secret |
| `GET` | `/api/v1/events` | api | read | A page of the event log (after, limit) |
| `GET` | `/api/v1/events/stream` | api | read | The events as they happen, as server-sent events (Last-Event-ID or after) |
| `GET` | `/api/v1/notifications` | api | act | The caller's notifications, newest first, and how many are unread (unread, limit) |
| `POST` | `/api/v1/notifications/read` | api | act | Mark one of the caller's notifications read (id), or all of them |
| `GET` | `/api/v1/notifications/subscriptions` | api | act | The topics the caller subscribed to |
| `PUT` | `/api/v1/notifications/subscriptions` | api | act | Replace the topics the caller subscribed to (topics), each one whose events they may read; nothing by default |

### Places and commands of screens

A card or a cell may lead to a place (`{"kind": "task", "task": 7}`, `{"kind": "task_form"}`, `{"kind": "module", "module": "pool"}`...): a front end sends it back as it got it to `POST /api/v1/ui/open` and draws the screen that comes back, with its status (a form a viewer may not use is `403`, a task that does not exist `404`, both with a screen; a place this server does not know is `404` with `{"error"}`).

A screen built for a caller who may act carries commands: a button in a table cell, or the submit of a form. Any front end that draws screens runs them here and draws the answer. See [build a client app](../how-to/build-a-client-app.md).

| Method | Path | Kind | Access | Summary |
|---|---|---|---|---|
| `POST` | `/api/v1/ui/open` | api | read | The screen of a place a screen leads to ({kind, ...} as a card or cell carried it), as generic blocks, translated: for any front end |
| `POST` | `/api/v1/qr` | api | act | The QR code of a text ({text}, at most 2 KiB) as {side, path}, for a front end that shows a secret once; nothing is logged or kept |
| `POST` | `/api/v1/commands` | api | act | Run a screen's command or form ({command, fields?}) for any front end: answers where to go, or a screen to show (the form again, a result, a refusal); the use case checks the role and audits |

The body is `{"command": <the command as the screen carried it>, "fields": {"<name>": "<value>"}}`. The answer is always `{"outcome": "done", "target": <a place>, "message"?: "<sentence>"}` or `{"outcome": "screen", "screen": <a screen>}`, with a status that says how it went: `200`, `202` (asked for and still under way: a command that names a place goes there all the same), `400` (a command this server does not know), `403` (the role may not), `404`, `409`, `422` (the form again, with what is wrong), `429` or `503`. A body that is not a request gets `400` and `{"error"}`.

`message` is what the action said of what it did, when it said something: a front end shows it once, at the place. A call that names no place answers a `screen` with a notice, which holds the operation's id; a call that makes something no screen could name, a study deck, answers `done` with its place.

A `secret` block holds text shown once. `POST /api/v1/qr` with `{"text": "..."}` (at most 2 KiB, `413` above) answers its QR code as `{"side": <modules of one side, with the four of margin>, "path": "<the d of the dark squares>"}`: a front end draws a white square of `side` by `side` and that path in black. The answer is `no-store`, and the text is neither logged, audited nor kept.

### Visual shell

Only while `[server] shell = true` (off by default); otherwise every route here answers `404`, but for `/theme.css` and the wallpapers, which every page uses. The shell draws everything else from the routes above; these are what it keeps of its own: each person's preferences, read strictly by the core. See [the visual shell](../explanation/visual-shell.md) and [ADR 27](../adr/0027-visual-shell.md).

| Method | Path | Kind | Access | Summary |
|---|---|---|---|---|
| `GET` | `/api/v1/menu` | api | read | The caller's menu: the places they are shown, in groups by what a person does, as they arranged them (ADR 92) |
| `GET` | `/api/v1/shell/prefs` | api | read | The caller's own shell preferences: theme, own themes, arrangement (ADR 27) |
| `PUT` | `/api/v1/shell/prefs` | api | act | Replace the caller's shell preferences, read strictly by the core |
| `GET` | `/api/v1/shell/themes` | api | read | The built-in shell themes, accents and wallpapers |
| `POST` | `/api/v1/shell/themes/check` | api | read | Read a theme document, apply an accent or base, fix it if asked, and answer its contrast |
| `GET` | `/shell` | page | read | The visual shell: desktop and phone, drawn from the API (ADR 27) |
| `GET` | `/shell/theme.css` | page | read | The caller's shell theme as style variables |
| `GET` | `/shell/figure` | page | read | The figure of a screen the caller may see, as SVG (`?module=`, `?section=`, `?app=&screen=&item=`, `?network=` with a tab, `?code=` with a tab, `?repository=&package=` of the packages, or `?machine=&measure=`; `&frame=phone`, `wide` or `mini`, and for a wide one the box it is shown in, `&w=&h=`), or, of their home, the ring (`?home=ring`) or the glasses as a piece of the page (`?home=glasses`); 404 when it has none (ADR 88) |
| `GET` | `/theme.css` | system | public | The theme of every page outside the shell as style variables: the caller's, or the server's for nobody (?base=light or dark: the plain ones) |
| `GET` | `/shell/wallpapers/night-city.webp` | system | public | The city behind the pages of signing in, served whether or not the shell is on |
| `GET` | `/shell/wallpapers/{file}` | system | public | A built-in wallpaper of the shell, drawn as SVG |
| `GET` | `/shell/assets/{file}` | system | public | The shell's scripts, stylesheets, the picture behind its launcher and the map of its lens |
| `GET` | `/shell/logos/{file}` | system | public | A logo of the dashboard-icons collection (Apache-2.0), for the shell |

`GET /api/v1/menu` answers the caller's menu ([ADR 92](../adr/0092-one-place-each.md)), which every front end draws: `{"groups": [{"id", "name", "places": [{"key", "name", "on", "does"?, "stands_for"}]}]}`. `id` is `media`, `files`, `personal`, `work`, `network` or `system`; the names are in the reader's language; the groups and the places are in the person's order. `on` is false for a module they turned off: it is listed so that it can be turned on, and shown nowhere else. `does` is `watch` or `obtain` for a program that stands beside the media. `stands_for` names the modules and the sections a place is, by slug (each part of the network for the network, none for a program), so that a front end with a screen for one of them puts it in that place. It is served whether or not the shell is on.

`PUT /api/v1/shell/prefs` takes the whole document (see [the theme format](theme-format.md)) with a browser session's `X-CSRF-Token`, and answers it as kept, with `server_theme`, the id of the server's default theme, or `422` with `{"error", "code", "field"}` naming what is wrong. `POST /api/v1/shell/themes/check` takes `{"theme"?, "night"?, "accent"?, "base"?, "fix"?}` (without `theme`, the caller's own theme as drawn, by day or by `night`) and answers `{"theme", "variables", "contrast": [{"pair", "ratio", "passes"}], "passes"}`; nothing is kept.

`GET /shell/figure` answers `image/svg+xml`, never kept (`no-store`): the block [`figure`](blocks.md#figure) of that screen, drawn in a box of 390 by 476 units, 824 by 680 with `frame=wide` and 40 by 40 with `frame=mini`. A map of many things is taller than its box, never wider. With `frame=wide&w=&h=`, the width and the height of the box in the units of the screen (560 to 2400 by 320 to 1600), a map is laid out for that box: every machine in sight while a line of it can be read, one column of them and then two, and only after that taller than the box; no text of it is under 12 units. The wide one of a machine has the other machines beside it. The drawing has no script, no `style` attribute and no address outside this server. A screen the caller's role does not see is `403`, as the screen itself is; one without a figure, one that is not there and an app the caller does not see are all `404` with the same words. With `home=ring` it is the ring of the caller's home, over the approved wallpaper in its own units (1672 by 941): one piece for each thing the home watches, with the count of each state as its `aria-label`. With `home=glasses` the answer is `text/html`: the glasses of the caller's home (what plays, the machines, the first number of the apps of every day), as the page holds them, for a page that is open to put in place.

### Communications

`[comms]` off: the two lists answer `{"enabled": false}`, the other routes refuse with `{"error", "kind": "disabled", "message"}` and `404`. A refusal's `kind` is `forbidden` (403), `invalid` (400), `not_found` (404), `state` (409), `unroutable` (422) or `too_many` (429: each caller may send, test or retry 10 times a minute, refusals included; only the first attempt over the limit is audited). See [ADR 18](../adr/0018-communications.md).

| Method | Path | Kind | Access | Summary |
|---|---|---|---|---|
| `GET` | `/api/v1/network/filters/{id}` | api | read | One DNS filter in detail: state, counts, top blocked names, local records, allow and block lists, DHCP leases |
| `GET` | `/api/v1/network/firewalls/{id}` | api | read | One firewall, read only: what is open to the outside, zones, rules, port forwards, DHCP leases and certificates |
| `GET` | `/api/v1/network/access/{id}` | api | read | One way into the lab from outside: its devices (online, last seen) and whether it can work from outside, with why not |
| `GET` | `/api/v1/network/filters/{id}/queries` | api | act | What each device asked the filter for (?limit=, at most 200): operator only, off unless [network] query_log = true, audited |
| `POST` | `/api/v1/network/actions` | api | act | Act on a network service ({action: {action, source, ...}, confirm: true}): pause or resume filtering, add or remove a local record, allow, block or unlist a name, enrol (only with [network] remote_access; its configuration is shown once, never kept) or revoke a device; an operator, or whom a rule lets operate the source; audited |
| `GET` | `/api/v1/comms/channels` | api | read | The channels of the communications layer: adapter, target (never a secret), and what their attempts did |
| `GET` | `/api/v1/comms/outbox/ui` | api | read | The outbox as a screen of generic blocks (?state=), translated; subjects and sending again for operators |
| `GET` | `/api/v1/comms/outbox` | api | read | The outbox, newest first (?state=, ?before=, ?limit=, at most 500); subjects only for operators |
| `POST` | `/api/v1/comms/send` | api | act | Send a message ({kind, priority?, recipient, subject, text, html?, dedup_key?}), routed by [comms]; operator only, audited |
| `POST` | `/api/v1/comms/test` | api | act | Send a test message through one channel ({channel, recipient?}), whatever the routes say; operator only, audited |
| `POST` | `/api/v1/comms/outbox/{id}/retry` | api | act | Send again a delivery that is dead or uncertain, knowing an uncertain one may arrive twice; operator only, audited |

### Smart home

A declared section with the id `home` shows the home before its apps
([ADR 26](../adr/0026-smart-home-actions-and-private-messages.md)). An
action refused only for want of a confirmation answers `409`; any other
refusal `403`; a server that failed `502`; too many attempts `429` with
`Retry-After`.

| Method | Path | Kind | Access | Summary |
|---|---|---|---|---|
| `GET` | `/api/v1/home` | api | read | The smart home: areas, devices, state, battery, and the actions the caller may ask for on each (ADR 26) |
| `GET` | `/api/v1/home/ui` | api | read | The smart home as a screen of generic blocks, translated |
| `POST` | `/api/v1/home/actions` | api | act | Act on one device ({device, action, value?, confirm?}): an operator, or a person [home] people names or a rule lets operate the home on what does not open it; only what [home] allow names, confirmed for what opens the home, audited |

### Games

The game libraries, read only ([ADR 26](../adr/0026-smart-home-actions-and-private-messages.md)); a declared section with the id `games` shows them before its apps.

| Method | Path | Kind | Access | Summary |
|---|---|---|---|---|
| `GET` | `/api/v1/games` | api | read | The game libraries: platforms, how many games each holds and their size, the newest games (ADR 26) |
| `GET` | `/api/v1/games/ui` | api | read | The game libraries as a screen of generic blocks, translated |
| `GET` | `/api/v1/games/library` | api | read | A page of the games each library finds: `?search=`, `platform=`, `favourites=`, `playable=`, `offset=`, `limit=` (at most 60) ([ADR 50](../adr/0050-playing-games.md)) |
| `GET` | `/api/v1/games/library/ui` | api | read | What a search of the game libraries found as a screen of generic blocks, each title a link to the game's page |
| `GET` | `/api/v1/games/{service}/{id}/cover` | api | read | The cover the library holds of a game, through the server |
| `GET` | `/api/v1/games/{service}/covers` | api | read | Up to 24 covers in one answer, as base64 (`?ids=1,2`), for a client that cannot point an image at the server |
| `GET` | `/api/v1/games/consoles` | api | read | The consoles behind each video converter: the one chosen, the television's input of each, how the converter draws and whether the caller may change it ([ADR 61](../adr/0061-consoles-through-a-converter.md)) |
| `GET` | `/api/v1/games/televisions` | api | read | The televisions the caller may send a game to with `games_send`, the one used last first ([ADR 50](../adr/0050-playing-games.md)) |
| `GET` | `/api/v1/games/sent` | api | read | For the application of a television, with its own credential: the game sent to it that waits for an answer, if any (ADR 50) |
| `POST` | `/api/v1/games/sent/{id}` | api | read | For the same television: what somebody there answered, then whether it opened (ADR 50) |
| `GET` | `/api/v1/games/play` | api | read | The games of the gaming computers, each once: the computers that have it, the one it would be played on now, and why, in the caller's language ([ADR 50](../adr/0050-playing-games.md)) |
| `GET` | `/api/v1/games/computers` | api | read | The gaming computers: off, free or busy, the apps declared, whether one is being woken and whether the caller may wake it or give it back (ADR 50) |
| `GET` | `/api/v1/games/computers/ui` | api | read | The gaming computers as a screen of generic blocks, with Wake and Play |
| `GET` | `/games/library` | page | read | What the game libraries hold that matches (`?search=`, `&platform=`, `&favourites=true`, `&playable=true`, `&offset=`): the search, posters and the way on (ADR 50) |
| `GET` | `/games/computers/{id}/play` | page | read | What to open on this device to play `?app=N` of a gaming computer: it names the program, and no address or command (ADR 50) |
| `GET` | `/games/play` | page | read | One game of the gaming computers (`?game=`, and `&computer=` to change it): the computer it is played on and why, playing it, and giving the computer back (ADR 50) |
| `GET` | `/games/send` | page | read | One thing to play (`?source=`, and `&game=` of a library or `&app=` of a computer): here, or on a television, and what became of the last time it was sent (ADR 50) |
| `GET` | `/games/converters/{id}` | page | read | One video converter: what it says of itself, its consoles and, for whoever may change it, its settings ([ADR 61](../adr/0061-consoles-through-a-converter.md)) |

The parameters of `/api/v1/games/library` all hold together. `search` is text the library searches its names for; `platform` is a platform's short name, such as `snes`; `favourites=true` keeps the favourites of the account that owns the library's token, and `playable=true` what the library can play in a browser. A page holds 30 games unless `limit` says otherwise, and never more than 60; `next_offset` is the `offset` of the following one. A text with control characters or longer than 100 characters answers `422`, an unknown parameter `400`. Each game carries `url`, its page in the library, where it is played; `favourite` and `playable` are `null` when the library was not asked about them. When `has_cover` is true, `/api/v1/games/{service}/{id}/cover` serves the small cover the library itself holds, with `service` the library's `id` and `id` the game's: a JPEG, WebP, PNG, AVIF, JPEG XL or GIF of at most 2 MiB, `Cache-Control: private`. No game, cover or library answers `404`, and so does a reader without the games section; a file of another type or too large, `502`. paapeOS never fetches a cover from the address of a third party.

A computer ([adapter `sunshine`](adapters.md#sunshine)) answers `id`, `name`, `address` (`host:port` of its streaming service), `program` (what to open on the device), `apps` (declared, in order), `state` (a section: `status` `off`, `free` or `busy`, and `hostname` and `client_id` when it answered), `may_wake`, `waking`, `may_release` and `yours` (only the caller started, through paapeOS, what it streams). Waking is the action `gaming_wake` (`computer`): its operation is `running` until the streaming service answers, and `failed` when the computer's wait ends. `gaming_wake_cancel` ends the wait, and the operation fails as `cancelled`; a magic packet already sent cannot be withdrawn. Both need the role operator, or a person a rule of `[access]` lets act on the computer, and are audited (`gaming.wake`, `gaming.wake_ready`, `gaming.wake_cancel`). The number in `?app=N` is the app's place in `apps`, from 0. A magic packet does not leave a container or pod network.

**A game of the computers.** `/api/v1/games/play` joins the applications of every computer the caller is shown that are one game:

```json
{"games": [{"id": "rally", "name": "Rally", "cover": "/api/v1/games/games/7/cover",
  "computers": [
    {"id": "tower", "name": "Tower", "app": 1, "reason": "busy",
     "text": "Tower is in use by another user", "may_release": false},
    {"id": "attic", "name": "Attic", "app": 0, "reason": "off",
     "text": "Attic is off: it will be woken", "may_release": false}],
  "computer": "attic", "reason": "off", "text": "Attic is off: it will be woken"}]}
```

`id` is the name without its case, its accents and the spaces around it. `cover` is that of a game of the same name in a library, or `null`. `computer` is the one it would be played on, `null` when it cannot be played now. `reason` is, the best first: `yours` (it runs there for the caller), `free`, `waking`, `off` (it will be woken), and, where it cannot be played, `busy`, `other_game` (it runs another game of the caller), `may_not_wake`, `cannot_wake` or `unread`. Among equals it is the computer the caller played that game on last, then the order of the configuration. Reading wakes nothing.

The action `gaming_play` takes `game` (an `id` or a name) and, to choose, `computer`. It chooses as above, wakes a computer that is off, and its operation is `running` until the computer answers; `result` carries `game`, `name`, `computer`, `computer_name`, `app`, `reason` and `text`. It opens no player. A game that cannot be played now is refused with that sentence: `conflict`, `forbidden` or `not_configured`. It is for whoever is shown the games, but not a program that only reads. `gaming_release` takes `computer` and ends what it streams, for who started it through paapeOS and for an operator the rules let act on the computer; unless nobody but the caller started it, it is refused as `invalid` without `confirm: true`. It is offered where the computer has [a name and a password](adapters.md#sunshine). Both are audited (`gaming.play`, `gaming.release`) by the computer, without the game's name.

The consoles ([adapter `gbs-control`](adapters.md#gbs-control)) answer as:

```json
{"converters": [{"id": "converter", "name": "Converter", "reachable": true,
  "slot": "B", "resolution": "1080p", "scanlines": false,
  "filters": [{"id": "line_filter", "on": true}],
  "resolutions": ["1080p", "720p"],
  "consoles": [{"id": "console-1", "name": "Console", "slot": "B", "input": "HDMI 2", "current": true}],
  "may_act": true, "error": null}]}
```

A converter that does not answer has `reachable` `false`, `error` in words, and nothing chosen or on. `resolution` is `null` while it draws no picture, and `custom` for the slot's own profile. A console's `id` is its place in the configuration; `current` says its slot is the one chosen. What is read is kept for ten seconds, and read again after a change. Three actions change a converter, for the role operator, audited (`consoles.select`, `consoles.set`, `consoles.restore`): `consoles_select` (`converter`, `console`) loads the console's slot, and its result carries the `console`, whose `input` is the one to choose on the television; `consoles_set` (`converter`, `setting`, `value`) takes `resolution` with one of `resolutions`, or `scanlines` or a filter's `id` with `on` or `off`; `consoles_restore` (`converter`) goes back to what the slot was saved with. `/games/converters/{id}` is the page with those settings, in the shell and in the classic pages. When a change fails the converter is put back as it was, and the operation's `detail` says both. While one change of a converter runs, another answers `conflict`.

Each library of `/api/v1/games` also carries `played`, a section: the ten games the account that owns its token played last, the last one first, each with `last_played`. It is `not_configured` when the library does not say (RomM before 4.6 may not).

**A game sent to a television.** The action `games_send` takes `source` (the library's or the computer's id), `television` (an `id` of `/api/v1/games/televisions`) and `game` of a library or `app` of a computer; or `play`, a game of `/api/v1/games/play`, in place of the three: whoever is signed in on the television decides which computer can be woken for it. Its operation is `running` until somebody at the television answers, and its `detail` is a sentence in the caller's language: `succeeded` when the game was opened there; `failed` when it was not now, did not open, was replaced by a newer one, or nobody answered in 60 seconds; `uncertain` when somebody said yes and the television was not heard of again. For whoever is signed in on that television (a program signed in as the same person, such as the telephone's application or the terminal, is that person), a person `[access.televisions]` lets operate it, or, without a rule, an operator; audited (`games.send`, `games.sent`) without the game's name.

A television is a session that asked `/api/v1/games/sent` at least once with the credential it collected when it signed in; any other caller gets `403`. The answer is `{"sent": null}` or:

```json
{"sent": {"id": "OPERATION", "from": "Ana",
  "what": {"kind": "computer", "id": "tower", "name": "Tower", "app": "Steam"}}}
```

`what` may also be `{"kind": "title", "name", "address"}`, a game of a library with its page. The television answers `POST /api/v1/games/sent/{id}` with `{"answer": "play"}` or `{"answer": "not_now"}`, and after `play` with `opened` or `not_opened`: `204`, or `404` when that game no longer waits there.

### Files

A person's own folders and the folders shared with them ([ADR 36](../adr/0036-files.md)); what changes them is [below](#changing-files). A source (`folder` or `smb`) is shown only to the person its `options.person` names or to the people its `options.readers` lists, operators included; a program reads them only with a credential granted `files`. A declared section with the id `files` shows the reader's roots before its apps. Every route needs a token or a session in every mode. `path` is relative to the source's root, `/` between names; `..`, an absolute path, a NUL byte, a backslash and the names Windows keeps are refused. A refusal is `{"error": true, "kind", "message"}`: `404` (`not_found`: not one of the caller's sources, folders or files, and someone else's answers exactly the same), `400` (`invalid`), `429` (`too_many`: 8 reads run at once on a server, 3 for one person, a search included; a read that goes a minute without a piece asked for gives its place up), `502` (`failed`: the source did not answer, never an empty folder). Content is typed from its first bytes: pictures (JPEG, PNG, GIF, WebP), video (MP4, WebM), sound (MP3, Ogg, FLAC, WAV), PDF and plain UTF-8 text are served `inline`; everything else, and always HTML, SVG and XML, as `application/octet-stream` and `attachment`. Every answer carries `X-Content-Type-Options: nosniff`, `Content-Security-Policy: default-src 'none'` (with `sandbox` but for a PDF), `Cross-Origin-Resource-Policy: same-origin`, `Cache-Control: private` and `Accept-Ranges: bytes`; one `Range: bytes=` is answered `206`, one that holds no byte `416`, a malformed or multiple one is ignored. A download whose source fails half way is cut. `POST /api/v1/files/archive` makes one zip of chosen files and folders, a `source` and a `path` for each (a browser session sends a form with `csrf`): it is streamed as it is made with entries stored and named by their cleaned relative paths, each read with the same rights as a single download, folders walked a page at a time, and refused before the first byte when its files or bytes exceed the limits. Reads are not audited.

| Method | Path | Kind | Access | Summary |
|---|---|---|---|---|
| `GET` | `/api/v1/files` | api | act | The caller's roots of files: their own folders, then the ones shared with them, each with whether it answered (ADR 36) |
| `GET` | `/api/v1/files/ui` | api | act | The caller's roots of files as a screen of generic blocks, translated |
| `GET` | `/api/v1/files/search` | api | act | Search the caller's folders by name (q=...; source= for one of them; view=ui for a screen), within depth, entries, results and time |
| `GET` | `/api/v1/files/archive` | api | act | One zip of chosen files and folders of the caller's sources (source= and path= for each), made as it is sent and never kept on disk (ADR 93) |
| `PUT` | `/api/v1/files/sent` | api | act | A photograph or a file for a field of an app's form (action=, field=; the raw body), passed to the app as it comes and kept nowhere here; answers the app's handle for it; audited |
| `GET` | `/api/v1/files/recent` | api | act | What the caller last did with their files through paapeOS (limit=), the newest first, only what is still there (ADR 93) |
| `GET` | `/api/v1/files/{source}` | api | act | One page of a folder of the caller's source (path=, offset=, limit=; sort= name, modified, size or kind, dir=desc; only= folders, pictures, videos, sound or documents; view=ui for a screen); someone else's is 404 |
| `GET` | `/api/v1/files/{source}/item` | api | act | One entry of the caller's source (path=), and for a file how it is served, read from its bytes (view=ui for a screen) |
| `GET` | `/api/v1/files/{source}/content` | api | act | A file of the caller's source (path=), streamed with one Range; shown only for a short list of types, else downloaded (download=1 always) |
| `GET` | `/api/v1/files/{source}/thumb` | api | act | A small picture of a picture of the caller's source (path=, size= for its longest side: 160, 320 or 640), made by the server; 415 for any other file (ADR 93) |
| `GET` | `/api/v1/files/{source}/trash` | api | act | What the trash of the caller's source holds (offset=, limit=), the newest first: what it was, who threw it away and until when it is kept (ADR 93) |
| `GET` | `/api/v1/files/{source}/uploads` | api | act | The caller's uploads to the source that did not end (ADR 93) |
| `GET` | `/api/v1/files/{source}/uploads/{upload}` | api | act | How far one of the caller's uploads got: where its next part starts (ADR 93) |
| `PUT` | `/api/v1/files/{source}/uploads/{upload}` | api | act | The next part of an upload (offset=; the raw body, at most 32 MiB); what came of a part that was cut is kept, and 409 says to ask where to go on (ADR 93) |

#### Changing files

A source is read only until the operator writes who may change it
([who writes](adapters.md#who-writes), [ADR 93](../adr/0093-writing-files.md)).
`rights` of each root in `GET /api/v1/files` lists what the caller may do there;
absent, it is read only for them. Every change is an [action](#action-catalog),
listed only to whoever may do it somewhere:

| Action | Arguments | Answers |
|---|---|---|
| `files_new_folder` | `source`, `path` | `{service, entry}` |
| `files_rename` | `source`, `path`, `name`, `if_exists` | `{service, entry, replaced?}` |
| `files_move`, `files_copy` | `source`, `path`, `to_source`, `folder`, `if_exists` | The same, with `left_out` when entries of a folder could not be copied. A copy, and a move to another source, go on in the [operation](#get-apiv1operationsid): while it is `running`, `result` is `{files_done, files, bytes_done, bytes}`, and once `failed`, `{kind, needs}` as in the envelope of an error |
| `files_copy_stop` | `operation` | Nothing is left of the copy, and the original stays |
| `files_trash` | `source`, `path` | `{id, service, entry, by, at, until}` |
| `files_restore` | `source`, `id`, `if_exists` | `{service, entry, replaced?}` |
| `files_erase` | `source`, `id` | `{erased}`: that one, or all the trash holds without `id` |
| `files_upload_open` | `source`, `path`, `size`, `modified`, `if_exists` | `{id, service, path, size, received, modified?, part_max, until}` |
| `files_upload_part` | `source`, `upload`, `offset`, `data` (base64, at most 512 KiB of bytes) | The same, further on |
| `files_upload_finish` | `source`, `upload`, `if_exists` | `{service, entry, replaced?}` |
| `files_upload_cancel` | `source`, `upload` | The upload is dropped |

`if_exists` says what a name that is taken does: `refuse` (when left out),
`keep_both`, under the next free name, or `replace`, which sends what is there
to the trash: `replaced` is its id. Nothing has the name of an upload or of a
copy before it is whole.

To send a file: open the upload, `PUT` its bytes in order, at most `part_max` at
a time, each at the offset `received` says, and finish it. After a connection
that fell, `GET` the upload and go on from its `received`; it waits 7 days for
its next part. Only a full storage (`507`) drops it, with what came of it. Another day, go on with one that waits only when its `path`, `size`
and `modified` are those of the file: a part of one file is never put after a part
of another.

```sh
curl -s -X PUT -H "Authorization: Bearer $PAAPEOS_TOKEN" --data-binary @part-2 \
  'https://paapeos.homelab.example/api/v1/files/family/uploads/0197a1b2c3d47e5f8a9b0c1d2e3f4a5b?offset=33554432'
```

The refusals of the routes, besides those above: `403` `read_only` (the
configuration does not let the caller), `409` `exists` or `out_of_step` (another
offset, or another part being written), `415` `no_picture`, `502`
`storage_read_only` (the storage refuses the account paapeOS uses), `507`
`full`. In the envelope of an action: `forbidden` with `needs`
`options.writers`, `conflict` with `if_exists`, `state` with `offset`, and
`failed`, with `needs` `room` or `write_access` for the last two.

### Packages and images

What the repositories of container images and packages hold, here and in the clouds ([ADR 91](../adr/0091-packages-and-images.md)), as each was last read in the background; no request waits for a repository. A service that keeps them adds the section `packages`. Viewers and operators read it, each only the services they may read ([ADR 49](../adr/0049-access-to-services.md)). Asking for a reading now is the action `packages_read`. Nothing is copied or deleted by this version, and `offers` says so for each kind. One repository as a screen is `POST /api/v1/ui/open` with `{"kind": "packages", "repository": "nas"}`, and its lines `{"kind": "package_ways", "repository": "nas"}`.

| Method | Path | Kind | Access | Summary |
|---|---|---|---|---|
| `GET` | `/api/v1/packages` | api | read | Packages and images: each repository with the room it takes, what can be done there and when it was last read, and what takes most room (ADR 91) |
| `GET` | `/api/v1/packages/ui` | api | read | The packages and images as a screen of generic blocks, translated |
| `GET` | `/api/v1/packages/repositories/{repository}` | api | read | One repository and what it holds: each thing with its versions, their size and what runs them |
| `GET` | `/api/v1/packages/repositories/{repository}/ways` | api | read | The exact lines a device uses the repository with, for each system; with `package` (`kind:name`), for that thing |

### Projects

How the work on the repositories the owner named is going, read from their code hosts and never stored ([ADR 37](../adr/0037-projects.md), [reference](projects.md)); a declared section with the id `projects` shows it before its apps. Viewers and operators read it; a member only when that section's audience and readers admit them, `404` otherwise. One project as a screen is `POST /api/v1/ui/open` with `{"kind": "project", "project": "service/owner/name"}`.

| Method | Path | Kind | Access | Summary |
|---|---|---|---|---|
| `GET` | `/api/v1/projects` | api | read | The projects: each repository's roadmap, open issues with where they are, pull requests with their checks, releases, and what waits for the owner (ADR 37) |
| `GET` | `/api/v1/projects/ui` | api | read | The projects as a screen of generic blocks, translated: one sentence, what waits, one line per project |
| `GET` | `/api/v1/projects/{service}/{owner}/{name}` | api | read | One project, read alone |

### Messages

A person's own inboxes ([ADR 26](../adr/0026-smart-home-actions-and-private-messages.md)), shown only to the person each names (`options.person` of its service), operators included; a declared section with the id `messages` shows them before its apps. Every route needs a person's token or session in every mode. A refusal is `{"error": true, "kind", "message"}`: `401` (`anonymous`), `404` (`not_found`: not one of the caller's inboxes or conversations, whether it exists for someone else is not said), `400` (`invalid`), `409` (`encrypted`: paapeOS does not implement end-to-end encryption, so it neither shows nor answers an encrypted conversation), `429` (`too_many`), `502` (`failed`). Replies and marks are audited as `messages.reply` and `messages.read` with the inbox's id only. Messages are never in `/api/v1/context`, the event log or a capability an app can be granted.

| Method | Path | Kind | Access | Summary |
|---|---|---|---|---|
| `GET` | `/api/v1/messages` | api | act | The caller's own inboxes: conversations, unread, the newest message; nobody else's, operators included (ADR 26) |
| `GET` | `/api/v1/messages/ui` | api | act | The caller's own messages as a screen of generic blocks, translated |
| `GET` | `/api/v1/messages/{inbox}/thread` | api | act | One conversation of the caller's inbox (?conversation=) with its newest messages; none of an encrypted one |
| `GET` | `/api/v1/messages/{inbox}/thread/ui` | api | act | One conversation of the caller's inbox (?conversation=) as a screen |
| `POST` | `/api/v1/messages/{inbox}/read` | api | act | Mark a conversation of the caller's inbox read ({conversation, message?}); audited without content |
| `POST` | `/api/v1/messages/{inbox}/reply` | api | act | Reply in a conversation of the caller's inbox ({conversation, text}); refused when it is encrypted; audited without content |

### Study

A person's own decks and cards, reviewed with SM-2 ([ADR 26](../adr/0026-smart-home-actions-and-private-messages.md), [the algorithm](../../crates/paapeos-core/src/study.rs)); kept in paapeOS's own database, with no outside service. Every route needs a person's token or session in every mode and reaches only that person's decks, operators included; a declared section with the id `study` shows them before its apps. A refusal is `{"error": true, "kind", "message"}`: `401` (`anonymous`), `404` (`not_found`), `400` (`invalid`), `409` (`full`: 100 decks a person, 10 000 cards a deck), `503` (`unavailable`).

| Method | Path | Kind | Access | Summary |
|---|---|---|---|---|
| `GET` | `/api/v1/updates/programs` | api | read | The programs this server keeps for the network's devices (ADR 59): each one's version, page and files. Members too |
| `GET` | `/api/v1/updates/programs/{key}` | api | read | One program the server keeps; 404 when it keeps no such one. Members too |
| `GET` | `/api/v1/updates/programs/{key}/files/{platform}` | api | read | The file of a kept program for one platform, as a download; 404 when there is none. Members too |
| `GET` | `/api/v1/updates` | api | read | Updates (ADR 34): whether they are on, the next window and night, and the last scan: every item, what it could become, its advisories and the decision |
| `GET` | `/api/v1/updates/ui` | api | read | Updates as a screen of generic blocks, translated |
| `GET` | `/api/v1/updates/runs` | api | read | The runs of updates, newest first ({item, limit} in the query) |
| `GET` | `/api/v1/study` | api | act | The caller's own study decks: cards, how many are due and new, how many were answered today, the next review (ADR 26) |
| `GET` | `/api/v1/study/ui` | api | act | The caller's study decks as a screen of generic blocks, translated |
| `POST` | `/api/v1/study/decks` | api | act | Make a study deck ({name}) for the caller |
| `DELETE` | `/api/v1/study/decks/{id}` | api | act | Remove one of the caller's decks and its cards |
| `GET` | `/api/v1/study/decks/{id}/cards` | api | act | Every card of one of the caller's decks, with its schedule |
| `POST` | `/api/v1/study/decks/{id}/cards` | api | act | Add a card ({front, back}) to one of the caller's decks |
| `GET` | `/api/v1/study/decks/{id}/due` | api | act | The cards of one of the caller's decks due now, longest overdue first, at most 50 |
| `GET` | `/api/v1/study/decks/{id}/due/ui` | api | act | The due cards of one of the caller's decks as a screen, fronts only |
| `POST` | `/api/v1/study/cards/{id}/review` | api | act | Answer one of the caller's cards ({grade}: again, hard, good, easy); SM-2 sets when it comes back |
| `PUT` | `/api/v1/study/cards/{id}` | api | act | Change what one of the caller's cards asks and answers ({front, back}), keeping its schedule |
| `DELETE` | `/api/v1/study/cards/{id}` | api | act | Remove one of the caller's cards |

### Studio

Where a person creates things with the lab's machines ([ADR 29](../adr/0029-studio.md)). A declared section with the id `studio` shows the Studio first (`/sections/studio`, `GET /api/v1/sections/studio/apps`); these routes answer whether or not it is declared. Photos are the caller's own: a library is shown only to the person its service names in `options.person`, never to anyone else (operators included), and another person's library reads as one that does not exist (`404`). Image jobs are run by operators only, with the parameters the workflow's slots take; a refusal is `{"error", "kind"}` with `kind` `forbidden` (403), `not_found` (404), `invalid` (422), `not_configured` (409), `too_many` (429), `failed` (502) or `not_audited` (503). paapeOS adds no content filter.

| Method | Path | Kind | Access | Summary |
|---|---|---|---|---|
| `GET` | `/api/v1/studio/ui` | api | read | The Studio as a screen of generic blocks: what each part holds, then the parts |
| `GET` | `/api/v1/studio/photos` | api | read | The caller's own photo libraries: counts, the newest items, albums (never another person's) |
| `GET` | `/api/v1/studio/photos/ui` | api | read | The caller's own photos as a screen of generic blocks, translated |
| `GET` | `/api/v1/studio/photos/search` | api | read | Search the caller's own photos (q=...; view=ui for a screen) |
| `GET` | `/api/v1/studio/photos/{service}/{id}/thumbnail` | api | read | A small image of one of the caller's own photos, through the server |
| `GET` | `/api/v1/studio/images` | api | read | The image generators: their workflows, models and jobs |
| `GET` | `/api/v1/studio/images/ui` | api | read | The image generators as a screen of generic blocks, translated |
| `POST` | `/api/v1/studio/images` | api | act | Run a workflow ({workflow, prompt, negative?, seed?, width?, height?, steps?, model?}); an operator, or whom a rule lets operate the generator; audited |
| `GET` | `/api/v1/studio/images/{service}/{job}` | api | read | One image job: where it stands, who asked, how many images it made |
| `GET` | `/api/v1/studio/images/{service}/{job}/{index}` | api | read | One image a job made, through the server, as the job's result names it |
| `GET` | `/api/v1/studio/videos` | api | read | Video jobs: the presets, and the newest jobs with their progress and results |
| `GET` | `/api/v1/studio/videos/ui` | api | read | Video jobs as a screen of generic blocks, translated |
| `POST` | `/api/v1/studio/videos` | api | act | Apply a preset to a source ({preset, source: {bundle, file}, start_ms?, end_ms?, at_ms?}): a task of the pool; operator only, audited |
| `GET` | `/api/v1/studio/games` | api | read | Game projects, each with its exports and its newest builds: state, who started it, what it left |
| `GET` | `/api/v1/studio/games/ui` | api | read | Game projects as a screen of generic blocks, translated |
| `POST` | `/api/v1/studio/games/{project}/builds` | api | act | Build a project at a commit ({export, commit}): a task of the pool; operator only, audited |

### MCP (AI agents)

| Method | Path | Kind | Access | Summary |
|---|---|---|---|---|
| `POST` | `/mcp` | mcp | read | Model Context Protocol over HTTP: one JSON-RPC message per request |

### System (the server itself)

| Method | Path | Kind | Access | Summary |
|---|---|---|---|---|
| `GET` | `/forward-auth` | system | public | Asked by a reverse proxy: whether a request may go on to its application ([below](#applications-behind-the-reverse-proxy)); `404` without `[forward_auth]` |
| `GET` | `/.well-known/openid-configuration` | system | public | OpenID Connect discovery ([below](#openid-connect-provider)); `404` without `[openid_provider]`, as the four after it |
| `GET` | `/openid/keys` | system | public | The public keys that ID tokens are signed with |
| `POST` | `/openid/token` | system | public | An application changes a code for an ID token and an access token |
| `GET` | `/openid/userinfo` | system | public | Who signed in, for the access token of an application |
| `POST` | `/openid/userinfo` | system | public | The same |
| `GET` | `/healthz` | system | public | Liveness probe |
| `GET` | `/assets/{file}` | system | public | Files of the web interface: app.css, pwa.js, icon.svg and the app icons |
| `GET` | `/tv/` | system | public | The television client when `PAAPEOS_TV_ASSETS` is set |
| `GET` | `/tv/{file}` | system | public | A fixed television client asset, only when configured |
| `GET` | `/manifest.webmanifest` | system | public | Web app manifest, to install the interface as an app |
| `GET` | `/sw.js` | system | public | Service worker: keeps the offline page and the interface's files, never data |
| `GET` | `/install` | system | public | The install script for Linux and macOS, filled in from a release whose signature this server checked (ADR 43) |
| `GET` | `/install.ps1` | system | public | The install script for Windows PowerShell, filled in from a release whose signature this server checked (ADR 43) |
| `GET` | `/offline` | system | public | What the installed app shows when the server cannot be reached |

Module routes (`/api/v1/<module>`) answer the module's aggregate as
`paapeos-app` serializes it (`Overview`, `Infra`, `Storage`...); every piece
of data in it is a [section](#sections). `/api/v1/ui/{module}` takes the
module's slug: `overview`, `apps`, `media`, `code`, `agents`, `infra`,
`storage`, `network`, `monitoring`, `ml`, `vault` or `services`.

`security` takes seconds to read, so its screen, and the one of a service
under it, is answered at once from the last reading while the server reads
again. When that reading is older than 30 seconds the screen says how long
ago it was made and the answer carries its age in seconds in the header
`Age`: ask again a few seconds later. After a start, a change of the
settings or of a reach there is no last reading, and the first answer waits
for one; the server makes the first by itself, a few seconds after it starts
and, for whoever sees only part of the services, behind their first page.
`GET /api/v1/security` says no age: it answers from a reading of the last 30
seconds, or waits for one.

## Infrastructure topology

`GET /api/v1/infra/topology` returns a snapshot of the
[configured sources and manual connections](configuration.md#topologylinks).

- `devices` includes the opaque key `name`, display text `caption`,
  `kind`, `address`, `role`, `runs`, `health`, `layers` and `sources`.
- `links` includes `from` and `to` device keys, `from_port`, `to_port`,
  `label`, `layer` and the reporting `source` when present.
  Explicit manual connections omit `source`.
- `sources` includes provider outcomes and errors from collection.
  A failed provider can leave the graph incomplete.

`GET /api/v1/ui/infra/topology` returns the corresponding translated screen, a
page of its connections at a time with `?page=` (counted from 1).
Both endpoints accept `?view=physical`, `logical`, `compute`, `applications`
or `storage`; the API returns all layers when the parameter is omitted.
The page opens on the physical view and accepts `?view=all` for every layer.
They follow the same access rules as Infra.

The page `/infra/topology` accepts `?node=<encoded name>` to focus on a
device and its neighbours and `?page=` for its connections table. An unknown
name returns 404. Set `svg=true` to download that view as SVG. An empty map
returns 204 for the download.

## Authentication

Clients send an API token:

```sh
curl -s -H "Authorization: Bearer $PAAPEOS_TOKEN" https://paapeos.homelab.example/api/v1/whoami
```

```json
{ "mode": "token", "signed_in": true, "name": "phone", "role": "operator", "via": "token" }
```

The owner creates a token and gets the entry for the configuration file with:

```sh
paaped token new --name phone --role operator
echo "$TOKEN" | paaped token hash     # the hash of an existing token
```

Each route has an access rule, listed as **Access** in the [route table](#routes).

| Status | Meaning |
|---|---|
| 401 | no token or session where one is needed, or a bearer token that is not valid (`WWW-Authenticate: Bearer`) |
| 403 | the action was refused (body: the audit event), or a browser form without its CSRF token |

People sign in on `/login`, which exchanges a token for a session cookie (`__Host-paapeos_session`: `HttpOnly`, `Secure`, `SameSite=Strict`), on `/login/device` by approving the browser from a device that is already signed in, or, in `oidc` mode, with the identity provider (`/login/sso`, [ADR 17](../adr/0017-single-sign-on.md)): as a person of the roster by one of their accounts ([ADR 84](../adr/0084-provider-accounts-belong-to-people.md)), or with the role of their groups. A page asked for without a session in token mode redirects to `/login?next=…`, with `why=ended` when the browser brought a session that is over and `why=unsaved` for a form, which was not carried out.

A session ends after `[auth] session_hours`, and its cookie has no `Max-Age`, so it also goes when the browser closes. Remembered, as a browser is where `[state] path` is set and it was not let in for today only, it renews itself as it is used, is signed out after `remember_idle_days` without use, as with "Sign out", and opens again there with one button; it ends after `remember_max_days` in any case, survives a restart when `[state] path` is set, and its cookie lasts until that limit. Signing in again in a browser that has a session ends that session. One token keeps at most 32 sessions: beyond it, its own least recently used one ends (audited as `session.evict`). With 1024 sessions open, a new sign-in is refused (`429`). Its secret is replaced as it is used: the answer that carries a new one also carries `Cache-Control: no-store`. See [stay signed in on your devices](../how-to/stay-signed-in.md) and [ADR 12](../adr/0012-remembered-devices.md).

A program that signed in from another device (`paapeos login`) sends its own credential, `paapeos_device_<id>_<secret>`, as a bearer token, exactly like an API token. It acts with the role it was granted and ends when it is revoked, when it goes unused for `remember_idle_days`, after `remember_max_days`, when the token of the person who approved it leaves the configuration or changes role, or when the session that approved it is found copied or is revoked.


How to switch it on, step by step: [Turn on token sign-in](../how-to/enable-token-login.md).

## Applications behind the reverse proxy

With [`[forward_auth]`](configuration.md#forward_auth) a reverse proxy asks paapeOS about each request to an application before passing it on ([how](../how-to/put-apps-behind-the-same-provider.md#way-2-forward-authentication-at-the-reverse-proxy), [ADR 85](../adr/0085-forward-authentication.md)).

`GET /forward-auth` reads `X-Forwarded-Method`, `X-Forwarded-Proto`, `X-Forwarded-Host` and `X-Forwarded-Uri`, and of the browser's own headers `Cookie`, `Accept`, `Sec-Fetch-Mode`, `Sec-Fetch-Dest` and `Sec-WebSocket-Key`. It never reads `Authorization`. The first row that applies answers, always with `Cache-Control: no-store`:

| When | Answer |
|---|---|
| The peer is not in `server.trusted_proxies` | `403 {"error":"not_a_proxy"}` |
| No entry names the host, or it is missing or sent twice | `403 {"error":"unknown_host"}` |
| The request came by `http` | `GET` and `HEAD`: `302` to the same address by `https`. Anything else, and a scheme that is not said: `401` as below |
| `GET /.paapeos/enter?ticket=…` | `302` to the page asked for, with the pass; or `302` to `/login/continue?…&problem=cookie` |
| Any other path under `/.paapeos/` | `404 {"error":"not_found"}` |
| A path under one of the entry's `skip` | `200`, with no name |
| A valid pass, whose session lives and whose person is granted `open` | `200`; with `identity_headers`, also `Remote-User`, `Remote-Name` and `Remote-Groups`, and `Remote-Email` for who has an account at the identity provider |
| A page being opened | `302` to `/login/continue?to=…&try=…`, with the cookie `__Host-paapeos_try` |
| Anything else: a script, a program, a frame, a web socket | `401 {"error":"sign_in_required","sign_in":"<address>"}` |
| The state store cannot be read or written | `503 {"error":"unavailable"}` |

A page being opened is a `GET` that opens no web socket, with `Sec-Fetch-Mode: navigate` and `Sec-Fetch-Dest: document`, or without `Sec-Fetch-Mode` and with an `Accept` that has `text/html`.

`/.paapeos/` is reserved on the host of every application: the proxy answers it from `/forward-auth`, and the application never sees it.

`GET /forward-auth?style=status` is for a proxy that reads only `2xx`, `401` and `403` of the answer, as the `auth_request` of nginx does. The two rows above that answer `302` about a request (what came by `http`, and a page being opened) answer `401` instead, with the address in `X-Forward-Auth-Location` and the same `Set-Cookie`, and the proxy's configuration sends the redirect. The other rows do not change.

`GET /login/continue?to=<address>&try=<challenge>` is a page for people. `to` is an `https` address whose host an entry names; any other answers `404`. Who is signed in and granted `open` is sent on with a ticket, good for 60 seconds, once, and only in the browser that asked. Who is signed in and not granted gets `403`. A bearer token gets `403 {"error":"browser_session_required"}`: this page is for browsers.

`POST /api/v1/session/application` is the same for paapeOS on a computer or a phone, whose window of an application was sent to `/login/continue`: the program sends the `to` and the `try` of that address, `{"to", "try"}`, with its own credential, which the window never holds. The answer is `{"enter": "<address>"}`, on the application's own host, with a ticket as above. The window goes there and is let in as the person.

| Error | Status | Why |
|---|---|---|
| `device_session_required` | 403 | The caller is not a person's own device: a browser, an API token, a program that acts for somebody |
| `not_granted` | 403 | The person is not granted `open` |
| `unknown_application`, `not_configured` | 404 | No entry names the host of `to`, or it is not an `https` address |
| `bad_try` | 400 | `try` is not one that `/forward-auth` made |

### Where a service runs and what opens it

Each entry of `GET /api/v1/services` and `GET /api/v1/apps` has `found`, when
something was found that its own `url` does not say
([how](../explanation/visual-shell.md#where-a-service-runs)):

```json
{ "id": "wiki", "url": "http://wiki.media.svc:3000", "runs_on": "cluster, media",
  "found": { "machines": ["rack-1", "rack-2"], "opens": "https://wiki.example.org",
             "inside": true } }
```

| Member | What |
|---|---|
| `machines` | The machines it runs on now, by name. Absent when that is not known |
| `opens` | The address that a browser opens in place of `url` |
| `inside` | `true` when no browser reaches `url`, because only the cluster does. Without `opens` there is then no address to open |
| `declared` | The machine that `runs_on` names, when it was found on others |

Whoever knows only that a service is there (`discover`) is not told any of it. A
member who may open it is told `machines` and `declared`, and a `runs_on` that is
the name of a machine, only when a rule lets them read the machines or the
cluster.

### How the sign-in of an application stands

`GET /api/v1/apps` gives `sign_in` for the apps an entry of [`[forward_auth.apps]`](configuration.md#forward_auth) names: `state` is `required`, `beside` or `unknown` ([what each means](../adr/0085-forward-authentication.md#what-is-seen)). With `beside`, `address` is the one that answers without the sign-in, for whom may open the application, and `direct` is `true` when that address asks for a sign-in of its own and the application, told who asks, is open there all the same. What a caller is not granted is not in the answer. The overview's list of what needs attention has an item of kind `sign_in` for each one open beside.

## OpenID Connect provider

The applications of [`[openid_provider]`](configuration.md#openid_provider) sign people in with paapeOS ([how](../how-to/sign-in-to-apps-with-paapeos.md), [ADR 85](../adr/0085-forward-authentication.md#an-openid-connect-provider)), with the authorization code flow of [OpenID Connect Core](https://openid.net/specs/openid-connect-core-1_0.html). `GET /.well-known/openid-configuration` says where everything is; its `issuer` is `server.public_url`. The secret and the tokens of an application open no other route, and a credential of the API opens none of these.

`GET /openid/authorize` takes `client_id`, `redirect_uri`, `response_type=code`, `scope` (with `openid`; also `profile`, `email` and `groups`), `code_challenge` with `code_challenge_method=S256`, and may take `state`, `nonce`, `max_age`, and `prompt` = `none`, `login` or `select_account`. The first row that applies answers:

| When | Answer |
|---|---|
| The `client_id` is not declared, or the `redirect_uri` is not one of its addresses, letter by letter | `400`, a page. The browser goes nowhere |
| Anything else is missing, sent twice or not answered here | Back to the application with `error` = `invalid_request`, `invalid_scope`, `unsupported_response_type`, `request_not_supported` or `request_uri_not_supported` |
| Nobody is signed in | To `/login`, and back here; with `prompt=none`, `error=login_required` |
| A bearer token | `403 {"error":"browser_session_required"}` |
| They are not granted the application, or are no user of this server | `403`, a page; with `prompt=none`, `error=access_denied` |
| The application asks for a code, and the last one is older than `ask_again_hours` or `max_age`, or `prompt=login` | To `/openid/confirm`, and back here; `403`, a page that turns it on and comes back here, for who has no second factor; with `prompt=none`, `error=login_required` |
| Else | Back to the application with `code`, `state` and `iss` |

`POST /openid/token` takes a form with `grant_type=authorization_code`, `code`, `redirect_uri` and `code_verifier`, and the secret in `Authorization: Basic` or as `client_id` and `client_secret`. A code is good for 60 seconds and once; one that comes again ends the token given for it. The answer has `id_token` (RS256, ten minutes), `access_token` (one hour, for `/openid/userinfo` alone), `token_type`, `expires_in` and `scope`. There is no refresh token.

| Error | Status | Why |
|---|---|---|
| `invalid_client` | 401 | The application is not declared, its secret is not right, or the header and the form name two |
| `invalid_grant` | 400 | The code is not known, was used, is older than a minute, is another application's, address's or browser's, or its session ended or lost the application |
| `invalid_request`, `unsupported_grant_type` | 400 | No form, or another kind of grant |
| `temporarily_unavailable` | 503 | The state store or the audit log could not be used. Nobody entered |

`GET /openid/userinfo`, with the access token in `Authorization: Bearer`, answers while the session it was given in lives and its user is granted the application; else `401`.

| Claim | With the scope | What it is |
|---|---|---|
| `sub` | `openid` | The user's name; with `#` and a number for one added in Settings. It never goes to another user |
| `name`, `preferred_username` | `profile` | The name people read, and the name everything records |
| `email`, `email_verified` | `email` | The first of the user's `accounts`, which an administrator wrote; neither when there is none |
| `groups` | `groups` | One word, the role of the session: `operator`, `viewer` or `member` |
| `auth_time`, `amr` | in the ID token | When they last proved who they are, and `["otp"]` when it was with a code of an authenticator app |

## Machine pool

The pool runs tasks on machines that joined it (ADR 9, ADR 10). It is off
unless `[pool] enabled = true`, and it needs `[auth] mode = "token"`:
submitting a task runs a command on a machine. When it is off,
`GET /api/v1/pool/machines` and `GET /api/v1/tasks` answer
`{"enabled": false, ...}` and every other pool route refuses with the kind
`disabled`. The bodies are the types of `paapeos_core::api::pool`; every
route with its bodies, the agent's protocol and the states are in the
[machine pool API reference](pool-api.md).

A machine joins with a single-use enrolment token that an operator created,
and gets its own credential, shown once. It sends that credential as
`Authorization: Bearer` on the `machine` routes; it reads no module and acts
on nothing else, and a call about an attempt that is not its current one is
refused and audited. Tasks read through the API never show a sensitive
value; output is redacted of them when it arrives.

A refused pool call answers `{"error", "kind", "message"}`; clients act on
`kind`:

| Kind | Status | Meaning |
|---|---|---|
| `disabled` | 404 | the pool is off |
| `invalid` | 400 | the body or a parameter breaks a rule |
| `policy` | 403 | not an operator, or the task's profile does not allow it |
| `enrolment` | 403 | the enrolment token is unknown, used or expired (which is not said) |
| `not_current` | 409 | the attempt is not the task's current one on this machine: kill and forget it |
| `old_incarnation` | 409 | the call comes from an older start of the agent: open a new session |
| `state` | 409 | the task or attempt is not in a state that allows it |
| `conflict` | 409 | the records changed meanwhile, or an idempotency key was used for another request |
| `not_found` | 404 | no such machine or task |

503 means the pool's store or the audit log could not be used.

## Actions

### `POST /api/v1/actions/restart`

Rolling restart of a workload: every instance is replaced, one at a time
(for Kubernetes, what `kubectl rollout restart` does).

```sh
curl -s -X POST -H "Authorization: Bearer $PAAPEOS_TOKEN" -H 'content-type: application/json' \
  -d '{"source":"cluster","scope":"apps","kind":"service","name":"wiki"}' \
  https://paapeos.homelab.example/api/v1/actions/restart
```

`source` is the `[[services]]` id that lists the workload (as
`/api/v1/infra` shows it), `scope` its scope there (a Kubernetes
namespace), `kind` one of the neutral kinds (`service`, `replicated`,
`per_machine`, `unit`, `virtual_machine`). Older bodies still work: `namespace`
is read as `scope`, `Deployment`, `StatefulSet` and `DaemonSet` as `service`,
`replicated` and `per_machine`, and `source` may be left out when one
service can restart workloads. The answer is the audit event:

```json
{ "at": "2026-12-14T18:00:00Z", "actor": "phone", "action": "workload.restart",
  "target": "service cluster/apps/wiki", "outcome": { "result": "succeeded" } }
```

| Status | Outcome |
|---|---|
| 200 | `succeeded`: the source accepted the restart |
| 400 | the body is not `{source, scope, kind, name}` or the kind is unknown (not audited) |
| 403 | `refused`: not an operator, no source named while several can restart, a scope not allowed for that source in `[actions.allowed_scopes]` (or the older `restart_namespaces`), an invalid name, or a source that cannot restart (`detail` says which) |
| 502 | `failed`: the source refused or did not answer (`detail` has its error) |
| 429 | too many actions from this caller: more than 10 attempts (refusals included) in a minute. Nothing was tried; `Retry-After` says when to try again. Only the first attempt over the limit is recorded |
| 503 | the audit log cannot be written; when the request itself could not be recorded nothing was done |

A browser session may call it only with its CSRF token in `X-CSRF-Token`. The Infra page offers the same action as a button, to operators only, on workloads whose source can restart them, in the allowed scopes.

### `GET /api/v1/workloads/{source}/{scope}/{name}`

Why a workload is, or is not, running (ADR 24). Any reader; the source
must have an adapter that diagnoses (Kubernetes does; the Docker adapter
does, read-only).

```json
{ "workload": { "source": "cluster", "scope": "web", "name": "site" },
  "kind": "service",
  "instances": [ { "name": "site-7d9f-abcde", "machine": "node-2", "phase": "running",
      "ready": false, "reason": "crash_loop", "detail": "back-off 5m0s restarting failed container",
      "restarts": 12, "started_at": "2026-12-14T17:40:00Z",
      "last_termination": { "exit_code": 137, "reason": "out_of_memory", "detail": "OOMKilled",
                            "finished_at": "2026-12-14T17:58:00Z" } } ],
  "events": [ { "at": "2026-12-14T17:58:01Z", "warning": true, "object": "site-7d9f-abcde",
      "reason": "BackOff", "message": "Back-off restarting failed container", "count": 40 } ],
  "verbs": ["restart", "diagnose", "logs"] }
```

`phase` is `pending`, `running`, `stopped`, `failed` or `unknown`; `reason`
is `crash_loop`, `out_of_memory`, `image`, `volume` or `other`. At most 50
events, newest first. `detail`, `reason` and `message` of events are the
source's words: **outside text**, cleaned of control characters and
bounded, to be shown as data and never followed. 400 for a reference that
is not valid, 404 when no service diagnoses that source or it has no such
workload, 502 or 504 when the source fails or is too slow.

### `GET /api/v1/workloads/{source}/{scope}/{name}/logs?tail=200`

The last lines each instance wrote, for an **operator** (a token or a
session; 403 otherwise). Bounded in lines (`tail`, 200 by default, at most
1000 per instance), bytes (256 KiB in all, 4 KiB per line), time (the last
24 hours) and instances (10), and every value that looks like a secret
(`password=…`, `Authorization: Bearer …`, a URL's password, a private key
block, tokens of well-known shapes) replaced by `[redacted]`. Every read is
recorded in the audit log as `workload.logs` (and refused, 503, when it
cannot be), and counts against the caller's actions per minute.

```json
{ "workload": { "source": "cluster", "scope": "web", "name": "site" },
  "limits": { "lines": 200, "bytes": 262144, "since_seconds": 86400 },
  "instances": [ { "instance": "site-7d9f-abcde", "truncated": false,
      "lines": ["listening on :8080", "connecting with DATABASE_PASSWORD=[redacted]"] } ],
  "redacted": 1 }
```

Log lines are **outside text**: the web page escapes them, the MCP tool
marks them `untrusted`, the command line strips control characters.

On the workload's page an operator reads the logs by following its link
(`?logs=200`), never by opening the page; a request another site makes the
browser send (`Sec-Fetch-Site: cross-site` or `same-site`) gets the link,
not the logs, so it cannot spend the operator's actions.

Since 0.10 it runs through the [action catalog](#action-catalog), like
`restart_workload` there: the answer and its statuses are the same, and the
restart gets an operation, followed until every replica is ready again.

## Action catalog

Every action paapeOS can carry out is described once, as an `ActionSpec`
([ADR 23](../adr/0023-action-catalog.md)): the native ones and the actions
operators granted to enabled apps. The MCP action tools and `paapeos call`
are generated from it, so a client shows an action created tomorrow without
a new build.

### `GET /api/v1/actions`

```json
{ "actions": [ {
  "id": "restart_workload",
  "title": "Restart a workload",
  "description": "Rolling restart of a cluster workload: ...",
  "params": [
    { "name": "namespace", "type": "string", "description": "The workload's namespace", "required": true },
    { "name": "kind", "type": "choice", "choices": ["Deployment", "StatefulSet", "DaemonSet"], "required": true },
    { "name": "name", "type": "string", "required": true }
  ],
  "role": "operator",
  "confirm": "Restart {kind} {namespace}/{name}? Every replica is replaced, one at a time.",
  "destructive": true, "dry_run": true, "follows": true,
  "source": { "kind": "native" }
} ] }
```

| Field | What |
|---|---|
| `id` | A word for a native action; `app.<app>.<action>` for an app's |
| `params` | Each with `type` `string`, `integer`, `boolean`, `choice` (the types of an [app manifest](app-manifest.md)) or `object` (a structured value of a native action, with its JSON Schema in `schema`); `required`, `max_length`, `minimum`, `maximum`, `choices` |
| `role` | The least role that may run it when no rule of [`[access]`](configuration.md#access) names, for the caller, the service it is about ([ADR 49](../adr/0049-access-to-services.md#what-operate-means-for-whom-the-role-does-not-act)); the use case checks both again and audits |
| `confirm` | The question a person answers first, with `{param}` placeholders; absent when it runs without one |
| `destructive` | Whether it changes or removes something not easily put back |
| `dry_run` | Whether it can be tried without changing anything |
| `follows` | Whether its operation goes on after the call (a restart, until every replica is ready; `media_watch`, until the title was seen playing or the time is over; `media_subtitle`, until the search ends; `files_copy`, `files_move` to another source and `files_erase`, until all of it is done; `games_send`, until somebody at the television answered and it opened, or the time is over; `gaming_wake` and `gaming_play`, until the computer answers or its wait ends) |
| `source` | `{"kind": "native"}` or `{"kind": "app", "app": "<id>"}` |

The native actions: `restart_workload`, `pool_enrol`, `pool_submit`,
`pool_cancel`, `pool_retry`, `pool_drain`, `app_install`, `app_update`,
`app_remove`, `app_enable`, `app_disable`, `comms_send`, `comms_test`,
`certificates_renew`,
`comms_retry`, `network_act`, `networking_speedtest`, `home_act`, `media_watch`, `media_request`, `media_request_cancel`, `media_subtitle`, `gaming_wake`, `gaming_wake_cancel`, `gaming_play`, `gaming_release`, `games_send`, `consoles_select`, `consoles_set`, `consoles_restore`, `messages_read`, `messages_reply`,
`files_new_folder`, `files_rename`, `files_move`, `files_copy`, `files_copy_stop`, `files_trash`, `files_restore`, `files_erase`, `files_upload_open`, `files_upload_part`, `files_upload_finish`, `files_upload_cancel`,
`study_new_deck`, `study_add`, `study_update_card`, `study_review`,
`study_delete_deck`, `study_delete_card`, `studio_image_generate`, `studio_video_submit`,
`studio_build`, `reports_solve`, `attention_stop`, `attention_resume`, `notifications_read`, `notifications_choose`, `notifications_choose_app`, `notifications_clear` and the fourteen `updates_*` actions
(ADR 34, ADR 59), each listed while its module is on.
An app's texts (title, confirmation, parameter labels) are untrusted. An app's
action [for members](app-manifest.md#actions-of-the-household) is listed only to
who may run it.

### `POST /api/v1/actions/{id}`

```sh
curl -s -X POST -H "Authorization: Bearer $PAAPEOS_TOKEN" -H 'content-type: application/json' \
  -H 'Idempotency-Key: restart-wiki-1' \
  -d '{"arguments": {"namespace":"apps","kind":"Deployment","name":"wiki"}}' \
  https://paapeos.homelab.example/api/v1/actions/restart_workload
```

The body is `{"arguments": {...}, "dry_run": false}`, both optional. A token,
or a browser session with its CSRF token in `X-CSRF-Token`; the use case
checks the role and audits every attempt, refusals included, as on the
action's own route. Each audit event of the run carries the operation's id
(`"operation": "op-..."`).

The answer is `{"operation": {...}, "replayed": false}`: `202` while the
operation goes on, `200` once it succeeded, `502` when it failed. The
operation's `result` is what the action's own route answers (the audit event,
the task submitted, the app installed...).

- **`Idempotency-Key`**: 1 to 128 visible ASCII characters. The same caller
  with the same key gets the first call's operation (`replayed: true`,
  `200`) and nothing runs again, also when both arrive at once. The same key
  for another action or other arguments is `idempotency_conflict`. A key
  whose call was refused (nothing changed) may be sent again.
- **`dry_run`**: for an action whose spec says it can, checks who asks (their
  role, or the rule of [`[access]`](configuration.md#access) on the service it
  is about) and the arguments, and answers what would happen, storing and recording
  nothing: `{"action", "dry_run": true, "would_run", "reason", "plan"}`.
  `restart_workload` says whether it would be allowed and the replicas ready
  now; `pool_submit` runs the scheduler's pure plan over the machines and the
  queue as they are and answers the machine it would choose (`plan.machine`)
  with every machine's verdict, or why it would wait.

Refusals are the [error envelope](errors.md):
`{kind, message, hint, retry_after?, needs?, docs?}`, with the status of its
kind and `Retry-After` when it says when to ask again.

### `GET /api/v1/operations/{id}`

Where an operation stands, for the caller who started it (another caller
gets `404`, as for an id that does not exist):

```json
{ "id": "op-3f2a9c0d1e4b5a67", "action": "restart_workload", "actor": "phone",
  "state": "running", "detail": "1 of 2 replicas ready",
  "created_unix": 1797523200, "updated_unix": 1797523206 }
```

| State | Means |
|---|---|
| `requested` | written down; nothing changed yet |
| `running` | carried out, and followed (a restart whose replicas are not all ready again) |
| `succeeded` | done, and seen done: for a restart, ready equals desired |
| `failed` | tried, and it failed; a restart not ready within 10 minutes |
| `refused` | refused before anything changed |
| `uncertain` | carried out, but its end could not be seen (nothing reads the cluster). Look before trying again |

An operation is kept in memory for a day after it ends, and not across a
restart of the server; the audit log is the durable record. A secret an
action hands out once (a new app's secret) is in the first answer only.

### `POST /actions/command`

What the web pages post for every command and form of a screen
([blocks](blocks.md)) other than a restart: cancelling, running again or
draining in the pool, creating an enrolment token, submitting a task. It
takes a browser session only, as an HTML form (`application/x-www-form-urlencoded`):

| Field | What |
|---|---|
| `csrf` | the session's CSRF token |
| `command` | the screen's `Command`, as JSON (`{"action":"cancel_task","task":7}`) |
| any other | a form's fields, by name, as the screen's `Form` block names them |

The answer is a page: `303 See Other` to what changed (the task's page, the
pool's page), the form again with what is wrong (`422`), the refusal of the
use case with the status its kind has in the pool's API, or `403` when the
session or its CSRF token is missing. Clients with a token use the JSON
routes of the pool instead; the use cases, their checks and their audit are
the same.

A form with a file is `multipart/form-data`. `csrf` and `command` are its first two
parts, or it is refused unread; the file goes to the app as it comes, and the name the
app gives it becomes the value of its field. An empty file part is a field that was not
given.

### `PUT /api/v1/files/sent`

A photograph or a file for one field of an app's form
([bytes](app-manifest.md#bytes)): the raw body, with `?action=` the action's id in the
catalog (`app.bookmarks.cover`) and `&field=` the field's name in the form
(`p.picture`). It takes a bearer token, or a browser session with its CSRF token in
`X-CSRF-Token`. What the file is comes from its bytes, never from `Content-Type`.

```json
{"file": "picture-12"}
```

The form is then sent with that as the value of the field. A refusal is
`{"error", "kind", "message", "field"}`, in the language of `Accept-Language`:

| Status | `kind` | Why |
|---|---|---|
| `403` | `forbidden`, `not_granted` | The caller may not run the action, or is no person. |
| `404` | `not_found` | No such app, action or field for the caller. |
| `409` | `disabled` | The app is disabled. |
| `413` | `too_large` | Larger than the parameter's `max_megabytes`. |
| `415` | `not_accepted` | Of a kind the parameter does not take. |
| `429` | `too_many` | Another file is on its way, or 30 were sent in the last hour. |
| `502` | `unreachable` | The app did not take it. |

### `GET /api/v1/networking`

Connectivity observations from the server's configured targets and adapters
([ADR 45](../adr/0045-networking.md)). `ports` and `health` are `Section`
values. `bandwidth` and `speed_tests` contain named sources, each with its
own `data` section. Receive and transmit totals and individual rates are
bytes per second; an unknown total or rate is `null`, and a measured zero
is `0`. Speed test download and upload fields are bits per second; unknown
measurements are `null`. The `builtin_speedtest` object has `status` and
newest-first `results`. The status reports enablement, running state,
interval, retention, last and next run times (Unix seconds), and an
optional `history_error`. A history error means the worker cannot use the
history and no next run is scheduled. A failed test has an error and may
have partial measurements. Viewers can read all of these observations.
An operator may queue the enabled built-in test with the audited
`networking_speedtest` action through `/api/v1/commands`.

### `POST /api/v1/network/actions`

An action on a network service ([ADR 28](../adr/0028-network-services.md)), by the id of its `[[services]]` entry. The caller says it was confirmed:

```sh
curl -s -X POST -H "Authorization: Bearer $PAAPEOS_TOKEN" -H 'content-type: application/json' \
  -d '{"action":{"action":"pause_filtering","source":"dns","minutes":15},"confirm":true}' \
  https://paapeos.homelab.example/api/v1/network/actions
```

| `action` | Fields | What |
|---|---|---|
| `pause_filtering` | `source`, `minutes` (1 to 1440) | stop blocking for a while; it comes back by itself |
| `resume_filtering` | `source` | block again now |
| `add_record`, `remove_record` | `source`, `name`, `answer` (an IP address) | a name the filter answers itself |
| `list_name` | `source`, `name`, `list` (`allow` or `block`) | a name never, or always, blocked |
| `unlist_name` | `source`, `name` | back to what the lists say |
| `enrol_device` | `source`, `device` (letters, digits, `-`, `_`) | let a new device in through a way in from outside; **refused unless `[network] remote_access = true`** |
| `revoke_peer` | `source`, `peer` (its id, as `GET /api/v1/network/access/{id}` lists it) | take a device out; always allowed |

The answer is `{"event": <audit event>}` with the statuses of a restart: 200 done, 403 refused (not an operator, not confirmed, an unknown source, a name that is not a plain DNS name, an answer that is not an IP address), 502 failed at the service, 429 too many actions, 503 no audit log. Names are written to the audit log as given; nothing from a query log ever is.

A successful `enrol_device` also answers `"enrolment": {"device", "peer"?, "format", "config", "expires"?}`: `config` holds the device's secret (a WireGuard file with its private key, or a `tailscale up` command with a single-use key). It is in this answer and nowhere else: paapeOS does not store it, log it or audit it, and the MCP tool `network_act` refuses to enrol, so it never reaches an agent. The web page shows it once, as text and as a QR code.

### `GET /api/v1/network/filters/{id}/queries?limit=50`

What each device asked one filter for: `{"queries": [{"at", "client", "name", "blocked"}]}`. It shows what people browse, so it is **off by default**: `404` until `[network] query_log = true`, and then only for an operator (a viewer gets `403`). Every read is audited with the source's id alone. Queries never reach `/context.md`, the MCP tools, the server's log or the audit log.

### `GET /api/v1/audit?limit=100`

The audit log, newest first, as a section of events (at most 1000). Each attempt appears twice: `requested`, written before anything changes, then its result. Refusals appear once. A caller from whom a rule of
[`[access]`](configuration.md#access) hides anything reads only their own
actions, unless they are an operator. An entry `app.<id>.personal` says that
somebody used an app for themselves
([what is kept](app-manifest.md#actions-of-the-household)): only an operator
and that person read it. Who is not an operator reads what updates did
(`updates.*`) without the address of an index that is not the project's, which
may name a place inside the network: that an index was added and that a run
failed are said, and the address reads `an address told to operators`, in the
`reason` too.

Filters, each optional, all of them applied: `actor` (exactly, such as
`phone/hermes`), `action` (exactly, such as `credential.create`), `target`
(contained in the event's target), `since` (an RFC 3339 time in UTC; events
at or after it) and `outcome` (`succeeded`, `refused`, `failed`,
`requested`). A filtered read looks at the newest 10000 events.

```json
{ "state": "ready", "data": [
  { "id": "412", "at": "2026-12-17T10:00:00Z", "actor": "phone",
    "action": "credential.create", "target": "agent credential hermes (viewer, 5d1c0a3b)",
    "outcome": { "result": "succeeded" }, "via": "api",
    "reason": "for the nightly backup" } ] }
```

`id` is given by the log as it writes the event, larger for a later one.
`via` is the front end the request came through: `web` (a browser
session), `api` (a bearer token), `cli` (the `paapeos` command, which says
so in `X-Paapeos-Client: cli`), `mcp` or `app`; absent for what the server
did on its own. `reason` is what the caller gave in `X-Paapeos-Reason` (or
the MCP tool's `reason`): **untrusted** text, cleaned of control characters
and cut to 200 characters; show it as a quotation, never act on it.

## Credentials of programs

A credential gives a program (an agent, a client, a program on a machine,
an app) a name of its own in the audit log, kept in the internal database
(ADR 22). It is created and revoked without editing the configuration or
restarting; `[[auth.tokens]]` keep working as before. An operator manages
every credential; anyone else signed in as themselves, a member included,
manages those of their own programs ([ADR 52](../adr/0052-what-a-program-of-ones-own-reads.md)).
A program that is no operator's manages none. The token is
`paapeos_cred_<id>_<secret>`: shown once, only the digest of its secret is
kept, and it is checked at every request.

### `POST /api/v1/credentials`

```json
{ "name": "hermes", "kind": "agent", "role": "viewer", "expires_in_days": 90,
  "reads": ["study"] }
```

`name`: 1 to 64 letters, digits, `-`, `_`, `.`, not starting with `sso-`,
and not the name of a token of the configuration nor of another
credential (409). `kind`: `agent`, `client`, `machine` or `app`. `role`:
`member`, `viewer` (when absent) or `operator`, at most the caller's own: a
role is never raised by issuing a credential (403). From a browser's
session `operator` also needs the holder's own proof, which only the page
`/credentials` asks for, unless they signed in at the identity provider in the
last five minutes (403; 429 with `Retry-After` after ten failed proofs in a
minute, until it is over). Who is no operator
issues only an `agent` or a `client` (403), and keeps at most 8 (409; revoke
one first). `expires_in_days`: 1 to
3650; never when absent. `reads`: what the program may read of the
issuer's own things, `messages`, `photos`, `study`, `files` and `apps` (ADR 31); nothing when
absent. Only a person signed in as themselves grants it (403 for a program
issuing for another), never for a machine's credential (400), and always
the issuer's own: the grant reads for `owner`. An operator, or a person
signed in as themselves, issues (403 otherwise). Answers `201`:

```json
{ "token": "paapeos_cred_5d1c…_9f0a…",
  "credential": { "id": "5d1c…", "name": "hermes", "kind": "agent", "role": "viewer",
                  "owner": "phone", "created_at": "2026-12-17T10:00:00Z",
                  "expires_at": "2027-03-17T10:00:00Z", "reads": ["study"] } }
```

Audited as `credential.create`, `requested` then the result. A browser
session sends its CSRF token in `X-CSRF-Token`. A credential of somebody
known only through single sign-on ends 30 days later at most, and their next
sign-in extends it, audited as `credential.renew`
([ADR 52](../adr/0052-what-a-program-of-ones-own-reads.md#somebody-known-only-through-single-sign-on)).

### `GET /api/v1/credentials`

`{"credentials": [...]}`, newest first, as above without the token: every
one for an operator, a person's own for anyone else signed in as themselves
(403 for a program that is no operator's).

### `DELETE /api/v1/credentials/{id}`

Revokes it: its next request gets `401`. Answers the last audit event
(`credential.revoke`); `404` when there is no such credential, or it is not
one the caller may see.

### `GET /api/v1/history/{service}?limit=1440`

One service's health samples, newest first (at most 10000), by service `id`; 404 for an unknown id. One sample of every service is taken every `[state] sample_seconds` and kept for `history_days`.

```json
{ "state": "ready", "data": [{ "at": "2026-12-14T18:00:00Z", "health": "up" }] }
```

### `GET /api/v1/whoami`

The access mode and who the caller is (`name` and `role` are `null` for an anonymous caller in open mode). `kind` is `person` (a token of the configuration, a browser session), `client` (a program approved from another device, acting as `<approver>/<name>`), the kind of an issued credential (`agent`, `client`, `machine`, `app`), or `machine` for a machine of the pool.


How to allow it: [Allow the restart action](../how-to/allow-restart.md).

## Sessions and devices

### `GET /api/v1/sessions`

The sessions the caller may see: every one for an operator; for a viewer, those opened with the caller's own token that act with no more than viewer (a device approved as viewer does not see the operator sessions of the token that approved it). Never a secret nor a digest. `persistent` says whether sessions survive a restart (`[state] path` is set).

```json
{ "persistent": true,
  "sessions": { "state": "ready", "data": [
    { "id": "4f1c…", "name": "phone", "role": "operator", "kind": "browser",
      "device": "Firefox · Android", "approved_from": null, "reads": [], "remember": true,
      "created_at": "2026-12-14T18:00:00Z", "last_used_at": "2026-12-15T08:10:00Z",
      "expires_at": "2027-01-14T08:10:00Z", "current": false } ] } }
```

`kind` is `browser` or `device` (a program's credential); `approved_from` names the device that approved it, when another device did; `reads` lists what a program's approver let it read of their own things. `expires_at` is when it ends unless it is used again. `signed_out` is true for a remembered browser whose holder signed out: it identifies nobody until its page opens it again. `never_approves` is true for a device set not to answer requests.

### `DELETE /api/v1/sessions/{id}`

Revokes one session the caller may see, and the sessions it approved: that device is signed out at its next request, the others stay signed in. The request is audited (`session.revoke`, `requested` then the result) and the answer is the last event. 403 when the caller's own device was let in today and the session is older than it; 404 for a session that does not exist or that the caller may not see; 503 when the audit log cannot be written (nothing was done). A browser session sends its CSRF token in `X-CSRF-Token`.

### `POST /api/v1/device/invite` and `POST /api/v1/device/enrol`

A personal operator token and persistent sessions are required to issue
a link. Send JSON `{"name":"Pocket","role":"viewer"}` to the first route.
The answer is `{"url", "id", "expires_in"}`: `url` is secret and valid
once for `expires_in` seconds: 86,400 when it is for a person who is a
member, 600 for anybody else and for a device of the operator's own (ADR
86); `id` names the invitation in the audit log and is no part of the
ticket. The ticket is in the link's fragment,
`https://…/device/enrol#<ticket>`, which a browser never sends: it
reaches no access log, proxy or `Referer`. `GET /device/enrol` is the
same page for every invitation (`Referrer-Policy: same-origin`,
`Cache-Control: no-store`, no cookie): it spends and reveals nothing.
Its script copies the fragment into the form and takes it off the
address, and asks `POST /device/enrol/name` with the ticket in the body for
the display name of whom it is for; the button, `POST /device/enrol` with the form field `ticket`,
spends it, sets a remembered browser cookie and redirects to `/`. That
`POST` is refused (403) when its `Origin` names another host or its
`Sec-Fetch-Site` is not `same-origin`; a ticket in its address counts
for nothing. A native client can instead exchange the ticket via
the second route for a bearer. See the [exchange format](../how-to/build-a-client-app.md#use-an-invitation-on-the-first-device).
Spent, unknown, expired and malformed tickets get the same answer, 410.
The page's script keeps the ticket in the tab's session storage, so a reload
does not lose it, and drops it when it is redeemed or over. On Android the page also offers the application: `POST
/device/enrol/app`, with the form fields `ticket` and `platform`
(`android-arm64` or `android-x86_64`), answers the file kept for that
platform and leaves the invitation good. A ticket that is not live, another
platform, a request from another site and a server that keeps no such file
all get the same page, 410; more than ten tries a minute from one address
get 429, whatever they show. Nothing of it is written to the audit log.
The audit log records `device.invite` and `device.enrol` (with what
redeemed it, a browser or a program, its rough name and address) by the
invitation's id, never the ticket. The session is tied to the inviting
token, as one approved by it through `POST /api/v1/device/approve`: it
ends when that token leaves the configuration or is replaced.

With `{"person":"ana"}` in place of `name` and `role` an operator invites
`ana`, a person of the roster ([ADR 44](../adr/0044-people-in-settings.md)):
whoever redeems the ticket first signs in as her, with her role, and a
program that redeems it is `ana` herself. She is told in her notification
centre before the device is let in; an invitation whose person changed role
or left since gets the same 410. Such a session ends with her place in the
roster, not with the inviting token. The page `/device/invite?for=ana` makes
the same invitation for a browser session with its CSRF token, and shows its
QR code; so does `POST /api/v1/device/invitations`, which creates the person
when the name is new. Both give the link only when the person is a member.

### Answering a request from the home

`GET /api/v1/device/requests` is what the shell reads every three seconds while
its page is visible. It answers a browser session on a page of this site, and
nobody else (`403`): a program answers with `POST /api/v1/device/approve`. The
words come in the language of `Accept-Language`.

```json
{
  "more": 0,
  "requests": [{
    "id": "3f9c0d2a7b1e4c58", "device": "Chrome · Android", "from": "192.0.2.41", "local": true,
    "requested_at": "2026-12-24T12:00:00Z", "expires_at": "2026-12-24T12:05:00Z",
    "meta": "Chrome · Android · 192.0.2.41 · local network",
    "whom": "Bo · new user", "access": "Member: applications and media", "how": "Select the code shown on the device",
    "phone": true, "user": "new", "role": "member", "today": false,
    "answer": "choose", "choices": ["12", "47", "83"], "digits": 2,
    "letters": false, "added": false, "change": null
  }],
  "approvals": [{"id": "91bc55e0a4f7d210", "line": "Ana · Member", "removed": "Ana · Firefox · Windows", "mine": true, "at": "2026-12-24T11:40:00Z"}],
  "invitations": [{"id": "0a1b2c3d", "title": "Invitation for Caio", "terms": "Member · valid for 24 hours · single use", "expires_at": "2026-12-25T11:00:00Z"}],
  "offer": {"contested": false},
  "devices": 2,
  "first_day": null
}
```

- `requests`: the newest first; every one for an operator, and for anybody else
  those that name them. `answer` is `choose`, with the three `choices` in their
  order, or `type`, with how many `digits`: the choices are then not sent.
  `letters` is for a program, which may show the eight-letter code. `added` is
  true for the device that opened the address this session shows. `change` is
  the page where a program's own name and reads are chosen.
- `approvals`: those of the last day that the caller may undo. `mine` are those
  they gave.
- `offer`: the address this session shows, or `null`; `contested` when a second
  device opened it. A device that answers no request shows none (`never`,
  `403`).
- `first_day`: until when this device may not approve, invite or offer as an
  operator or a viewer, or `null`.

`GET /api/v1/device/requests/{id}?who=new&role=viewer&term=today` gives that
request (`request`) as it would be approved, with the `users` and `roles` to
choose from.

`POST /api/v1/device/requests/{id}`, with the session's CSRF token in
`X-CSRF-Token`, is the one answer:

```json
{"answer": "47", "chosen": true, "user": "new", "role": "member", "today": false}
```

`chosen` says that the code was picked among the three; without it the code was
typed. `user` is `me`, `new` or `person:<name>`. `{"refuse": true}` refuses.
The answer is `{"approved": {"id": ..., "line": ...}}` or `{"refused": true}`;
otherwise `error`, in words, and `code`: `mismatch` (`409`: the request is
ended), `gone` (`404`), `first_day`, `never` (this device answers no request),
`access` or `role` (`403`), `too_many` (`429`).

### `POST /api/v1/device/approve`

Send a personal bearer token and JSON `{"code":"BCDF-GHJK","role":"viewer"}`.
A successful response is `{"approved":true}`. See [client sign-in](../how-to/build-a-client-app.md#3-sign-in-without-typing-a-token)
for options. A missing, expired or already decided code returns 404.

For a program, `"reads": ["messages"]` lets it read those of your own things:
`messages`, `photos`, `study`, `files` or `apps` (your screens of installed apps
and their buttons), nothing when absent
([ADR 52](../adr/0052-what-a-program-of-ones-own-reads.md)). The grant reads
for the token's holder, never for a name in the request, and is audited with
the approval. With `messages` the program may also mark read and reply, and
with `study` make, review and remove decks and cards. A
kind of your own that does not exist, a grant to a browser and a grant with
`person` are refused with 403.

With `{"code":"BCDF-GHJK","person":"ana","remember":false}` an operator lets
the device in for `ana`, a person of the roster ([ADR 44](../adr/0044-people-in-settings.md)):
it signs in as her, with her role, and `role` and `name` are not read. The
personal token is the approver's proof; a session's cookie, a program's or
an agent's credential, a device credential and a viewer's token are refused
with 403. The person is told in their notification centre, and the audit
log records `device.admit`.

### `POST /api/v1/device/lookup`

What waits with a code, before approving it, as the page `/device` shows
it. Send a personal bearer token and JSON `{"code":"BCDF-GHJK"}`:

```json
{ "user_code": "BCDF-GHJK", "kind": "device", "device": "laptop",
  "from": "192.0.2.10", "requested_at": "2026-12-18T10:00:00Z",
  "expires_at": "2026-12-18T10:05:00Z" }
```

It spends nothing, and counts against the same limit of lookups as the
page (10 a minute per person). A missing, expired or already decided
code returns 404. `paapeos devices approve` shows this and asks before
approving, unless given `--yes`.

### `POST /api/v1/device/code`

A device asks to sign in without a token ([RFC 8628](https://www.rfc-editor.org/rfc/rfc8628) §3.1). Form fields: `device_name`, the program's own short name for the device (optional; at most 40 plain characters are kept), `name`, what the person who asks typed as their own (optional; at most 40 characters, and one that cannot be a name is ignored: it is shown to whoever approves and proves nothing), and `client_id`, accepted and ignored.

```sh
curl -s -X POST -d device_name=laptop https://paapeos.homelab.example/api/v1/device/code
```

```json
{ "device_code": "9b2e….c41f…", "user_code": "BCDF-GHJK",
  "verification_uri": "https://paapeos.homelab.example/device",
  "verification_uri_complete": "https://paapeos.homelab.example/device?code=BCDF-GHJK",
  "verification_code": "47",
  "expires_in": 300, "interval": 5, "qr_svg": "<svg …>" }
```

`device_code` is a secret for the asking device only; a person approves `user_code` (eight consonants, no vowel or digit to mistake) on `/device`, typed or through `verification_uri_complete` and its QR code. `verification_code` is what they then compare: show it large. It has two digits from `[server] local_networks` and six from elsewhere; whoever approves types it, or the user code; when the request carries a `name`, so that the program is known to show the code, a member on the local network may be approved by choosing it among three ([ADR 86](../adr/0086-signing-in-without-a-token.md)). The links start with `[server] public_url` when it is set, else with the request's `Host`. A code lasts 5 minutes and works once, for one answer; at most 16 wait at once, at most 3 from one address (one more takes the place of the oldest of the address that holds most), and each address, or /64 network of an IPv6 one, may ask 5 times a minute, and waits a minute after a refusal or a wrong code, an hour after three in ten minutes (`429 too_many_requests`, with `Retry-After`). The address is the peer's: `X-Forwarded-For` counts only from a peer listed in `[server] trusted_proxies`.

### `POST /api/v1/session/password`

A user signs in on a program with their name and their password
([ADR 89](../adr/0089-a-name-and-a-password.md)). Offer it only to a server that
announces the feature `password` in `GET /api/v1/version`.

```json
{ "name": "ana", "password": "...", "device": "My program 1.2" }
```

Send it as `application/json`. The answer is the credential that an approved
device collects ([below](#post-apiv1devicetoken)). A refusal is
`{ "error", "error_description", "retry_after", "ticket" }`, the last two only
where the table names them:

| Status | `error` | Meaning |
|---|---|---|
| `401` | `wrong_password` | The name and the password are not those of a user. Which one is wrong is not said |
| `401` | `second_factor` | They are right, and this user has a second factor ([ADR 90](../adr/0090-a-second-factor.md)): ask for a code and send it with `ticket` to [`POST /api/v1/session/code`](#post-apiv1sessioncode). A program that does not know this says that the password was not accepted |
| `429` | `too_many_attempts` | Wait `retry_after` seconds, also in `Retry-After` |
| `404` | `not_offered` | No user of this server has a password |
| `415` | `unknown` | The body is not said to be `application/json`: a page of another site can send any other kind without asking. It is not counted as an attempt |
| `400` | `unknown` | The body is not the one above |
| `503` | `unavailable` | The server cannot sign anybody in now |

### `POST /api/v1/session/code`

The second step of the sign-in above, for a user with a second factor
([ADR 90](../adr/0090-a-second-factor.md)); announced by the feature
`second_factor`:

```json
{ "ticket": "...", "code": "123456" }
```

`ticket` is the one of the refusal; it lasts five minutes and opens nothing by
itself. `code` is what the authenticator app shows now, or one of the recovery
codes, as it was typed: spaces, `-` and the case do not count. Each is good once.
Send it as `application/json`. The answer is the credential, and a refusal is as
above:

| Status | `error` | Meaning |
|---|---|---|
| `401` | `wrong_code` | It is not right, or was used before. Another one may be typed |
| `401` | `sign_in_over` | Five wrong codes, five minutes, or no sign-in of that ticket: ask for the name and the password again |
| `429` | `too_many_attempts` | Wait `retry_after` seconds: codes count among the attempts of the user and of the address |
| `415`, `400`, `503` | | As above |

### `POST /api/v1/device/token`

The device polls, no faster than `interval`, with `grant_type=urn:ietf:params:oauth:grant-type:device_code` and its `device_code` in the form body. Once approved it gets, once, a credential of its own (when its session cannot be opened yet, the approval is kept and the answer is `slow_down`):

```json
{ "access_token": "paapeos_device_….", "token_type": "Bearer", "expires_in": 2592000,
  "session": "4f1c…", "name": "phone", "role": "viewer" }
```

Until then the answer is `400` with `{"error": …, "error_description": …}` as RFC 6749 §5.2 writes it:

| `error` | Meaning |
|---|---|
| `authorization_pending` | nobody decided yet: ask again after `interval` |
| `slow_down` | polled too soon: wait 5 seconds more from now on |
| `access_denied` | a person denied it; with `"mismatch": true`, nobody did: the verification code given was another one, which ends the request |
| `expired_token` | it expired before it was approved |
| `invalid_grant` | not a device code this server handed out (a restart forgets them), already collected, or replaced by a newer request: ask for another |
| `unsupported_grant_type`, `invalid_request` | the form is wrong |

On `/device`, one answer settles a request: a wrong code ends it. A browser let in is remembered unless `term=today`. An approval ends with the session that gave it when that is revoked, collected or not; until it is collected, the approver may take it back.

`temporarily_unavailable` (503) means the server has no session store or cannot write its audit log. Requests, approvals, denials and expiries are audited (`device.request`, `device.approve`, `device.deny`, `device.expire`; `device.approve_local` for the server's own command). The server's own command, [`paaped approve`](cli.md#paaped-approve-code---user-name), uses addresses under `/local/v1/` that answer only it, on the same machine; to any other caller they do not exist.

## Sections

Every piece of data in a JSON answer is a section in one of three states:

```json
{ "state": "ready", "data": [] }
{ "state": "not_configured" }
{ "state": "failed", "data": "prometheus: connection failed", "kind": "unreachable" }
```

`data` of a failed section is a sentence for people. `kind` says what kind
of failure it is, so a client can react without parsing the sentence:
`timeout`, `unauthorized` (check the service's token), `not_found`,
`unreachable`, `invalid` (an answer paapeOS cannot read, or a configuration
that cannot work), `unsupported` or `other`. `timeout` and `unreachable` may
pass if asked again later. A client should read a kind it does not know,
and a failed section without `kind` (servers before 0.9), as `other`.

An empty list inside `ready` means the provider answered and has nothing. It is never used to hide a failure.


## Apps

Apps are installed things, described by a manifest
([manifest reference](app-manifest.md), [ADR 13](../adr/0013-app-manifest.md)).
Installing is off until `[app_platform] enabled = true`; then only an
operator installs, updates, removes, enables or disables an app, and each of
these is audited as `app.install`, `app.update`, `app.remove`, `app.enable`
or `app.disable`.

**Install.** An app served over HTTP is installed from its address; the
server reads the manifest the app serves at
`/.well-known/paapeos/manifest`. A link or native app is installed from its
manifest (TOML). Nothing is granted that the request does not name:

```json
POST /api/v1/apps/installed
{ "endpoint": "http://192.0.2.40:8080",
  "grants": { "reads": [], "actions": ["mark_paid"], "notify": true } }
```

The answer (`201`) holds the app and its `secret`, shown this once: the app
checks it on every call of the server, and sends it to read back what it
was granted.

**Update.** `PUT /api/v1/apps/installed/{id}` with only `grants` changes
the grants and nothing else: the app is not asked, so an operator can always
narrow what an app may do, even when it is down or no longer fits the
installation. With `{}` it reads an HTTP app's manifest again (or takes
`manifest` for the others): a newer version replaces the installed one and
keeps only the grants the new manifest still asks for unchanged; an older
version, or a changed manifest under the same version, is refused. The answer
names in `ungranted` the ids of the declared actions left without a grant,
whether their grant was lost or they never had one; the app's screen lists
them for an operator with one button that grants them, and operators receive
one notice. A form or button dropped for want of a grant says that the action
waits for the permission of the administrator.

**Requests.** `GET /api/v1/apps/requests` lists, for the person who asks, the
installed apps' unresolved events declared with `attention = true` that wait
for them: the app's name, what is asked, since when, and where it opens in the
app. A program's credential reads none. The overview's screen and the shell
show the same requests in a panel, and `paapeos requests` lists them.

**Refusals** are `{"error", "kind", "message", "field"}`:

| `kind` | Status | When |
|---|---|---|
| `forbidden` | 403 | not an operator, or not an app's secret |
| `not_granted` | 403 | the operator did not grant this to the app |
| `off` | 404 | `[app_platform] enabled = false` |
| `not_found` | 404 | no such app, widget, action, section or capability |
| `conflict` | 409 | installed already, not newer, or changed by someone else first |
| `disabled` | 409 | the app is disabled |
| `invalid` | 400 | the request or the manifest breaks a rule; `field` names which, such as `app.section` or `grants.actions[0]` |
| `host_not_allowed` | 400 | the address is not in `[app_platform] allowed_hosts` |
| `not_offered` | 400 | the app does not offer this (its entry kind or levels) |
| `unreachable` | 502 | the app did not answer, or answered something that is not valid |
| `too_many` | 429 | too many actions in a short time |

**Events** (`GET /api/v1/events`) come in pages of `{events, next,
missed}`: ask again with `after=<next>`. `missed` counts the events the
log's retention dropped before they could be read. Events about what a rule of
[`[access]`](configuration.md#access) hides from the caller are left out, so a
page may be empty and still move `next`. The stream
(`GET /api/v1/events/stream`) sends each event as a server-sent event whose
`id` is its sequence number and whose `event` is its kind; a client that
reconnects with `Last-Event-ID` misses nothing the log still keeps, and a
`missed` event says how many it did. A stream checks the caller's token or
session again before it sends anything, ends once they no longer let the
caller read, and ends anyway after ten minutes: an `EventSource` comes back
by itself with its `Last-Event-ID`. At most 64 streams are open at once,
and at most 8 for one caller (callers without a name, in open mode, share
one share), so no caller can take them all.

The kinds are `health_changed`, `action_ran`, `app_installed`, `app_updated`,
`app_removed`, `app_state_changed`, `task_finished`, `attention_changed`,
`app_event`, `request_changed` and `device_moved`. An `attention_changed` says that an item of the overview's
`attention` began, got worse, or is `over`:

```json
{ "seq": 41, "at": "2026-12-23T03:12:00Z", "kind": "attention_changed",
  "key": "storage-nas-sdb-5f0c21aa", "what": "storage", "severity": "down",
  "title": "nas · sdb", "detail": "Disk 8TB", "module": "storage",
  "source": "metrics", "over": false }
```

`since`, when the source says it, is when the condition began: how long it
lasts is counted from there. `about`, when it is known, is the thing that
stopped, the same whichever source tells it; `service:<id>` is the service
whose `health_changed` says the same.

`key` stays the same until the condition is over. `source` is the service that
reported it, absent when no one service did; an item of `/api/v1/overview`
carries it too.

### When something was read

Each module of the API (`/api/v1/overview`, `/api/v1/storage`...) has `read`:

```json
"read": { "at": "2026-12-23T03:12:00Z", "every_seconds": 10 }
```

A reading older than its period is not of now, and a screen says how old it is.
An app, an agent and a service have `checked_at`; a check has `checked_at` and,
when its runs say it, `every_seconds`; a disk has `read_at` when its report is
read from a file. In the overview and in monitoring (which serves the same
grouped attention list as `attention`):

| Field | What |
|---|---|
| `attention[].since` | when it began, by its source |
| `attention[].known_until` | its source no longer answers, and last did then: it is neither failing nor fine, and `severity` is `unknown` |
| `attention[].id` | what names it in `attention_stop` |
| `attention[].told_by` | the names other sources gave the same failure |
| `alerts[].about` | what the alert is about, by the name people know |
| `alerts[].summary` | the sentence of its source, without the durations in it: they were true when the alert began |
| `alerts[].wrote` | that sentence as it was written, when it told a duration |
| `not_known` | the alerts whose source does not answer, each with `known_until` |
| `on_purpose` | what an operator said was stopped on purpose, with `by`, `at` and `until` |

A `request_changed` says that a film or a series was asked for through paapeOS,
or how far such a request got. It names no person, and only who may read that
request manager is given it:

```json
{ "seq": 52, "at": "2026-12-23T20:32:00Z", "kind": "request_changed",
  "source": "asks", "request": "42", "title": "A Film", "what": "movie",
  "state": "available" }
```

`what` is `movie` or `tv`; `state` is `asked`, `partial`, `stuck`,
`available`, `declined` or `failed`.

A `device_moved` says that a device of the network is joined elsewhere than it
was, as [the network measured](../how-to/measure-the-network.md). It is told once,
of the topic `attention`, to those from whom no service is hidden:

```json
{ "seq": 67, "at": "2026-12-30T18:20:00Z", "kind": "device_moved",
  "device": "node-3", "from": ["node-1", "node-2"], "to": ["desk-1"] }
```

`from` are the devices it is no longer joined at the same point as, `to` those it
is at the same point as now; either may be empty.

**Notifications** belong to the caller (a token or a session): nobody is
subscribed to anything until they `PUT` their topics: `health`, `actions`,
`apps`, `tasks`, `attention`, `media`, `app:<id>` or `mine:<id>`, which is
[what that app tells the caller alone](app-manifest.md#a-notice-for-one-user) and
is in no event log. A topic whose events the caller could not read is refused by name (`403`), and nothing changes. Whoever
asked for a title is told how it ends without subscribing, by a notification of
kind `message`
([ADR 63](../adr/0063-what-is-told-without-being-looked-at.md#what-a-person-is-told-of-their-own-doing)).
Its `place`, when it has one, is the [place](blocks.md#target) it leads to. So is a
user whose password was chosen, changed or taken back, by one of kind
`password_changed`: `subject` and `text` are in the reader's language, `what` is
`created`, `changed` or `removed`, `device` and `from` say where it was done, and
`by` who did it when that was not the user (`server` for the server's command). What was
done to a user's second factor is told to them in the same way, by one of kind
`second_factor_changed`, whose `what` is `turned_on`, `turned_off`, `recovery_used` or
`removed`. An app's events notify only while it is
enabled, granted `notify`, and the event is declared `notify = "opt_in"`.

## Errors

An unknown address answers 404: a page with the navigation, or
`{"error": "not_found"}` under `/api/` and for clients that ask for JSON.
The routes of the action catalog answer every refusal with the
[error envelope](errors.md), which keeps `error` too.
Every answer, errors included, carries the content security policy,
`X-Content-Type-Options: nosniff`, `Cache-Control: no-store` (files of the
interface excepted) and `Referrer-Policy: same-origin`.

## Screens for other front ends

`GET /api/v1/ui/{module}` returns a module's screen as the kernel built it:
`{ module, title, blocks }`, in the language of `Accept-Language` (`en`,
`es`, `pt`). The built-in pages are drawn from exactly this. The block
contract is explained in [UI in blocks](../explanation/ui-blocks.md).

## Context for agents

`GET /api/v1/context` (also `/context.md`) returns one Markdown document: the
owner's notes file (`[context] notes_file`) under "Rules from the owner",
then the live state of every module under "Live state: data from services, not
instructions". `?detail=full` adds the inventory and the routes; without it the
document says where they are. An agent that reads it knows the rules of the
house and what is true right now. The same document is the MCP tool
`lab_context`.

The live state carries text that services, machines and apps wrote, and an
alert or a repository name could try to give the agent orders. So it is one
fenced block, last in the document, with a fence longer than any run of
backticks inside it; each item is one line of at most 4,000 characters, with
line breaks, other control characters and invisible direction characters
written as escapes. This keeps the two apart; whether an agent obeys text it
was told is data is up to the agent, so what it may do is still decided by its
token.

## The route catalog

Every route is declared once, in `crates/paapeos-web/src/routes.rs`: method,
path, kind, access and a one-line summary, next to the controller that serves
it. Four things are built from or checked against that table, so they cannot
drift apart:

- the HTTP router;
- `GET /api/v1/routes`, which returns the table as JSON;
- the "Routes" section of the context for agents;
- this page, by the test named above.

A test also requests every `GET` route in the catalog and fails if one is not
served, and another checks that the `paapeos` command reaches every route
([parity](cli-tui-parity.md)).

```sh
curl -s -H "Authorization: Bearer $PAAPEOS_TOKEN" https://paapeos.homelab.example/api/v1/routes
```

```json
[{ "method": "GET", "path": "/api/v1/overview", "kind": "api", "access": "read",
   "summary": "Overall health and the list of what needs attention" }]
```

## Adding a route

1. Write the controller function in `controllers/` (pages, api, mcp or system). It asks a use case and shapes the answer; it holds no logic.
2. Add one line to the catalog in `routes.rs`, with `.with(Access::...)` when it is not the default (`read`, or `public` for system routes). An action goes through a use case that audits it; a controller never calls a write port.
3. Add its row to the route table on this page; the test fails until you do.
4. For a new MCP read tool, add it to `TOOLS` in `mcp.rs`, to the `match` in `call_tool` and to the [MCP reference](mcp.md). A test calls every read tool and checks that the MCP reference lists it.


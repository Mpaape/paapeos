# 64. Films and series in the browser and the applications

Date: 2026-12-22. Status: proposed.

## Context

The media servers' catalogue, with its shelves, seasons and pictures
([ADR 48](0048-media-direct-play.md#the-catalogues-shape)), was built for the
television. On a phone, on a computer and in the portal the media screen
showed a library as a title and a count that led nowhere, and a member could
not open that screen at all. The Android and desktop applications draw the
same shell, so the gap was three clients wide
([#121](https://github.com/Mpaape/paapeos/issues/121)).

The media module's screen is for whoever looks after the house: downloads,
indexers, what is missing. What a family wants is another thing: what to go
on with, and what there is.

## Decision

The browser and the applications read the catalogue through paapeOS, each
person in their own view, as three places drawn by the server in blocks:
films and series (`media_home`), a library (`media_library`) and a title
(`media_title`). The shell, the classic pages and the terminal draw them; no
front end has a script or a page of its own for films.

**Who.** Whoever browses media: viewers, operators, and members over the
sources a rule of access grants them ([ADR 49](0049-access-to-services.md)).
A house without accounts is asked to sign in, as the catalogue's routes
already do. The media module's own screen stays for viewers and operators. A source that
is not theirs, a library or a title of it, and its pictures answer as ones
that do not exist. An id that is not letters, digits, `-` or `_`, at most 64,
never reaches an address.

**Pictures** are served by paapeOS, sized, at a path of paapeOS. No page and no
screen holds an address or a token of the media server, so a source that
fails is named and its error is not written. Three widths are asked for: 320
for a poster, 480 for a wide picture in a row, 1280 for the one at the top.

**What a page shows.** Only what the source reported. An episode's page also
reads its series and its season, to list the episodes that follow and the
other seasons; when either cannot be read, that part is left out.

**The look.** Three styles of card are added to the contract: `feature` (one
thing large, its words where its picture ends), `shelf` (posters in a row that
slides) and `still` (wide pictures in such a row). An older client reads each
as unknown and draws plain cards. The link to all of a library is the last
card of its row; the shell places it at the end of the heading.

**A browser never plays through paapeOS.** The ticket of a stream is for an
approved device ([ADR 48](0048-media-direct-play.md)). Watching from these
pages is handed to a player of the house or to the media server's own page
([ADR 62](0062-the-house-around-the-players.md)).

### Asking and following

Two more places, in the same blocks and for the same people: `media_requests`
and `media_ask`.

- **Requests** follows what was asked ([ADR 62](0062-the-house-around-the-players.md))
  in three groups: on their way, needs attention, arrived. A stopped one says
  why and what follows, in a family's words; the manager's own sentence is for
  who operates the lab. An arrived title opens when a catalogue has it. A
  source that did not answer is named, and nothing is then claimed to be empty.
- **Search** shows what the house has first, then what can be asked for. The
  button asks through the action `media_request`
  ([ADR 23](0023-action-catalog.md)) and is drawn only for who that action lets
  ask, by role or by a rule of access; a device allowed by
  `media_request_sessions` alone asks on the television, not here. It always
  has its question, which is the confirmation the action is sent with.
- **Ways to them.** The home of the shell and the navigation of the pages,
  when a request manager is configured; the end of films and series; and the
  requests listed on the media screen, which say where each one is.
- **The look.** One more style of card, `row`: cards one under another with a
  small picture at the side. The titles to ask for are a table with a button;
  the shell draws it as cards.

**What is chosen before asking.** A third place, `media_wanted`, is one title of
a request manager: its missing seasons, all ticked, and the language of a
subtitle, then the button. The button of the search leads there for a series,
and for a film when a subtitle can be asked for; with a manager that does not
tell its titles it asks at once, as before. What the house has, or asked for,
is said and not offered. A form gained a kind of field for it, `many`: any of a
few values.

**Taking a request back.** The request manager answers to paapeOS's own key, so
its permission proves nothing about a person. paapeOS keeps who asked, by the
key that is that person's alone, and lets only them, or an operator, cancel,
until something arrived. Anybody else is answered as for a request that does
not exist. The button is on the request's own card, which can now hold a
command, and its question says that nothing downloaded is deleted. The same
record holds the subtitle asked for with the title; it is searched for once,
with that person's rights at that moment, when the whole request arrived. It is
kept under `media/requests/`, apart from the record of whom to tell how the
request ends ([ADR 63](0063-what-is-told-without-being-looked-at.md)), which goes
as soon as that was told.

## Watching from a title's page

A film's and an episode's page offers what a browser can do with a title it
does not play: tell a player of the house to, open it in the media server's
own page, and see its subtitles or ask for one. A series' and a season's page
offers the first for the episode that comes next. All of it is blocks, so no
front end learns anything new.

- **Who may name another device** is what the action asks: the role, or a rule
  that grants `operate` on the source ([ADR 49](0049-access-to-services.md)).
  Who may not reads one sentence that says who can allow it.
- **One player is one button** that names it; several are chosen from, since
  none is guessed; none is a sentence that says what to open.
- **Only what was seen is said.** The command comes back to the title, and the
  page shows the caller's latest watch in the sentences of the action:
  looking, playing only when the media server showed the session, open when
  the application came up and nothing started, or what failed. While it looks
  the page offers no second button; a window of the shell is read again until
  the answer is there.
- **The media server's own page** is linked only when the source has an
  address for people (`public_url`), and never at the address paapeOS reads
  it at. It passes the same rule that withholds addresses as every other.
- **Subtitles** are one line per manager: what the title has, what was asked
  for and how it went, and a button for each language it lacks, behind a
  question. A found subtitle is read by the media server's application;
  paapeOS's own player does not show it yet, and the page does not promise it.

## Consequences

- A title's page asks the media server for its players and each subtitle
  manager for the title, side by side, each within the server's time limit; a
  part that fails leaves one quiet line and the others.
- A phone, a computer and the applications gain films and series at once, and
  a client that draws blocks needs nothing for them.
- A row of twenty posters is twenty requests for pictures. They are loaded
  when they come near, kept for a day by the browser and for an hour by the
  server.
- An episode's page takes up to three readings of the media server, one after
  the other.
- The point reached is the one of the account the media server is read with,
  as on the television: two people who share a source share it.
- The rows of a screen are placed by the shell's style sheet, which needs a
  browser with `:has()` (2023); an older one draws plain cards.

## Alternatives

- **Opening the media module's screen to members.** It shows downloads and
  what is wrong with them, which is not theirs to look after.
- **A page of films with a script of its own.** Every client would need it
  again, and the shell would learn what a film is.
- **Pictures straight from the media server.** Its address and a token would
  be in every page, and a phone away from home would not reach it.
- **Playing in the browser.** No conversion, no subtitles made ready and a
  ticket that any page could hold; the media server has a page that does it.

# 62. The house around the players

Date: 2026-12-22. Status: proposed. Supersedes
[ADR 48](0048-media-direct-play.md) in what it says of the player's place.

## Context

[ADR 48](0048-media-direct-play.md) gave the television a player of paapeOS's
own. It plays the original file, and nothing else: no conversion when the
television cannot decode it, no subtitles made ready by the media server, no
point reached written back unless paapeOS learns to do it for every server.
The application of the media server already does all of that, is installed on
most televisions, and is kept by the people who make the server
([#121](https://github.com/Mpaape/paapeos/issues/121)).

What no application does is hold the house together: several sources, the
titles asked for, the games, who may see what. That is paapeOS's part.

A page on a television stops while another application is in front of it, so
the page cannot wait for that application to be ready and then command it.

## Decision

paapeOS is the house around the players that exist. **Watch** opens the media
server's own application on the device and tells it to play the title. The
player of ADR 48 stays for a device that has no such application, or where it
does not open, and the screen says so. A source whose files paapeOS cannot
play (Jellyfin) says so in the catalogue, and no client offers that player for
its titles: the screen says why nothing was handed over, and where they play.

**The port.** A media source may list its *players* (the devices whose
application takes commands now), start an item on one, and say which
application to open on each kind of device. All three are optional: a source
without players answers so, and the core names no product. The identifiers of
those applications live in the source's adapter, with where each was read, and
its options replace them; this takes the place of the sentence of
[ADR 38](0038-television-client-on-tizen.md) that none is written in this
repository.

**The server waits.** The device asks the server first and opens the
application next. The server compares the players there before the request
with those there now, once a second for 25 seconds, and tells one to start
the title. It chooses, in this order:

1. the player that was named, when it takes commands;
2. for the caller's own device, the one of its platform that appeared since
   the request.

A player that was already there and was not named is never commanded, even
when it is the only one: it may be the television of another room, and no time
that passes says otherwise. When only such players are there, or several
appeared, the device shows them, the person says once which one it is, and the
device remembers its player's id when the title plays there. When none appears
the application is open anyway, and the person chooses the title there. A request
for another device is only ever for the player it names. A newer request for
a device replaces the one still waiting, so two titles do not race.

**Playing is confirmed.** A command that was accepted is not a title that
plays. On the television measured on 2026-12-22 the media server answered
"OK", its application only loaded its home again, and no session ever
appeared. So a media source may also say whether a player has a session on an
item (the item itself, or an episode of the season or series it names). After
the command the server asks that once a second, for ten seconds, and only a
session makes the watch `playing`. Without one it ends `open`, with the reason
`unconfirmed`: the application is open there, and the person chooses the title
on it. A source that does not say what its players play leaves the command's
own answer; the reference of the adapters says which confirm.

| State | Reasons | Means |
|---|---|---|
| `waiting` | | the server looks for the player, or for the title on it |
| `playing` | | a session of that player on that title was seen |
| `open` | `no_player`, `several`, `unconfirmed` | the person chooses in the application, or says which player is this device |
| `failed` | `refused`, `unreachable` | the player refused, or could not be asked |

A media server keeps a closed application in its list for a while, and a
command sent to it, or to an application still loading, is lost. So a watch on
the caller's own device sends the command again to the same player while the
25 seconds last and it is listed: three commands at most, each with its own
confirmation. A title for another device is told once. The request itself is
answered within about three seconds: with a refusal, when it came at once, and
then the device opens nothing; else that the watch waits, so that the device
opens the application the server is waiting for.

A device remembers a player only when a watch ended `playing` on it, and
forgets it when one ended `unconfirmed` or `failed`: the next time it asks
again. The screen of a title that plays names the player, and **It is not this
television** forgets it too and asks again: it may be another room's. Among
the players to choose from, **None of these** remembers nothing and leads to
the screen of a title that did not start, which offers first to open the
application again, without another request to the server. A title begun before
that plays inside paapeOS instead goes on at the point reached, unless it was
chosen from the beginning; a player that refuses to move plays it from the
start.

**The application has its own name.** A source also says what its application
is called on a device, from its adapter, because that is what a person looks
for there; the name the house gave the service is only used where it does not
say.

**Who may watch where.** On their own device, whoever browses that source
([ADR 49](0049-access-to-services.md)), through the live session of an
approved device. On another device, who may act: an operator, or whom a rule
grants `operate` on the source. Both are limited, and audited as
`media.watch` (requested, then its end) with the ids of the item and the
player, never the title. The server cannot prove which player is the device
that asks: it believes an approved device about itself, its platform included,
and writes the player it named in the audit log.

**What is kept.** Watches live in memory: 64 at most, ten minutes each, read
only by the caller and the device that asked. They do not survive a restart;
the application is open all the same.

**Credentials.** The media server's credential never leaves its adapter. What
an adapter hands the media server's own application so that it reaches that
server is the adapter's business, and each adapter's document says what it is;
it is never the configured credential. The Plex adapter asks the server for a
temporary token and puts it in the command, which the server hands to its own
application. The vendor says that this token has the access of the configured
one, is valid for up to 48 hours and ends when the server restarts. It travels
in the query of a request to the configured server, so over plain HTTP it can
be read on that network. A server that makes none gets a command without one,
and the player uses its own sign-in.

The Jellyfin adapter hands nothing over. It asks the server which sessions are
open and take commands, then tells it to start the title's id on one, at the
point reached or at the beginning; the server passes that on over the
connection the application keeps open, and the application plays with its own
sign-in. The point reached is that of the person named in the adapter's
configuration, as in the catalogue, whoever is signed in on the player. The
server answers with success even when the application has just closed, so the
session is looked at right before, and asked after whether the title plays
on it.

The same use case is the catalogue action `media_watch`
([ADR 23](0023-action-catalog.md)), for a named player only.

**Search.** One search asks the catalogue sources and the request managers
side by side, each within the time limit of a source: a house with a media
server and no request manager searches its own library. A source answers films
and series by name, never loose episodes; an adapter that does not search says
so and is left out, and one that fails keeps its place and says it. A title the
house lists is not offered again among those to ask for, and a match the
manager calls available, wholly or in part, says which catalogue item opens it.
Both compare the kind of work and its TMDB or TVDB id, never the name alone.
Who searches what is the view of
[ADR 49](0049-access-to-services.md): a source outside it is not asked.
The television's search shows what the house has first, each title opening its
page, and then what can be asked for; with a server that has no such search it
asks the request managers alone.

## Consequences

- Conversion, subtitles, sound and the point reached are the media server's,
  as its people expect them, with no code here for each.
- Watching depends on an application paapeOS does not control: it must be
  installed, signed in, and on some devices allowed to be commanded.
- A person sees another application's screen, and comes back with its own
  way out.
- The first time on a device whose application was already open takes the
  25 seconds and one choice, even when it is the only one listed.
- Where the application accepts commands and plays nothing, the person reads
  that it is open, ten seconds later, and never that the title plays.
- An approved device could name another device as its own, and so play there
  without the right to act: the platform it states is its own word too. It
  must be able to browse the source, and the audit log shows the player.
- The list of players is read once a second while a device waits: at most a
  few small requests to a server in the house.

## Alternatives

- **Growing the player of ADR 48.** Every codec, subtitle format and server's
  conversion would be ours to follow, on every television.
- **A link that opens the title in the application.** Each television has its
  own, few applications document one, and it cannot name another device.
- **The page waiting for the player.** It is stopped when the application
  comes to the front.
- **Choosing the first player found.** It would start a film in another room.
- **Keeping watches in the store.** Nothing is worth reading after ten
  minutes.

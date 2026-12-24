# 50. Playing games: hand over to the products that play them

Date: 2026-12-22. Status: proposed.

## Context

The games section ([ADR 26](0026-smart-home-actions-and-private-messages.md))
shows each library's platforms, counts and newest titles. People want to
browse the library and play from it ([issue 108](https://github.com/Mpaape/paapeos/issues/108)):
a retro game on whatever screen is at hand, or a game of a gaming computer
streamed to it.

Products that do each part well exist. A library manager runs a game in the
browser and keeps its saves for each of its accounts; a streaming host
encodes on the gaming computer and its client decodes on the device. Writing
an emulator, a video pipeline or a store of saves would repeat them, worse.

## Decision

paapeOS lists, wakes, waits and hands over. It neither emulates, streams,
stores saves nor pairs.

- The library product plays and keeps saves, per account of that product.
  paapeOS links to a game's page there and never sees a save. The person
  signs in to that product inside its own window.
- The streaming products encode on the gaming computer and decode on the
  device. Pairing is done in them, once, by the person; paapeOS never says a
  device is paired, since it cannot know.
- A client that can start the streaming product's own program recognises the
  server's play page by its path, reads the computer from the API with its
  own credential and starts the program. The page names the computer and the
  app's place in its list; it never supplies a host or a command.
- The game library port stays read only and gains a bounded page: search,
  platform, favourites and playable, asked of the library. paapeOS invents
  none of the answers: what it did not ask the library about is unknown.
- A library is reached with one token. Favourites are therefore those of the
  account that owns the token, and the screen says so.
- Covers are the library's own files, passed on by paapeOS to a reader of the
  games section, bounded in type and size. The address of a metadata provider
  is never fetched nor handed to a browser: it would tell a third party what
  the house plays.

On a television ([issue 120](https://github.com/Mpaape/paapeos/issues/120))
the games are the server's screens, drawn as the other places are. A
computer is played with the streaming application named when the package is
made: paapeOS wakes the computer first where the screen offers it, opens the
application, and on a Samsung television passes it the id the streaming
client knows the computer by, which one client reads. It passes no
application of the computer: the server knows the names the owner declared,
not the client's ids. A game of a library opens its page on Android TV; a
Samsung television has nothing to open it with and says so. The covers come
as text in groups (`GET /api/v1/games/{service}/covers`), since a television
cannot point an image at the server ([ADR 47](0047-tizen-https.md)).

**A game can be sent to a television** from a telephone, a computer or an
assistant (`games_send`). The server keeps it for that one device, one at a
time, for 60 seconds, and the application on the television asks for it every
few seconds while nothing plays there. It then asks on the screen who sent
what and whether to play it, starting at "Not now"; a yes does what choosing
the game with the remote does. Three things follow from that:

- **A question, because the screen is shared.** Whoever sends does not see
  who is watching what, and a computer woken or an application opened over
  somebody's film cannot be taken back.
- **The television asks, because it cannot be called.** It has no address the
  server knows, no certificate and nothing that listens, and it may be behind
  another network. Its own credential also says which one it is: what is sent
  is for that session, and another television of the same person never sees
  it. A session becomes a television's the first time it asks.
- **The sender reads the end, not a guess.** The operation runs until the
  television says it opened, somebody said not now, another game took its
  place or the time is over. A television that said yes and is not heard of
  again leaves it uncertain, never "opened".

Whoever a television is signed in as may send to it, in person or from a
program they approved there (`ana/phone`), whatever their role: it is them. A
credential that was issued is nobody's device. Else a rule of
`[access.televisions]` decides ([ADR 49](0049-access-to-services.md)), and
without one an operator may. The name and the address of what is played are
read by the server where the game is, never taken from the sender, and the
television is told the sender's name and no address.

**A game is chosen, not a computer** (`gaming_play`). The applications the
owner declares are the only list there is, so a game is what has one name on
every computer, case and accents aside, or what `game` says it is. What a
computer is installed with, such as its whole desktop, is no game and stays
under its computer. One function chooses, for every screen, for an assistant
and for a game sent to a television: a computer this person left the game
running on; else one that is free; else one being woken; else one that is off
and this person may wake. Among equals it is the one this person played that
game on last, then the order of the configuration. The answer is a sentence
that names the computer and the reason. Four things follow:

- **What is in use is never taken, nor queued for.** The sentence says that it
  is in use, and never by whom: who plays when is that person's.
- **Only a press wakes.** Reading the list or the page of a game never does,
  since waking costs somebody's electricity.
- **The person can change it**, and what they saw is what they get: a button
  names its computer, and is refused if that computer was taken meanwhile.
- **What could not be known is not said.** Whether a device is paired is
  known to nobody here. When the computer was ready and still streams nothing
  a minute later, the screen says what to do if it asks for a PIN.

**Giving a computer back** (`gaming_release`) ends what it streams, so that it
is free for the next and may sleep by its own settings; paapeOS puts nothing to
sleep. Progress that was not saved is lost, so it is for who started it through
paapeOS, and for an operator, who is asked first, as is anybody when somebody
else started it there too. paapeOS remembers who pressed Play on a computer
until it is seen free after streaming, free half an hour after the press, off,
or twelve hours passed; what is started in the streaming program itself is
known to nobody, and is an operator's to end. It needs the streaming service's
own password, which is optional: without it nothing offers it. That service
signs its own certificate, naming no host, so the owner gives paapeOS the
certificate and no other is accepted: a password is never sent to whoever
answers.

**What was played last** is asked of the library, which keeps it for the
account that owns the token, as the favourites. A library that keeps no such
record has no row.

## Consequences

Each product keeps doing what it is good at, and one that replaces another
is a new adapter. What paapeOS shows depends on what the library answers.

The person has a second sign-in, in the library, and the address in the
configuration must be one their browser reaches, or the links lead nowhere.
Favourites and what was played last are not per person until the port asks as each person.

A magic packet is a broadcast of the local network: a server in a container
or pod network does not reach the computer with it, and nothing says so. It
needs host networking, a directed broadcast the router lets through, or a
server on that network. A wait that was stopped leaves the packet sent.

Two people who press Play within the same moment may be told the same
computer; the streaming service then lets one in. A game somebody opened in
the streaming program itself looks, to paapeOS, like somebody else's. One
opened soon after somebody else pressed Play and left is taken for theirs.

## Alternatives

- Reserving a computer for who pressed Play: a person who changes their mind
  would keep it from the others, and a reservation is a queue by another name.
- Reading the list of applications with the service's password: it would be
  required to list a game, and it still would not say which are games.

- Running an emulator in paapeOS: a large surface to maintain, licences to
  follow, and saves to keep and back up.
- Passing the stream or the game through paapeOS: it would add delay and
  load to the server for what the two ends already do directly.
- Linking straight to the library's emulator page: paapeOS would guess which
  player a game needs; the game's own page already knows.

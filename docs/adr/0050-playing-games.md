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

## Consequences

Each product keeps doing what it is good at, and one that replaces another
is a new adapter. What paapeOS shows depends on what the library answers.

The person has a second sign-in, in the library, and the address in the
configuration must be one their browser reaches, or the links lead nowhere.
Favourites are not per person until the port asks as each person.

A magic packet is a broadcast of the local network: a server in a container
or pod network does not reach the computer with it, and nothing says so. It
needs host networking, a directed broadcast the router lets through, or a
server on that network. A wait that was stopped leaves the packet sent.

## Alternatives

- Running an emulator in paapeOS: a large surface to maintain, licences to
  follow, and saves to keep and back up.
- Passing the stream or the game through paapeOS: it would add delay and
  load to the server for what the two ends already do directly.
- Linking straight to the library's emulator page: paapeOS would guess which
  player a game needs; the game's own page already knows.

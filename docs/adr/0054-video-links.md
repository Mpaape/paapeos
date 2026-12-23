# 54. Video links are handed to an application on the device

Date: 2026-12-22. Status: proposed.

## Context

A person follows video channels and wants a link from paapeOS to open in an
application without advertising or an account, subscriptions and playlists
included ([issue 109](https://github.com/Mpaape/paapeos/issues/109)). Two ways
were evaluated.

- NewPipeExtractor, the library that reads the video sites, is GPL-3.0 and
  written in Java. paapeOS is Apache-2.0 and written in Rust. Linking it or
  shipping it is rejected: the licence would reach the whole program, and the
  language would add a second runtime. Reading a site's pages is also work that
  breaks whenever the site changes.
- NewPipe itself, the application (0.29.3, package `org.schabi.newpipe`),
  exports an activity that accepts a `VIEW` intent for web links on the hosts
  it lists, and shared text. It also declares a launcher for televisions. Its
  source names a later package id, `net.newpipe.app`.

## Decision

paapeOS hands a video link over to an application the person installed. It does
not extract, play, download, cache or redistribute video, and it does not copy
subscriptions or playlists: they stay in that application.

The server says whether links are handed over with a `[[services]]` entry of the
adapter `newpipe`, which needs no address, takes no token and reads nothing. It
has the neutral capability `video-links` of the Media module, and the core names
no product. Clients read it in `GET /api/v1/services`. Without the entry, a
client opens a link as the system does by default. An installed app is never
granted the capability: there is nothing to read.

| Platform | Video links |
|---|---|
| Android telephone | Handed to the application, named by its package |
| Android television | Handed over through the television's host application |
| Tizen | Not available, and said so |
| iOS | Not available, and said so; the ordinary link in the browser |
| Desktop | Not available, and said so; the ordinary link in the browser |

## Consequences

Nothing of the video sites is maintained here, and no licence or runtime is
added. The links come from what paapeOS already shows, such as the headlines of
a feed reader that follows a channel. paapeOS cannot know whether a video
played: it can only say that the application could not be started. The person
installs and updates the application themselves. A member sees the entry, and
so gets the handover, only where a rule of `[access]` grants it. The Android
telephone's half is in the Android client, which keeps the package ids and the
few addresses it hands over, and falls back to the browser with a message; the
television's is separate work.

## Alternatives

- Link or ship NewPipeExtractor: rejected above.
- Run an extractor as a separate service and play the video in paapeOS: paapeOS
  would redistribute what it does not own and would have to follow every change
  of the sites.
- Always open the application, with no entry: a house that does not use it would
  have links that fail to open.

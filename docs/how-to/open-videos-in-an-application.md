# Open videos in an application

paapeOS can hand the links of video sites to an application on the person's
own device, [NewPipe](https://newpipe.net), instead of the browser. It only
starts that application: it does not play, download or keep any video, and
subscriptions and playlists stay in the application
([ADR 54](../adr/0054-video-links.md)).

## Turn it on

1. Add the entry to the server's configuration. It needs no address:

   ```toml
   [[services]]
   id = "videos"
   adapter = "newpipe"
   ```

   Members see the entry, and so get the handover, only where a rule of
   `[access]` grants it.

2. Install NewPipe on the device yourself, and keep it up to date there.
   paapeOS neither ships nor installs it.

The links come from what paapeOS already shows, such as the headlines of a
feed reader that follows a channel.

## What happens on each device

| Device | A video link |
|---|---|
| Android telephone, in the [Android client](install-android-client.md) | Opens in NewPipe. Without it, a short message says so and the link opens in the browser |
| Android television | Offered to NewPipe; opened as any other link when NewPipe does not take it |
| Samsung television (Tizen) | Not available, and the television says so |
| Browser | An ordinary link |
| Desktop client | Not available: the ordinary link, in the browser |

Without the entry on the server, the Android client opens a video link as any
other.

## Which links

The Android client hands over the pages of `youtube.com` (also `www.`, `m.`
and `music.`) that are a video, a short, a live stream, a playlist or a
channel, and the short links of `youtu.be`. Any other page, the site's front
page included, goes to the browser. A link inside a service's own screen
stays there. If you declare a service at one of these addresses, its links
open in the service's screen.

An Android television has no list of its own: it offers every link to
NewPipe, which takes the addresses its own manifest declares. None of this has
been confirmed on a real television.

## When it does not work

- **The browser opens, with a message.** The application is not installed, or
  did not accept the link. The package ids tried are `org.schabi.newpipe` and
  `net.newpipe.app`, the one its project names for a later version.
- **The browser opens, without a message.** The server does not list the entry
  for you: look for it in `GET /api/v1/services`. The client reads the list
  again after half a minute.
- **The application opens and the video does not play.** The application says
  why. paapeOS cannot know whether a video played; look for a newer version of
  the application first.

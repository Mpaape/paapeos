# Watch on another device

A browser does not play films and series through paapeOS. From a title's page,
on the phone, on the computer or in the portal, you tell a television or
another player of the house to play it, or you open it in the media server's
own page.

## Before the first time

1. A `plex` or `jellyfin` service is configured, and it reaches the players
   (see `player_url` in the [adapters reference](../reference/adapters.md#plex)
   for Plex).
2. The application of the media server is open on the television and signed
   in. For Plex, its setting **Advertise as Player** is on where it has one.
3. The person may act on the source: an operator, or somebody a rule of access
   grants `operate` on it ([who may use what](manage-people.md#choose-what-they-may-use)).
4. To offer the media server's own page too, give the service the address
   people open it at:

   ```toml
   [[services]]
   id = "media"
   adapter = "plex"
   url = "http://media.example.internal:32400"
   token_file = "/etc/paapeos/plex-token"
   [services.options]
   public_url = "https://films.example.org"
   ```

## Send a title

1. Open **Films and series** and the film or the episode.
2. With one player open there is a button, **Watch**, with its name. With
   several, choose one and, for a title you had begun, where to start. **From
   the beginning** ignores where you stopped.
3. The page comes back and says what happened.

A series' and a season's page offer the same for the episode that comes next.

## What the page says

| The page says | What it means, and what to do |
|---|---|
| Looking for Living room… | The command was sent and the server is still asking whether it plays. Wait: the window changes by itself, and so does a page of the portal unless its automatic refresh is off |
| Playing on Living room. | The media server shows the title playing there. Pause with the device's own control |
| …is open on Living room: choose the title there. | The application came up and the title did not start by itself. Choose it on the television, or press **Try again** |
| Living room did not answer. | Turn the device on, open the application and try again |
| Living room refused the title. | The device answered and did not take it. Try again, or choose the title on the device |
| The media server did not answer. | Nothing is known of the device. Try again in a while |
| That device is no longer there. | The list was old. Choose another one |

The line is about your latest watch of that title and is gone after ten
minutes.

**No button at all?** A sentence says why: no player is open (open the
application on the television and come back), or you may not name another
device (ask whoever looks after the house).

## Subtitles

With a subtitle manager (Bazarr) the page lists the languages the title has,
and each missing one has a button that asks for it after a question. The
search goes on while you read the page. A subtitle that is found is shown by
the media server's application; paapeOS's own player does not show it yet.

## What has not been tried

The path was proven against stand-ins. On the one real television measured,
the Plex application accepted the command and played nothing, which the page
reports as *open*. Nothing was tried from this page on a real television, and
the link to the media server's page was not tried against a real server.

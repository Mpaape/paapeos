# Play games

paapeOS lists the games of your library and the gaming computers of your
lab, wakes a computer, and hands over. It does not emulate, stream, keep
saves or pair: the products that do that well do it
([ADR 50](../adr/0050-playing-games.md)).

| You want | What plays it |
|---|---|
| A retro game on whatever screen is at hand | [RomM](https://romm.app), in the browser or a window of your device |
| A console of your own, on the television | The console itself, through a [video converter](#consoles-through-a-video-converter) paapeOS tells which profile to load |
| A game of a gaming computer, streamed | [Sunshine](https://docs.lizardbyte.dev/projects/sunshine/) on that computer, [Moonlight](https://moonlight-stream.org) on your device |

Each works without the others. [What was tried](#what-was-tried) says
how far this has been proved, and
[still to be seen by a person](#still-to-be-seen-by-a-person) what has not.

## Host RomM

Run RomM on a machine of the lab by following
[its installation guide](https://docs.romm.app/latest/getting-started/quick-start/).
RomM is a separate server under the AGPL: paapeOS calls its HTTP API, and
neither includes it nor links to its code.

Two things matter to paapeOS:

- **The address.** Every title in paapeOS is a link to `<url>/rom/{id}`, so
  `url` must be an address that both the paapeOS server and the reader's
  device reach.
- **HTTPS.** RomM's player runs in the browser, and
  [some of its cores need a secure origin](https://docs.romm.app/latest/troubleshooting/in-browser-play/).

### Storage

RomM keeps what matters in places of its own
([backup and restore](https://docs.romm.app/latest/install/backup-and-restore/)):

| RomM's | Holds | Back it up |
|---|---|---|
| `/romm/library` | your game files (it can be mounted read only) | as your other files |
| `/romm/assets` | saves, save states, uploads | yes |
| `/romm/config` | its configuration | yes |
| its database | accounts, collections, what it knows of each game and save | yes |
| `/romm/resources` | covers and screenshots it fetched | it can fetch them again |

paapeOS keeps none of this. Restoring paapeOS restores no save.

### Give paapeOS a token

In RomM, under your profile's API tokens, make a client API token with the
scopes `platforms.read` and `roms.read`, and no other. Put it in a file the
paapeOS server can read, and add the service and the Games section:

```toml
[[services]]
id = "games"
adapter = "romm"
url = "https://romm.homelab.example"
token_file = "/etc/paapeos/secrets/romm-token"
[services.options]
public_url = "https://romm.homelab.example"   # where people open a game

[[sections]]
id = "games"
icon = "games"
order = 15
names = { en = "Games", es = "Juegos", pt = "Jogos" }
```

[Open the household to its people](open-the-household-to-its-people.md)
says how members see the section. The library's health shows with the other
services'. The keys are in the [adapter reference](../reference/adapters.md#romm).

A game links to its page under `public_url`, the address people's browsers
open. Without it, a link is given only when the service sets a `category`
(it is then listed among the apps, so `url` is a page people open): `url`
may be an address only the server reaches.

The Games section searches the library by name; each platform opens its
games.

**Favourites and "Continue playing" are those of the account that owns the
token**, for everyone who sees the section: what that account played last, not
what each person did. RomM lists it since 4.6; without it there is no row.

### Saves: each person their own account

Make each person an account in RomM. Saves belong to the RomM account that
signs in inside RomM's window; paapeOS never sees them, and its token cannot
read them. A browser opens RomM in a tab. The desktop and Android clients
open it in a window of its own, which keeps its own sign-in, when your
account sees the RomM service in its list of services (a member needs a
[rule of access](../reference/configuration.md#access) for it); otherwise
they open it in the device's browser. Two people who share one account share
its saves.

### Single sign-on

RomM signs people in against an OpenID Connect provider by itself
([RomM and OIDC](https://docs.romm.app/latest/administration/oidc/)), the
same provider paapeOS may use. It matches accounts by e-mail, and refuses a
first provider sign-in whose e-mail is that of an account with a password:
read that page before making accounts. Prefer it to a sign-in the reverse
proxy puts in front of RomM, which would also stand in front of the calls
paapeOS makes with its token. See
[put apps behind the same provider](put-apps-behind-the-same-provider.md).

### Controllers

paapeOS does nothing with controllers. In the browser they are the business
of RomM's player and of the browser, which may notice a pad only after a
button is pressed on the page. In a stream they are Moonlight's and
Sunshine's.

## Register a gaming computer

Install Sunshine on the computer
([its documentation](https://docs.lizardbyte.dev/projects/sunshine/)), then
add one `[[services]]` entry per computer:

```toml
[[services]]
id = "tower"
adapter = "sunshine"
url = "http://192.0.2.40:47989"    # plain HTTP: what it answers without sign-in
health_path = "/serverinfo"
[services.options]
mac = "02:00:5e:10:00:01"          # without it, the computer cannot be woken
broadcast = "192.0.2.255"          # 255.255.255.255:9 without it
apps = ["Desktop", "Rally"]        # named as in Sunshine
wake_seconds = 180                 # how long a wake-up is waited for
```

Declare each game you added to Sunshine in `apps`: that list is what makes
[a game of all your computers](#play-a-game-on-whichever-computer-is-free).

The computer then shows in the Games section, in
`paapeos games computers` and to agents over MCP (`gaming_computers`):
**off** (nothing answers: also asleep or out of reach), **free** or
**busy**. **off** is also a name that does not resolve, since in many houses
the name of a sleeping computer stops resolving: if waking never helps, check
`url`. paapeOS reads no app list from Sunshine, which would need the
computer's administrator password: `apps` is what it offers.

Waking takes the role operator, or a [rule of access](../reference/configuration.md#access)
that lets a person operate the computer:

```toml
[access.services.tower]
people = { ana = "operate" }
```

A rule also replaces what the role decides for that service, so name
everyone who should still reach it.

### Pair each device once

Pairing is your step, in the streaming program, once per device: add the
computer in Moonlight by the address of `url`, and type the PIN it shows
into Sunshine's web page on the computer. paapeOS neither pairs nor can tell
whether a device is paired.

When you chose a game and Moonlight asks for a PIN, this is what is missing.

### The network rule for wake-up

**A magic packet does not leave a container or pod network.** It is a
broadcast of the local network: sent from a container with its own network,
or from a pod, it never reaches the computer, and nothing answers to say so.
Do one of these:

- run the paapeOS server with host networking;
- set `options.broadcast` to the directed broadcast of the computer's
  network (such as `192.0.2.255`), and let your router pass it;
- run the server on the computer's own network.

Turn Wake-on-LAN on in the computer's firmware and on its network card.

### Wake, wait, stop

**Wake** sends the packet and waits until Sunshine answers, up to
`wake_seconds`; then the wake-up fails and says so. **Stop waiting** ends
the wait; a packet already sent cannot be withdrawn, so the computer may
still start. Each attempt is in the audit log.

```sh
paapeos actions run gaming_wake computer=tower --wait
paapeos actions run gaming_wake_cancel computer=tower
```

## Play a game on whichever computer is free

**Games** shows the games of your computers first, each once, with where it
would be played now: "On Tower, which is free". Choose one and press **Play**:

1. paapeOS takes a computer that has it and is free; else it wakes one that is
   off, where you may wake it, and says so until it answers. One in use is
   never taken, and it is not said who uses it.
2. **Open Moonlight** opens the game on that computer. On a television the
   application opens by itself.
3. **Change computer** lists the others that have it, with why each could be
   used or not.

Among computers that would do as well, it is the one you played that game on
last, then the first in the configuration. When none can be used the page says
why.

Two computers have one game when the name in `apps` is the same; upper case and
accents do not matter. When Sunshine names it differently on one of them, say
which game it is:

```toml
apps = ["Desktop", { name = "rally.exe", game = "Rally" }, { name = "Launcher", game = false }]
```

`game = false` keeps an application out of the games. `Desktop` and
`Steam Big Picture` are out already; everything stays under its computer, as
before.

```sh
paapeos games play
paapeos actions run gaming_play game=Rally --wait
paapeos actions run gaming_play game=Rally computer=tower --wait
```

### Give the computer back

A game goes on running on the computer after you close Moonlight, and nobody
else can play there meanwhile. **Give it back** ends it: save first, because
what was not saved is lost. The computer is then free, and sleeps when its own
settings say so.

You may give back what you started from paapeOS. An operator may give back any
computer, and is asked first, as you are when somebody else started a game
there too.

The button needs Sunshine's own user and password, which paapeOS uses for
nothing else:

1. Put the password of Sunshine's web page in a file only the paapeOS server
   reads.
2. Copy `cacert.pem` from the `credentials` folder of Sunshine's configuration
   on the computer. Sunshine signs its own certificate; with this copy paapeOS
   sends the password to that computer and to no other.
3. Name both beside the computer:

   ```toml
   [[services]]
   id = "tower"
   adapter = "sunshine"
   url = "http://192.0.2.40:47989"
   token_file = "/etc/paapeos/secrets/tower"
   [services.options]
   username = "admin"
   certificate_file = "/etc/paapeos/tower.pem"
   ```

Without them there is no button: on the computer, open Sunshine's web page
(`https://localhost:47990`) and close the application there, or quit the
session in Moonlight.

## Send a game to the television

From a telephone, a computer or the web, a game of the library or an
application of a gaming computer opens a page with **Play on** and the name of
each television. Press it, and the television asks on its screen: "Ana sends
Steam (Tower). Play it here?". Nothing opens by itself. **Play** does what
choosing the game there with the remote does, the wake-up included.

The page says what became of it: waiting, being opened, opened, not now,
another game sent after it, or nobody answered within 60 seconds.

For a television to be offered:

1. Open the paapeOS application on it and
   [sign in there](try-the-tv-prototype.md#signing-in), under the name people
   know it by.
2. Leave it open. It is asked only while nothing plays in it.

Whoever is signed in on the television may send to it, and so may an operator.
A program signed in as the same person, such as their telephone's application or
the terminal, is that person, whatever their role. To let others, name the
television in a rule, which also replaces what an operator may:

```toml
[access.televisions.living-room]      # signed in as "Living room"
people = { ana = "operate", bo = "operate" }
```

```sh
paapeos games televisions
paapeos actions run games_send source=tower app=1 television=ID --wait
paapeos actions run games_send play=Rally television=ID --wait
```

With `play` no computer is named: the best one is chosen, for whoever is
signed in on the television.

A game of a library opens on Android TV, in its page. A Samsung television has
nothing to open it with, and the sender reads that it did not open.

## Consoles through a video converter

Declare the converter and its consoles as the
[adapter `gbs-control`](../reference/adapters.md#gbs-control) says, after
saving each console's profile in a slot on the converter's own page. Reading
them is for whoever sees the Games section; changing anything takes the role
operator, and each attempt is in the audit log.

**Choose a console** with **Select** beside it, or with Enter on its tile in
the [television application](try-the-tv-prototype.md#games). Its profile is
loaded in the converter, and paapeOS says which input to choose on the
television: it does not switch it.

**Change how it is drawn** on the converter's page, which the name of any of
its consoles opens, in the shell and in the classic pages:

- what the converter says now: its slot, the resolution, the scan lines and
  each filter, with a button that turns it on or off;
- **Resolution**, with the converter's own list. It is not offered while there
  is no picture, since the converter then has nothing to confirm or to go back
  to: turn the console on first;
- **Put back as it was**, which loads the profile saved in the slot. What was
  changed since then is lost. paapeOS never saves to a slot.

Each asks first, because the picture changes for whoever is watching. The
converter makes one change at a time, and another meanwhile is refused with
a sentence. A change that fails is put back, and the answer says whether that
worked.

```sh
paapeos actions run consoles_select converter=converter console=console-1
paapeos actions run consoles_set converter=converter setting=scanlines value=on
paapeos actions run consoles_restore converter=converter
```

## What each client does

Opening Moonlight, from the page of a game or from an app beside a computer:

| Client | What happens |
|---|---|
| A browser | A page says what to open on this device: the program, the app and the computer. It names no address and no command |
| The desktop client | Starts Moonlight with the computer and the app, once the server shows that it answers; while it is being woken, the window waits ([how to](run-the-desktop-client.md#play-on-a-gaming-computer)) |
| The Android client | Opens Moonlight (`com.limelight`) on the computer and app ([how to](install-android-client.md#play-a-gaming-computer)) |
| The television client | Wakes the computer where it may, then opens the streaming application named when it was packed ([how to](try-the-tv-prototype.md#games)) |
| The command line | Lists and wakes; it starts no program |

**Play** on the page of a game wakes the computer on every client. Beside a
computer, only the television client wakes it by itself: elsewhere, press
**Wake** first.

## What was tried

As of 2026-12-22. Nothing below used a real gaming computer, a real
telephone or a real television.

**The library adapter, against a real RomM 5.5.2** with its MariaDB and no
metadata provider, in the workflow
[`live`](https://github.com/Mpaape/paapeos/blob/main/.github/workflows/live.yml):
the script
[`studio/romm`](https://github.com/Mpaape/paapeos/blob/main/.github/live/studio/romm.sh)
puts there two versions of the freely licensed homebrew game _Libbet and the
Magic Floor_ and a file for Windows, and the test `romm` of
`crates/paapeos-providers/tests/live_studio.rs` asserts that:

- the library counts 3 games, on Game Boy (2, their size) and Windows (1),
  and the newest carry the date they were added;
- a search for `paper` finds that file alone, with its page's address, and a
  search for something absent finds nothing;
- one platform is read a page at a time, with the next page's offset;
- the favourites are the one game the token's account marked;
- what a browser plays is the two Game Boy files, not the Windows one;
- the uploaded cover comes back as a PNG of 120 by 160 pixels, and a game
  without one, or an unknown one, is "not found".

It reads through the adapter. It does not sign in as a person, open a
game, save or restore. The screens, the API, MCP and the cover's route are
tested by `crates/paaped/tests/games_end_to_end.rs` against a RomM the test
plays itself.

**Computers, against stand-ins.** `crates/paaped/tests/gaming_end_to_end.rs`
runs the real server against computers whose Sunshine the test plays, on the
same machine: all off; a viewer refused; the magic packet arriving at a
socket of the test; a second wake-up of the same computer refused; the wait
succeeding when the computer answers, failing at its limit, and ending when
stopped; the play page naming the program and no address; each attempt
audited.

**A game on any computer, against stand-ins.** The same file plays a computer
in use and one asleep with one game under two names: the one asleep is chosen,
woken and answers; a member who may not wake reads why; with both in use
nothing is taken; the computer is changed; giving back is refused to another
member, asks an operator first, and is done for who started it. The shell's browser test does the same at
a telephone's size, and the television's chooses, changes and gives back with
keys alone.

**Sunshine's own web page, against a real Sunshine 2026.914** without a graphics
card, in the workflow `live`: the script
[`studio/sunshine`](https://github.com/Mpaape/paapeos/blob/main/.github/live/studio/sunshine.sh)
starts it, and the test `sunshine` of `live_studio.rs` reads that it is free,
ends what it streams, which was nothing, and is refused with another name and
without the copy of its certificate. Only a paired device starts a game there,
so that a running one closes was tried on a stand-in alone.

**The hand-over, by tests only.**

- Browser: the text of the play page, in the test above.
- Desktop: `crates/paapeos-desktop/tests/stream.rs` checks that a stand-in
  program receives each value as one argument, when it is started and when it
  is not, and what the window says when Moonlight is missing. Moonlight
  itself was not run.
- Android: unit tests check what would be asked of Moonlight. No telephone
  and no emulator ran it.
- Television: `crates/paapeos-tv/tests/browser.rs` walks the application in a
  browser against a server the test plays. No television ran it.

**Consoles, against stand-ins.** `crates/paaped/tests/consoles_end_to_end.rs`
runs the real server against a converter the test plays, which speaks as the
firmware's source says: a console chosen, a setting changed, a change cut
half-way put back. The shell's browser test turns a filter off and puts it
back on such a converter. The television's chooses a console with keys alone
against a server the test plays.

**A game sent to a television, against stand-ins.**
`crates/paaped/tests/games_send_end_to_end.rs` runs the real server with two
signed-in televisions the test plays: one alone is asked, a person without the
right is refused, a second game takes the place of the first, and each end is
read by the sender. The shell's browser test sends the game played last and
reads "not now" and "opened" in the same window. The television's test answers
the question with keys alone. No television and no telephone ran it.

## Still to be seen by a person

Each needs hardware and a person. Do the steps, then write the date, the
devices with their versions and what happened in the table. A failure is a
result: write it too.

1. **A retro game, saved and restored.** Put a freely licensed homebrew game
   in RomM, such as
   [Libbet and the Magic Floor](https://github.com/pinobatch/libbet) (zlib),
   and no other. Open it from paapeOS's Games screen, sign in to RomM, play,
   save a state, close the window, open it again from paapeOS and restore
   the state.
2. **A sleeping computer woken.** Put a real computer to sleep, check that
   paapeOS shows it off, press **Wake** and time it until it is free.
3. **A paired stream.** With the device paired in Moonlight, choose an app in
   paapeOS from the desktop client and from a telephone. Note whether the
   picture, the sound and a controller work, and close the stream.
4. **A controller on a television.** On a television, open a game in its
   browser and a stream in Moonlight, and play each with a controller.

5. **A console through a real converter.** From the television's remote,
   choose a console, switch to the input it names and look at the picture.
   Change a filter on the converter's page and put it back.
6. **A game sent from a telephone.** With paapeOS open on a television, send
   an application of a computer from a telephone. Note how long the question
   takes, answer Play, and read what the telephone says. Send another while a
   film plays: nothing may appear.

7. **A game on two computers.** With one game on two real computers, one
   asleep, choose it from a telephone and from a television's remote. Note
   which computer is chosen, how long it takes to wake, and whether Moonlight
   opens on that game.
8. **A computer given back.** Leave a game running, press **Give it back** and
   check on the computer that the game closed, that Moonlight says the session
   ended, and that the computer sleeps afterwards by its own settings.

| Check | Date | Devices and versions | Result |
|---|---|---|---|
| Retro game saved and restored | | | |
| Sleeping computer woken | | | |
| Paired stream, desktop | | | |
| Paired stream, Android | | | |
| Controller on a television | | | |
| Console through a converter | | | |
| Game sent from a telephone | | | |
| Game on two computers | | | |
| Computer given back | | | |

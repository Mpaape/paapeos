# How to sign in on a new device

## First device

On a trusted terminal configured with your personal operator token, run

```sh
paapeos devices invite --role viewer --name "Pocket"
```

The terminal prints the invitation's id, a link such as
`https://paapeos.homelab.example/device/enrol#3f9c…` and a QR code of the
same link. Scan the QR code with the new device or open the link in its
browser. The page asks before anything happens, and signs in only when
you press **Sign in with the browser** on it; it then stays signed in after a
restart. Opening the link alone spends nothing and shows nothing about
the invitation, so a chat's link preview or a mail scanner that fetches
it neither takes the invitation nor learns what it grants. The page
needs JavaScript to read the link: without it, the button stays off.
In a house with a certificate authority of its own, a new device first warns
that the page is not safe: it is solved once, on that device, at
[`/trust`](trust-the-house.md#4-trust-it-on-each-device).
On an Android phone the page also offers **Open in the
application**, which hands the invitation to the
[Android client](install-android-client.md) instead, and **Get the
application**, which downloads that client from the server
[when it keeps it](offer-programs-to-devices.md).
Check the label under **Devices** or with `paapeos devices list`.
Use `--role member` for household access. Use `--role operator` only
when you intend to give the device control.

The link and QR code contain the same secret, after the `#`. Anyone who
opens it and presses the button can take that session. Show it privately
and keep terminal output out of logs. It expires after ten minutes, on
first use or when the server restarts. If someone else used it, revoke
the unexpected session before issuing a new link.

Set `[state] path` and use the HTTPS address the new device can reach.
Set `[server] public_url` explicitly behind a proxy. The secret is in the
link's fragment, which a browser never sends: it reaches no server,
proxy log or `Referer`. The server records `device.invite` and
`device.enrol` with the invitation's id, and for `device.enrol` what
redeemed it (browser or program), its rough name and its address, never
the link. The session belongs to your token: it ends when that token
leaves the configuration or is replaced.
See [ADR 40](../adr/0040-device-enrolment.md).

## Approve a short code

A new browser, a television or a terminal can sign in to paapeOS without
anyone typing or pasting a token: the new device shows a short code, and
you approve it from a phone or computer where you are already signed in.
This is the device authorization grant of OAuth 2.0
([RFC 8628](https://www.rfc-editor.org/rfc/rfc8628)); the reasons and the
threats it answers are in [ADR 12](../adr/0012-remembered-devices.md).

You can also approve from a terminal configured with your own API token.
Check the code on the device you intend to sign in, then run
`paapeos devices approve BCDF-GHJK --role viewer --remember` with its code.
It shows what asks (a browser or a program, its rough name, the address
it came from and when) and asks before approving; approve only if you
started that sign-in yourself. A program that approves passes `--yes`,
and off a terminal the command refuses without it.
Only a personal operator token can grant `--role operator` from the terminal.

With `[state]
path` set, the new device also stays signed in across restarts of the
server; see [stay signed in on your devices](stay-signed-in.md).

## Optional: set the public address

The approval link and its QR code start with the address the new device
used to reach paapeOS. Behind a reverse proxy, or when that address is not
the one your phone uses, set it:

```toml
[server]
public_url = "https://paapeos.homelab.example"
# The reverse proxy's own address, or the network it gets one from, as in a
# cluster ("198.51.100.0/24"): only it may say where a client is.
trusted_proxies = ["192.0.2.1"]
```

Without `trusted_proxies`, the approval page shows the proxy's address for
every request, and the limits count all requests through it as one place. The
server's log says so the first time it happens. When the proxy passes on
something that is no address, the page says *unknown, through* the proxy.

## A browser or a television

1. On the new device, open paapeOS. On the sign-in page, choose **Sign in
   from another device**.
2. It shows a code such as `BCDF-GHJK`, the address to approve it and a QR
   code of that address with the code in it. The page checks every few
   seconds by itself, and then goes on to the page you had asked for.
   **Cancel** gives the code up; asking again shows the same one.
3. On your phone, scan the QR code, or open **Approve a device** (in **All
   apps**, under your name in **Settings**, or from the search), and type the
   code.
4. The phone shows what asks: a browser or a program, its rough name, the
   address it came from and when it asked. Approve it only if you started
   this sign-in yourself, on a device in front of you that shows this same
   code.
5. Choose the role to grant, at most your own: an operator grants member,
   viewer or operator, a viewer member or viewer, a member only member. To grant operator, type the token you
   signed in with on the phone again: a copy of the phone's cookie alone
   cannot grant it.
6. For a browser, tick **Remember that device** to keep it signed in after
   its browser closes, and across restarts when the server keeps sessions
   in its state file. Leave it off on a shared or borrowed computer. Press
   **Approve**.
7. Within a few seconds the new device is signed in and appears under
   **Devices**. Approved by mistake? **Take it back** on the same page, before
   it signs in; afterwards, revoke it under **Devices**. Revoking the browser
   you approved from also ends what it approved, signed in already or not.

## The command line

```sh
paapeos login --url https://paapeos.homelab.example
```

In a terminal, with no token given, `paapeos login` asks for a code and
prints it with the address and the link:

```text
On a device where you are signed in, open https://paapeos.homelab.example/device and enter the code BCDF-GHJK
Or open this link there: https://paapeos.homelab.example/device?code=BCDF-GHJK
Verification code: 47
Waiting for approval; the code expires in 5 min…
```

Whoever approves is asked for the verification code, which only this terminal
shows.

If the server or the network goes away for a moment, the command keeps waiting
while the code is good. At a house whose certificate this computer does not
know, it first shows the authority's fingerprint and asks you to compare it with
the one a device already in the house shows
([trust the house](trust-the-house.md#compare-the-fingerprint)).

Approve it on your phone as above, and give the program a name (`laptop`,
`backup`): it then acts as `<you>/<name>`, an actor of its own in the audit
log, so two programs you approve are never confused ([ADR 22](../adr/0022-credentials-and-audience.md)).
Without a name it is `<you>/program-` and eight hexadecimal digits.

A program reads none of your messages, photos, study decks, files or screens
of installed apps unless
you tick them under **What it may read of yours** as you approve it
([ADR 52](../adr/0052-what-a-program-of-ones-own-reads.md)). It then reads
yours, never anyone else's, until you revoke the device or your own role
changes; with **Messages** it can also reply as you, and with **Study decks**
add, answer and remove decks and cards. The **Devices** list
shows what each one reads. To change it, revoke the device and approve it
again. `paapeos devices approve` grants nothing.

**Open my screens of installed apps and use their buttons** lets an installed
app know the device is you, so it shows what it keeps for you there. A device
approved without it, or before it existed, says so where an app is: "This
device was not allowed to open your own apps. To allow it, approve it again
and tick 'Open my screens of installed apps and use their buttons', or ask
whoever looks after the house to let it in as you."

A
program that cannot show a code gets [a credential of its own](give-a-program-its-own-credential.md)
instead. The command then saves the server's
address and a credential of this device (`paapeos_device_…`) in its
configuration file, readable only by you, and later commands use it as
they would a token. Use `paapeos login --device` to ask for a code even
when a token is set or the output is not a terminal, and `paapeos login
--prompt` to type a token instead. See [the command
reference](../reference/cli.md).

Any other program can do the same with two requests, described in [the API
reference](../reference/api.md#sessions-and-devices): `POST
/api/v1/device/code`, then `POST /api/v1/device/token` every `interval`
seconds until it gets its credential.

## When it does not work

| The new device says | Why, and what to do |
|---|---|
| The code expired or was already used | A code lasts 10 minutes and works once. Get a new one. |
| The request was denied | Someone pressed **Deny**. Get a new code if that was a mistake. |
| Too many codes were asked for from here | Each address may ask 5 times a minute (an IPv6 client counts by its /64 network). Wait a minute. At most 3 devices wait from one address and 16 in all: one more takes the place of the oldest, which then says that its code expired. |
| Not available on this server now | The server has no session store or cannot write its audit log; its log says why. |

| The approving phone says | Why, and what to do |
|---|---|
| No device is waiting with this code | It was mistyped, has expired, or was used. Check the code on the new device. |
| To approve, use a browser where you signed in | Approving needs a browser session, not a token sent by a program. Sign in on the phone first. |
| Not approved yet | Granting operator, or letting in somebody else's device, needs the token you signed in with, typed again, or a fresh sign-in at the identity provider. The code and what you chose are still in the form. |
| There is no person of this house by that name | The link named somebody who is not under **Settings → People**. Nothing was approved. |
| You cannot grant a role above your own | A viewer can grant member or viewer, a member only member. |
| Too many attempts in a short time | More than 10 codes looked up or tokens mistyped in a minute. Wait as long as it says: until then the right token is refused too, so that nobody can guess it with a copied cookie. |

A restart of the server cancels the codes that are waiting: ask again.

## Signing the device out

Every device signed in this way is listed under **Devices** and by
`paapeos devices list`, with the device that approved it. Revoke it there
or with `paapeos devices revoke <id>`. It also ends when it goes unused
for `remember_idle_days`, after `remember_max_days`, or when the token of
the person who approved it leaves the configuration or changes role, and
when the device that approved it is revoked or found copied. `paapeos
logout` revokes the command line's credential on the server before it
removes it from the file.
Requests, approvals, denials and expiries are in the audit log as
`device.request`, `device.approve`, `device.deny` and `device.expire`.

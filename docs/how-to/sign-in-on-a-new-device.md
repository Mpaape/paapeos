# How to sign in on a new device

Type your name and your password. Without a password, a new device asks to be
let in and shows a verification code; you approve it from a device where you are
signed in, or from the server itself. Nobody types a token. On a server that
nobody signed in to yet, see [sign in for the first
time](sign-in-for-the-first-time.md).

## With your name and your password

On the new device, open paapeOS or its application, type your name and your
password, and choose **Sign in**. No other device is needed.

The first time you are let in without a password, the browser offers **Create
password**: at least 8 characters, to go with the name the page shows. Later, or
to choose another one, choose **Change password** in the system's menu, in the
search of the home (on a phone, type "password" there) or under **Devices**; its
address is `/password`. It asks for the one you have, unless you signed in within
the last 15 minutes.

**Forgot it?** Sign in with the provider or a token and open `/password` at
once, or choose another one on the server. Being let in by another device is not
enough: for its first day it asks for the one you have, and on an administrator's
new device there is none to choose. On the server:

```sh
paaped password --user ana
```

In a container, `docker exec -it paapeos paaped password --user ana`; in
Kubernetes, `kubectl exec -it deploy/paapeos -- paaped password --user ana`. It
asks for the password twice and shows neither.

You are told among your notifications when your password is created, changed or
taken back, with the device and the address, or that the server's command did it.
If it was not you, revoke that device under **Devices** and choose another one on
the server.

**Undo** of an approval also takes back a password that was chosen on the device
it let in, and ends whatever was signed in to with it. **Revoke** ends one device
and leaves the password: change it too if somebody else knows it.

After ten wrong attempts in ten minutes from one address, that address waits;
the page says how long.

At a terminal, `paapeos login --url https://paapeos.homelab.example --user ana`
asks for the password and saves a credential of this computer's own.

### With a code of an authenticator app too

With **Two-step verification** on, a password that somebody else knows does not
open the server. After the right one, paapeOS asks for the code that an
authenticator app shows: any app that makes time-based codes (TOTP), and a
password manager that makes them. It is yours alone, and off until you turn it on.

Right after you sign in, once, paapeOS asks whether you want it. **Later** goes on
to the home, and you are not asked again: it is then in the control centre
(**Turn on two steps**), in **Settings** under your name, under **Devices**, in the
system's menu, in the search of the home and at `/second-factor`, in a browser or in
the application.

**On the telephone that has the authenticator app:**

1. Choose **Turn on now**. If you typed your password less than five minutes ago to
   sign in, it is not asked again.
2. Choose **Open in the authenticator app**, accept the account there, copy the code
   and come back.
3. Type or paste the six digits. The last one sends them.
4. Choose **Keep the codes** and send the ten recovery codes to a place away from the
   telephone, then **Done**.

Without such an app, the page says which kind is needed and opens the store.

**On a computer:** choose **Turn on now**, read the QR code with the authenticator app
of the telephone and type the six digits beside it; then **Save as a file** and
**Done**. **Type the key by hand** has the key in letters.

The **recovery codes** are shown this once. If you lose the telephone, choose **Use a
recovery code** when you sign in; each one works once.

If an application of paapeOS on one of your devices is too old to ask for a code, the
page names it: update it first, or it says that your password was not accepted.

When an app that you open with your account of paapeOS asks for a code and you have
none, it leads to the same steps, and opens at the end.

**"Not yet from this device"?** A device that another one let in does not change how you
sign in on its first day, when you read the whole system. Type your password there and
it goes on. Without a password, do it from the device the page names, or from this one
after the hour it says; or have a password given on the server, with `paaped password`.

To turn it off, open the same page and type your password and a code, or a
recovery code. For new recovery codes, turn it off and on again.

**Lost the telephone and the recovery codes?** On the server:

```sh
paaped second-factor --user ana --off
```

In a container, put `docker exec -it paapeos` before it; in Kubernetes,
`kubectl exec -it deploy/paapeos --`.

A code is asked in a browser, in the applications and by `paapeos login --user`.
It is not asked when another device lets you in, nor of the identity provider or
a token. Each code works once, and five wrong ones lead back to the password. You
are told among your notifications when it is turned on or off, and when a recovery
code is used. **Undo** of an approval also turns off one that was turned on from
the device it let in.

The page asks for a name and a password once some user of the server has one.
Before that it asks for the name alone. **Sign in with a password** is also the
first button of a request that nobody answered: signing in withdraws the
request.

## With another device

1. On the new device, open paapeOS, choose **Sign in with another device** and
   type the name of who will use it. The page shows a verification code:
   two digits on the local network, six from anywhere else. It goes on by
   itself once approved.
2. On a device where you are signed in, the request appears on the home within
   a few seconds; also in the notifications, and under **Approve a device**
   (`/device`). On a computer that asks, its page also has a QR code for your
   phone.
3. Read what asks, from where, for whom and as what. An administrator may
   **Change** the user, the role and how long it lasts (**Today only** for a
   borrowed computer).
4. Choose the code that the new device shows, or type it. It is typed for an
   administrator or a viewer, for another user who exists, and for a request
   from outside the local network: ask for it by phone.

A name that is no user yet creates one, a member. An administrator sees every
request; everybody else only those for themselves, with a role up to their
own. **There is one answer**: a wrong code ends the request and lets nobody in.

Within a few seconds the new device is signed in and appears under
**Devices**. Approved by mistake? Press **Undo** in the line that appears, or in
the notification, for a day; afterwards, revoke it under **Devices**. **Undo**
also ends what the device approved in turn and the credentials it issued, and
removes the users created that way when nothing else is theirs.

A tablet that a child uses, for one, can be kept from answering: on it, choose
**This device does not approve requests** under **Devices**.

## A device of your own

1. On the home, choose the person with a plus sign in the top bar (**Add
   device**). It shows the server's address and its QR code, which holds nothing
   else.
2. Read it with the camera of the new phone, or open the address on the new
   computer. It asks by itself.
3. Type the code that the new device shows in the panel that takes the place of
   the first one.

If the panel says "Another device read this code first.", refuse the request
and start again.

A device added this way has less on its first 24 hours: it approves and invites
members only, and ends no session older than itself.

## A program or a television

A program shows an eight-letter code such as `BCDF-GHJK` with a link
([RFC 8628](https://www.rfc-editor.org/rfc/rfc8628)), the desktop application
with a QR code too, and the verification code. Open the link, or type the
letters on `/device`, and then type the verification code.

A television shows the QR code of its link and the verification code, without
the letters. Read the QR code with a phone that is signed in. An administrator
can also open `/device`, where the request is listed; anybody else needs the
QR code.

The Android application asks for a name first, and its request is answered as
a browser's is: a member on the local network is approved by choosing the
code.

**As an administrator**, a program is approved only after you confirm that it is
you: when you signed in more than five minutes ago, **Confirm that it is you**
stands in the place of the code, and leads back to the same request. Type your
password there; the provider, a token and the server's command do as well.

If the page says that your password does not confirm this yet, it was chosen on
a device that was already signed in. Confirm in another way and open `/password`
within 15 minutes: the one you choose then does.

You can also approve from a terminal configured with your own API token:
`paapeos devices approve BCDF-GHJK --role viewer --remember`. It shows what
asks and asks before approving; approve only what you started yourself. A
program that approves passes `--yes`, and off a terminal the command refuses
without it.

## When nobody is signed in, or nobody answers

On the local network, choose **Approve from the server** on the page of signing
in (below **Sign in with another device** where users have passwords), on the one
that waits, or on the one that expired. It shows the line to run
on the server and stays until you ran it. You can also run `paaped approve`
there at any time
([how](sign-in-for-the-first-time.md#when-no-administrator-is-signed-in-any-more)).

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
while the code is good. At a server whose certificate this computer does not
know, it first shows the authority's fingerprint and asks you to compare it with
the one a signed-in device shows
([trust the server's certificate](trust-the-house.md#compare-the-fingerprint)).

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
the administrator to let it in as you."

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

`[server] local_networks` says which networks count as local: the private
ranges, unless you list others, for example to leave out the one for guests.

Without `trusted_proxies`, the approval page shows the proxy's address for
every request, every verification code has six digits, and the limits count all
requests through the proxy as one place. The
server's log says so the first time it happens. When the proxy passes on
something that is no address, the page says *unknown, through* the proxy.

## With an invitation link

A link lets one device in without a code. On a trusted terminal configured with your personal operator token, run

```sh
paapeos devices invite --role viewer --name "Pocket"
```

The terminal prints the invitation's id, a link such as
`https://paapeos.homelab.example/device/enrol#3f9c…` and a QR code of the
same link. Scan the QR code with the new device or open the link in its
browser. The page asks before anything happens, and signs in only when
you press **Sign in** on it; it then stays signed in after a
restart. Opening the link in a browser shows whom it is for and spends
nothing; a chat's link preview or a mail scanner that fetches it learns
nothing at all. The page
needs JavaScript to read the link: without it, the button stays off.
Where the server has a certificate authority of its own, a new device first warns
that the page is not safe: it is solved once, on that device, at
[`/trust`](trust-the-house.md#4-trust-it-on-each-device).
On an Android phone the page also offers **Open in the
application**, which hands the invitation to the
[Android client](install-android-client.md) instead, and **Download the
application**, which downloads that client from the server
[when it keeps it](offer-programs-to-devices.md).
Check the label under **Devices** or with `paapeos devices list`.
Use `--role member` for a member's access. Use `--role operator` only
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

## When it does not work

| The new device says | Why, and what to do |
|---|---|
| Request expired | A request lasts 5 minutes and works once. Ask again: the name is kept. |
| Access refused | An administrator refused it, or the code given was another. Ask again if that was a mistake. |
| Too many requests | The button works again when the time is over. After a refusal or a wrong code an address waits a minute; after three in ten minutes, an hour. Each address may ask 5 times a minute (an IPv6 client counts by its /64 network), at most 3 devices wait from one address and 16 in all: one more takes the place of the oldest. |
| Cookies blocked | The browser refused the cookie of the access. Allow cookies for the address the page names, then **Try again**. |
| Connection without HTTPS | Browsers keep the access only over HTTPS, or on the server's own computer. The page has the lines to configure. |

| The approving device says | Why, and what to do |
|---|---|
| No request with this code | It was mistyped, has expired, or was answered. |
| Wrong code | The code was not the one the device shows. The request is closed; let the device ask again. |
| To approve, sign in with the browser | Approving needs a browser session, not a token sent by a program. |
| Your role does not allow this approval | You cannot grant a role above your own, nor approve for somebody else unless you are an administrator. |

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

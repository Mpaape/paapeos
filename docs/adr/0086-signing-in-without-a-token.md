# 86. Signing in without a token: the verification code, the server's own approval, and what a device may be given

Date: 2026-12-24. Status: accepted. Amends [ADR 4](0004-actions-with-tokens-and-audit.md) (the first administrator needs no token), [ADR 12](0012-remembered-devices.md) (what is compared, what is proved, how long), [ADR 40](0040-device-enrolment.md) (an invitation is no longer the only way to the first device) , [ADR 44](0044-people-in-settings.md) (an approval may create the user), [ADR 33](0033-certificates-and-reach.md) (the certificate before the browser's warning) and [ADR 59](0059-updates-of-apps-and-programs.md) (the project's own clients are public).

## Context

A new server had one way in: a token that its owner makes with a command, whose hash goes in the configuration. An installation that made the token for them kept it in a secret that nobody had told them about. The sign-in page offered to approve the browser from a device already signed in, and there was none. The first person never got in.

The second device worked, on paper. Whoever approved typed eight letters, and to admit an administrator, or somebody else's device, also the token again, or signed in afresh at the identity provider. An administrator who never had a token has neither, and some providers do not prove a fresh sign-in at all.

## Decision

### A request, and its verification code

A browser asks to be let in with the name of the person (1 to 40 characters). The request keeps that name as typed, what asks (from the `User-Agent`), where from, when, and a **verification code**, which the asking device shows large and nobody else is told:

- **two digits** when the request certainly comes from `[server] local_networks`: this machine and the private ranges, unless the owner lists others;
- **six digits** from anywhere else, and whenever the origin cannot be told: the peer forwards for others and is not in `trusted_proxies`, or a header names an address elsewhere. A client that writes such a header only makes its own code longer.

With two digits go two others, drawn once and kept with the request: none is of another waiting request, and the order of the three is random and the same for every approver.

The eight-letter user code, the device code, the approval link and its QR code of ADR 12 stay as they are: programs, televisions and the clients use them. The verification code alone collects nothing.

A request lasts five minutes and gets **one answer**. Sixteen wait at once, three from one place; before the first administrator, three in all and one from a place. A place that was refused, or whose code was given wrong, waits a minute; after three times in ten minutes, an hour.

### Who answers, and how

`/device` shows an administrator every request, and anybody else those for themselves at no more than their own role. It says what asks, from where, since when, for whom and as what. The name typed is a proposal: the approver's own name means the approver, another user's means that user (to an administrator), and any other a **new user**, a member. An administrator may change the user, the role and how long ("Today only").

The server, not the page, decides how the code is given:

| The code has | The role is | For | Given by |
|---|---|---|---|
| two digits | member | a new user, or the approver | choosing one of three, or typing it |
| two digits | member | another user who exists | typing it |
| two digits | viewer, administrator | anybody | typing it |
| six digits | any | anybody | typing it |

A choice where typing is asked for counts as a wrong answer. A wrong answer ends the request, is audited, and both devices say so. A program is always answered by typing its code: the verification code, or the user code that older clients show.

Approving a new user creates them, through the use case that Settings uses, and each step is audited. A browser let in is remembered where the server can remember it, unless "Today only".

### The server's own approval

`paaped approve` lets a device in from the server itself. It runs where the server runs, as the account the server runs as, and speaks to it over a channel nobody else has:

- at start the server makes 256 random bits, keeps them in memory and writes them to `local.key` beside the state file, readable by its account only (mode `0600`; on Windows, the access list of the directory). It is removed on a clean stop and new at every start;
- the routes under `/local/v1/` answer only when the connection comes from this machine, no `Forwarded` or `X-Forwarded-For` header is there, and `Authorization: Local <key>` matches in constant time. To anybody else they are an address that does not exist. No session, token or probe of the server's own opens them.

The command shows what asks, from where and since when, and takes the code once: a code that matches no request ends every request it had listed. Without a terminal the code is an argument, and it never takes the first request to come.

**While no administrator ever signed in**, the sign-in page is the initial setup: it asks by itself and shows the line to run, written for how this server is installed. The device let in then gives a name and becomes the first administrator. A note in the state store says that an administrator came, by any way, and ends the setup for good; a token in the configuration does not count. A store that cannot be read is taken for a server that was set up.

**On a server that has users**, the command asks whose the device is. It promotes nobody: the role is that user's own.

`[auth] mode = "token"` with no token is accepted when `[state] path` is set, and is what a new installation starts with.

### How a device reaches the server

The server tells how a request arrived: over https or http as `X-Forwarded-Proto` says; over http when nobody forwarded it; from this machine itself, which a browser counts as secure; or **unknown**, when a proxy forwarded it and does not say, or when what it says cannot be (a browser sends `Sec-Fetch-*` and `__Host-` cookies to secure addresses only).

**Over http, when `[server] public_url` is https:**

- a page being opened is redirected there (`308`, the same path). Not when the server has a certificate authority of its own: a device that does not know it would land on the browser's warning, so it gets the page below;
- everything else (a form, the API, a program) is refused with `400` and the kind `https_required`, its body unread. It is never redirected, which would send the same secret in clear again;
- unknown is let through and never redirected, or a proxy that ends TLS and does not say so would go round for ever. The log names the proxy once, and the header to set.

**A server with no https** says so in the place of any page whose cookie a browser would drop. **A browser that kept no cookie** is found out by a mark (`sent=1`) in the address it is sent to with one, and is told so.

**The certificate, before the browser's warning.** The page over http says that the certificate is not known, hands over the certificate or the profile, and leads through installing it, with a picture of the system's own warning, and comparing it. Its script asks whether https answers, and goes on when it does.

**The applications.** `/get` is public, with the project's own clients. The server keeps its Android client, at its own version, by default (`[updates] keep_clients`); until it does, the page leads to the project's release.

## What changes in earlier decisions, the attack each change opens, and what answers it

**ADR 4: identity is a token the owner creates.** The first administrator, and any device later, may be admitted by the server's command.

- *Opens:* whoever runs a command as the server's account, or in its container, becomes administrator.
- *Answers:* that account already reads the state file and may write the state of the settings, so it gains nothing new. The channel is this machine and a key only that account reads, refused as soon as a proxy forwarded the request. Every use is an audit event of its own (`device.approve_local`) and is told to every administrator. Being first on the page gives nothing: there is no moment after a start in which the first to come wins. A stranger who opens a new server first gets a code that nobody types, and the command names what asks and from where.

**ADR 12: the approver types the eight-letter code.** People compare a verification code instead, one of three for a new member on the local network.

- *Opens:* one careless tap lets a stranger in, one time out of three, as a member.
- *Answers:* one answer for a request, and a wrong one ends it and makes its place wait. The page says what asks, from where, for whom and as what. The buttons answer nothing in the first second, so a tap meant for the page before is lost. Every administrator is told who was let in. Outside the local networks, or when the origin cannot be told, six digits are typed. The device code still stands between a code and a session.

**ADR 12 and 44: to admit an administrator, or another user's device, the approver proves who they are again.** No longer asked on `/device`.

- *Opens:* a copy of an administrator's cookie admits the thief's own device as administrator.
- *Answers:* what a session approved ends with it when the copy is found by the rotation of its secret, or the session is revoked. The code is typed, so a page under the thief's control cannot have the owner tap it. Every administrator is told at once.
- *Not answered:* a program that runs on the approver's own unlocked device.

**ADR 84: a new account that may sign in is added after a token typed or a proof at the provider.** The server's own command is a third proof, for five minutes in the browser it let in, and for whatever still asks who one is (an invitation, a program that may act). The administrator this decision is for has neither of the other two.

- *Opens:* a copy of that browser's cookie, taken within those five minutes, may add an account.
- *Answers:* so it is after a token typed. The command needs the server's account, and the code of the browser that asks. A browser approved from another device proves nothing, whoever approved it.

**ADR 12: not remembered unless ticked; ten minutes.** A device let in is remembered unless "Today only"; a request lasts five minutes.

- *Opens:* a borrowed computer stays signed in.
- *Answers:* the limits without use and in all stay, **Devices** ends it, and the choice of two words is on the same page.

**ADR 40: the first device is let in by an invitation.** The invitation stays, for whoever holds a token; a new server no longer needs one. Nothing is opened: its secret, its limits and the ten minutes it lasts are as they were.

**ADR 44: the operator names the user, in Settings.** The asking device types a name, and approving may create the user.

- *Opens:* a stranger types the name of somebody.
- *Answers:* a name is no proof, and the asking device learns nothing from it: the same page, whatever was typed. A name that exists is admitted only by an administrator who types the code. A user created this way is a member unless an administrator chooses otherwise and types the code.

**ADR 33: the authority is taken from a page over https.** The page that precedes the warning is served over plain http.

- *Opens:* whoever is in the middle of the network at that moment changes the certificate, or the page.
- *Answers:* the page holds nothing secret, sets no cookie, has no form and takes no name. It prints no fingerprint: whoever changed the file would print the true one beside it. The comparison is between the device's own settings and a device already signed in, and it is a step of the path, not a link. A certificate that differs is removed by the steps the page gives. An application's file is never offered from an http page: only from the project's release, or from an https address the device already trusts.
- *Not answered:* a changed page can still send the person elsewhere, as any page over http can. A public certificate, where nothing is installed on any device, stays the recommended set-up.

**http was served as it came.** It is redirected for a page and refused for the rest. This opens nothing: it closes the silent loss of the cookie, and a secret sent in clear a second time. No `Strict-Transport-Security` is sent over http, and none is added over https. A program inside the network that spoke plain http to a server whose address is https is refused now, and has to be given the https address.

**ADR 59: what is kept is for signed-in devices, and nothing is kept unless asked.** The project's own clients are public, and the Android one is kept by default.

- *Opens:* anybody who reaches the server learns its version, and can have it send the file again and again. A server that asked nothing of the internet now asks the project's releases for one file.
- *Answers:* the files are public releases already. Only the project's clients are opened, never another kept program. Each address may download 6 times a minute and 30 an hour. What is kept is checked against the signed sums of the release, as every kept program of the project is. `keep_clients = false` turns it off.

ADR 41 is unchanged: the Android client still relies on the authorities installed on the phone. Trusting the server's authority inside the application alone, proved by the verification code, is left for later.

**The page says "No signed-in device to approve".**

- *Opens:* a stranger learns that nobody would answer.
- *Answer:* it is said to the local networks only.

## Consequences

- A server with nothing in its configuration but `[state] path` can be used without anyone making, keeping or typing a token. The token stays for programs, and behind its own link on the sign-in page.
- Whoever has the server's account has the server. That was so before; now it is written down, and used.
- The verification code is worth what the approver's attention is worth, which is why the server types what matters and chooses only what a member may do.
- A server behind a reverse proxy that is not in `trusted_proxies` asks for six digits from everybody. That is the safe mistake.
- In setup the sign-in page answers from anywhere that reaches the server, as a page that can only be completed on the server itself.

## Alternatives

- **The first browser to open a new server becomes its administrator.** Common, and a race that a scanner of addresses wins.
- **Print a token, or a code to type in the browser, in the server's log.** A log is copied, shipped and read by more people than the server's account, and the secret would stand in it.
- **A socket of its own instead of loopback and a key.** Better on Unix, another thing altogether on Windows, and a mount of its own in a container.
- **Keep the token typed again for administrators only.** The person this decision is for has none.

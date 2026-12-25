# 86. Signing in without a token: the verification code, the server's own approval, and what a device may be given

Date: 2026-12-24. Status: accepted. Amends [ADR 4](0004-actions-with-tokens-and-audit.md) (the first administrator needs no token), [ADR 12](0012-remembered-devices.md) (what is compared, what is proved, how long), [ADR 40](0040-device-enrolment.md) (an invitation is no longer the only way to the first device; how long it lasts, whether it may be sent, what its page says), [ADR 44](0044-people-in-settings.md) (an approval may create the user), [ADR 33](0033-certificates-and-reach.md) (the certificate before the browser's warning), [ADR 59](0059-updates-of-apps-and-programs.md) (the project's own clients are public), and [ADR 27](0027-visual-shell.md) and [ADR 30](0030-settings.md) (the default theme, and where it applies).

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

Whoever waits is never left without a way on. On the local networks the page of signing in, the one that nobody answered for a minute and the one of a request that expired lead to the server's own approval: somebody whose signed-in devices are lost is told nothing of that by a request that waits. A page that shows the command stays while somebody goes to run it: when its request ends by time it asks again by itself, with a new code, and nobody is told a second time. A token is offered where the configuration has one.

A request lasts five minutes and gets **one answer**. Sixteen wait at once, three from one place; before the first administrator, three in all and one from a place. A place that was refused, or whose code was given wrong, waits a minute; after three times in ten minutes, an hour.

### The applications, the television and the terminal

`POST /api/v1/device/code` answers with `verification_code` too, and each client shows it: the Android application and the television large, the desktop application and `paapeos login` beside the eight letters. A server older than this sends none, and there the eight letters are used as before. A client may send `name`, what the person typed as their own: a proposal, like the one of a browser. A refusal says `mismatch` when the code given was another one.

- **The Android application** asks the name once and keeps it. While it waits, **Continue in the browser** opens its own request in the phone's browser, where the person signs in as the server offers and answers it. The page after the approval has **Back to the application** when what asked says that it is that application and the approver reads on Android.
- **A link of the server's page** may open the application with an address, `paapeos://<server>/`, and with nothing else.
- **The television** asks when it opens, and again when nobody answered, twelve times: an hour. Then it waits for its remote. A refusal or a wrong code is never asked again by itself. It neither lists nor answers requests.

### Who answers, and how

`/device` shows an administrator every request, and anybody else those for themselves at no more than their own role. It says what asks, from where, since when, for whom and as what. The name typed is a proposal: the approver's own name means the approver, another user's means that user (to an administrator), and any other a **new user**, a member. An administrator may change the user, the role and how long ("Today only").

The server, not the page, decides how the code is given:

| The code has | The role is | For | Given by |
|---|---|---|---|
| two digits | member | a new user, or the approver | choosing one of three, or typing it |
| two digits | member | another user who exists | typing it |
| two digits | viewer, administrator | anybody | typing it |
| six digits | any | anybody | typing it |

A choice where typing is asked for counts as a wrong answer. A wrong answer ends the request, is audited, and both devices say so. A program that sends the name of whoever asks shows its verification code, and is answered as a browser is. Any other may be older than that code, and three codes to choose among would be a guess: it is answered by typing the verification code, or the user code that older clients show.

Approving a new user creates them, through the use case that Settings uses, and each step is audited. A browser let in is remembered where the server can remember it, unless "Today only".

### The server's own approval

`paaped approve` lets a device in from the server itself. It runs where the server runs, as the account the server runs as, and speaks to it over a channel nobody else has:

- at start the server makes 256 random bits, keeps them in memory and writes them to `local.key` beside the state file, readable by its account only (mode `0600`; on Windows, the access list of the directory). It is removed on a clean stop and new at every start;
- the routes under `/local/v1/` answer only when the connection comes from this machine, no `Forwarded` or `X-Forwarded-For` header is there, and `Authorization: Local <key>` matches in constant time. To anybody else they are an address that does not exist. No session, token or probe of the server's own opens them.

The command shows what asks, from where and since when, and takes the code once: a code that matches no request ends every request it had listed. Without a terminal the code is an argument, and it never takes the first request to come.

**While no administrator ever signed in**, the sign-in page is the initial setup: it asks by itself and shows the line to run, written for how this server is installed. The device let in then gives a name and becomes the first administrator. A note in the state store says that an administrator came, by any way, and ends the setup for good; a server from before that note finds it in its sessions, or in what an administrator did, which the audit log keeps; a token in the configuration does not count. A store that cannot be read is taken for a server that was set up.

**On a server that has users**, the command asks whose the device is. It promotes nobody: the role is that user's own.

`[auth] mode = "token"` with no token is accepted when `[state] path` is set, and is what a new installation starts with.

### Where the person already is

`/device` stays, and works without a script. On the home, which is where the server's address, the wordmark and **Close** lead while the shell is on (the overview is at `/overview`), the same request rises as a panel, answered by the same rules in the server: it takes no focus, answers nothing in its first second, and one of these panels is on the screen at a time. The home asks for what waits every three seconds, only while its page is visible. **Devices** has a choice for one device alone: "This device does not approve requests". Only a browser's session answers there; a program's credential goes on answering as before.

**An approval can be undone** for a day, by whoever gave it, whoever it is for, or an administrator: the device is out, with what came of it ([ADR 89](0089-a-name-and-a-password.md)): what it approved in turn, used or not, the credentials it issued and the password chosen on it. A user that one of these approvals created goes too, when nothing else here is theirs. The device's own page says so once.

**Adding a device of one's own** shows this server's address as a QR code, with a marker of 16 random bits. The marker is no secret and gives no power: the request it makes is for its owner, whatever role they have, and is always answered by typing the code. A second device with the same marker is refused while the first one waits, and the owner reads that another device was first.

**Signing out** on a remembered browser locks its session and keeps it: it identifies nobody, and one button on the sign-in page opens it again, with a new secret, within the limit it had. "Sign out and forget this device" is beside it. A session that is not remembered is deleted, and so is any that is revoked or that the identity provider ended.

**On its first day** a device that another device let in may not: approve, invite or issue a credential as an administrator or a viewer; end a session older than itself; make, change or take out anybody but a new member, or give one an account at the provider; or renew a certificate. A device let in by `paaped approve`, one that signed in with a token or the identity provider, and one that the holder of a token let in for themselves have no first day. A password does not end that day: whatever is signed in to with one that was chosen on such a device has what is left of it.

### How a device reaches the server

The server tells how a request arrived: over https or http as `X-Forwarded-Proto` says; over http when nobody forwarded it; from this machine itself, which a browser counts as secure; or **unknown**, when a proxy forwarded it or is one of `trusted_proxies` and does not say, or when what it says cannot be (a browser sends `Sec-Fetch-*` and `__Host-` cookies to secure addresses only).

**Over http, when `[server] public_url` is https:**

- a page being opened is redirected there (`308`, the same path). Not when the server has a certificate authority of its own: a device that does not know it would land on the browser's warning, so it gets the page below;
- the redirect sets a mark for ten seconds. Whoever comes back over http with it was at https, and a proxy says otherwise: the page is served, and the log names the proxy. A form on it is still refused;
- everything else (a form, the API, a program) is refused with `400` and the kind `https_required`, its body unread. It is never redirected, which would send the same secret in clear again. When it was forwarded, the message says what the proxy has to send: a program may show nothing else of the answer;
- unknown is let through and never redirected, or a proxy that ends TLS and does not say so would go round for ever. The log names the proxy once, and the header to set.

**A server with no https** says so in the place of any page whose cookie a browser would drop. **A browser that kept no cookie** is found out by a mark (`sent=1`) in the address it is sent to with one, and is told so.

**The certificate, before the browser's warning.** The page over http says that the certificate is not known, hands over the certificate or the profile, and leads through installing it, with a picture of the system's own warning, and comparing it. Its script asks whether https answers, and goes on when it does.

**The applications.** `/get` is public, with the project's own clients. The server keeps its Android client, at its own version, by default (`[updates] keep_clients`); until it does, the page leads to the project's release.

### One look, before the sign-in and after it

The default theme is the approved one (`cyberpunk`), on every page a person meets. `[interface] theme` still says another, and now says it for all of them: the home, the pages of tables and forms, and those of this decision. Their colours come from the same document, as the style variables of `/theme.css`: opaque surfaces between the theme's background and its text, and every text at 4.5 to 1 on each of them, whatever the theme.

Before the sign-in only the server's theme is drawn. A person's own never is, on the page, in its stylesheet or in the copy that an installed home keeps for when the server cannot be reached.

## What changes in earlier decisions, the attack each change opens, and what answers it

**ADR 4: identity is a token the owner creates.** The first administrator, and any device later, may be admitted by the server's command.

- *Opens:* whoever runs a command as the server's account, or in its container, becomes administrator.
- *Answers:* that account already reads the state file and may write the state of the settings, so it gains nothing new. The channel is this machine and a key only that account reads, refused as soon as a proxy forwarded the request. Every use is an audit event of its own (`device.approve_local`) and is told to every administrator. Being first on the page gives nothing: there is no moment after a start in which the first to come wins. A stranger who opens a new server first gets a code that nobody types, and the command names what asks and from where.

**ADR 12: the approver types the eight-letter code.** People compare a verification code instead, one of three for a new member on the local network.

- *Opens:* one careless tap lets a stranger in, one time out of three, as a member.
- *Answers:* one answer for a request, and a wrong one ends it and makes its place wait. The page says what asks, from where, for whom and as what. The buttons answer nothing in the first second, so a tap meant for the page before is lost. Every administrator is told who was let in. Outside the local networks, or when the origin cannot be told, six digits are typed. The device code still stands between a code and a session.

**ADR 12 and 44: to admit an administrator, or another user's device, the approver proves who they are again.** No longer asked on `/device`, but of who lets a program in as an administrator, since [ADR 89](0089-a-name-and-a-password.md#what-it-confirms).

- *Opens:* a copy of an administrator's cookie admits the thief's own device as administrator.
- *Answers:* what a session approved ends with it when the copy is found by the rotation of its secret, or the session is revoked: the approver's own devices, and another administrator's or a viewer's that it let in or invited. A member's stays, so that ending an administrator's old phone puts no member out. The code is typed, so a page under the thief's control cannot have the owner tap it. Every administrator is told at once.
- *Not answered:* a program that runs on the approver's own unlocked device.

**ADR 84: a new account that may sign in is added after a token typed or a proof at the provider.** The server's own command is a third proof, for five minutes in the browser it let in, and for whatever still asks who one is (an invitation, a program that may act). The administrator this decision is for has neither of the other two.

- *Opens:* a copy of that browser's cookie, taken within those five minutes, may add an account.
- *Answers:* so it is after a token typed. The command needs the server's account, and the code of the browser that asks. A browser approved from another device proves nothing, whoever approved it.

**ADR 12: not remembered unless ticked; ten minutes.** A device let in is remembered unless "Today only"; a request lasts five minutes.

- *Opens:* a borrowed computer stays signed in.
- *Answers:* the limits without use and in all stay, **Devices** ends it, and the choice of two words is on the same page.

**ADR 12: a session that signed out is over.** On a remembered device it is locked, and one tap opens it again, within its total limit.

- *Opens:* whoever holds the unlocked device comes back in.
- *Answers:* the device's own screen lock is the lock, as it is for a session that was never signed out. "Sign out and forget this device" is offered beside it, and is the only thing that happens where the device is not remembered. Revoking it from another device deletes it. The secret is replaced at each return, and an old one that comes back ends it. The total limit is never passed. Asking the device's own lock at that tap (a passkey) is left for later.

**ADR 12: what a new device may do.** Its first 24 hours have less.

- *Opens:* nothing. A person who lost every other device waits a day, or uses the server's own command.
- *Answers:* what the copied cookie of an administrator left open above. A device that a thief admits can neither make administrators nor remove the owner's devices before the owner had a day to read the notification and undo it.

**ADR 40: the first device is let in by an invitation.** The invitation stays, and a new server no longer needs one. That opens nothing.

**ADR 40: an invitation lasts ten minutes and is shown privately.** One for a member may be sent, and lasts 24 hours. An administrator's or a viewer's lasts ten minutes and is only a QR code on the screen of whoever made it.

- *Opens:* whoever reads the message first signs in as that user, a member.
- *Answers:* it works once. The inviter and every administrator are told at once, with "Undo". "Cancel invitation" ends it while it waits, and so does a restart of the server.

**ADR 40: the page of an invitation tells nothing before the button.** Whoever holds its ticket learns the display name of the invited user.

- *Opens:* a stolen link shows a name.
- *Answers:* the same holder could take the whole grant. The role and the inviter stay hidden. The question is asked with the ticket in the body, from this site only, and is limited. A preview of the link still learns nothing, because the ticket is in the fragment. A ticket that is spent, expired or unknown gets one answer.

**ADR 44: the inviter proves who they are again.** No longer asked, as for an approval: the first day of a device, the notice to every administrator, and that an administrator's or a viewer's device ends with the session that invited it, and is not let in once that session is gone, stand in its place. Giving a person an account at the identity provider keeps its proof (ADR 84): that way in would outlive the session.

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

**ADR 27 and 30: the default theme is `auto`, and the pages outside the shell have a look of their own.** The default is the approved theme, and those pages take the shell's. It opens nothing. It makes public what was not: the stylesheet of the server's theme, and the wallpapers also while the shell is off. Neither names anybody, and a page before the sign-in tells nobody who uses the device or what they chose. A page that does not exist, opened by a stranger, no longer lists the sections of the server either.

**The page says "No signed-in device to approve".**

- *Opens:* a stranger learns that nobody would answer.
- *Answer:* it is said to the local networks only.

**ADR 40: a link opens the application only with an invitation.** One with the address of a server alone does too.

- *Opens:* any page can hold such a link and lead the application to a server of its author, who would learn the person's name and could show a page that imitates this one.
- *Answers:* the address is treated as one a stranger typed: HTTPS only, with no user, query or fragment in it. The application shows it and sends nothing but the question every client asks, whether a sign-in is needed. The name kept from another server is not sent, not even when a failed attempt is tried again, until the person answers the page that shows the address. An application that is signed in, or waits, is not moved by a link. **Back to the application** names the package and carries nothing.
- *Not answered:* a person who reads another address and goes on.

**ADR 12: a television asks when somebody chooses to sign in.** It asks by itself.

- *Opens:* a television left on tells the administrators again and again, and keeps one of the sixteen places.
- *Answers:* twelve requests, and then the remote. The limits of a place count it like any other.

## Consequences

- A server with nothing in its configuration but `[state] path` can be used without anyone making, keeping or typing a token. The token stays for programs, and behind its own link on the sign-in page.
- Whoever has the server's account has the server. That was so before; now it is written down, and used.
- The verification code is worth what the approver's attention is worth, which is why the server types what matters and chooses only what a member may do.
- A server behind a reverse proxy that is not in `trusted_proxies` asks for six digits from everybody. That is the safe mistake.
- In setup the sign-in page answers from anywhere that reaches the server, as a page that can only be completed on the server itself.

- The audit keeps an approval and its undoing, both.

## Alternatives

- **The first browser to open a new server becomes its administrator.** Common, and a race that a scanner of addresses wins.
- **Print a token, or a code to type in the browser, in the server's log.** A log is copied, shipped and read by more people than the server's account, and the secret would stand in it.
- **A socket of its own instead of loopback and a key.** Better on Unix, another thing altogether on Windows, and a mount of its own in a container.
- **Keep the token typed again for administrators only.** The person this decision is for has none.

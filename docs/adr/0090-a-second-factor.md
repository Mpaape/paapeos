# 90. A second factor, from an authenticator app

Date: 2026-12-25. Status: accepted. Amends [ADR 89](0089-a-name-and-a-password.md) (a password alone may not be enough, for the users who ask for it).

## Context

Since ADR 89 a name and a password open the server from anywhere it is reached. The limits make guessing slow, and nothing helps when a password is known: used at another service that lost it, read over a shoulder, typed into a page that imitates this one. The person this is for signs in alone, from a telephone, and asked for a code of an authenticator app.

## Decision

**A user may turn on two-step verification: after the right password, a code of an authenticator app is asked, and no session exists before it is right.** Each user's own, chosen by them, off until they turn it on.

### The code

- A time-based code, [RFC 6238](https://www.rfc-editor.org/rfc/rfc6238): SHA-1, six digits, thirty seconds, one step either way for a clock that is off. It is what every such app reads; the crate `totp-rs` makes it, and its tests are those of the standard.
- **Each code is good once.** The step of the last one is kept, and that step and any before it are refused, across restarts. One is kept as used before the answer says that it was right, so that the same one sent twice at once opens one session.

### Where it is asked

| Way in | A code |
|---|---|
| Name and password, in a browser, in an application, with `paapeos login --user` | asked |
| Typing the password to confirm who one is (`/login?why=prove`) | asked: it opens a session as signing in does |
| Another device's approval, an invitation, the server's command `paaped approve` | not asked: whoever gives it is in already, or has the server |
| A token of the file, a credential | not asked: it is a program's, and 256 random bits are not guessed |
| The identity provider | not asked: it has its own |
| Coming back to a browser that signed out and is remembered | not asked: the device was let in, as in ADR 86 |

### Turning it on

At `/second-factor`, from Devices, from the page of the password, from the system's menu and from the search. Only a session that may choose the password may (ADR 89: the whole role of its user, not on its first day when it reads the whole system), and **the password is typed there first, whenever the person signed in**: what it opens lasts five minutes. The page then has the QR code, the key in groups of four with a button that copies it, and on a telephone, whose owner cannot read their own screen, a button that opens the same `otpauth://` address in the authenticator app. Nothing is on before a code made from that key was typed.

It is done in a browser or in an application on a device of the user's own (2026-12-30): who signs in from a telephone has the page in the application. There the button hands the key to the authenticator app through the system, which only a page of paapeOS may ask for, never one of a service. An application's credential gives nothing by itself, since every step takes the password; for the same reason the page of the password, which may ask for none, stays in the browser, and the applications do not offer it. A program that acts for somebody has neither.

Then ten **recovery codes** are shown, this once, with buttons to copy them and, in a browser, to keep them in a file (the applications save no file that a page makes). Each signs its user in once, in the place of a code: they are for a lost telephone.

### At sign-in

- The first page answers a wrong password as it always did, whoever's it is: nobody learns there who has a second factor. Only the right password leads to the page of the code.
- What waits is held in memory for five minutes: the user and their generation, the password that was right, the page they asked for. A cookie of its own names it (`__Host-`, `HttpOnly`, `SameSite=Strict`), and it opens nothing. A program gets a ticket in its place, and neither is any use to the other.
- **Five wrong codes end it**, and the password is typed again. Each counts among the attempts of the user and of the address, which the right password no longer forgets by itself: whoever has the password gets ten attempts in ten minutes at a million codes from one address, and sixty from everywhere.
- When the code is right the password is looked at again: one that was changed or taken back meanwhile opens nothing. So does the generation of the user.
- **When the store cannot say whether somebody has a second factor, nobody comes in with a password.** The other ways stay.

### What is kept

In the state store, under the name of the user and their generation, as the password is: the key, the step last used, the recovery codes as SHA-256 hashes, when it was turned on, and the approval that the session it was turned on from came of.

**The key is readable there.** The server has to make the same code, so it cannot be a hash. The state file is as secret as the server's private key, and a copy of it, a backup included, holds the key of every second factor: whoever reads it can make the codes, and still needs the password, of which it has only a hash. To encrypt the key with another one kept beside it would protect nothing and look as if it did.

### What ends it

- **Its user**, on the same page, with the password and a code or a recovery code.
- **Undoing the approval** of the device it was turned on from, or of the one its session came of (ADR 86, 89), as it takes back a password. Otherwise whoever was let in by mistake would leave its user with a code they cannot make.
- **`paaped second-factor --user NAME --off`**, on the server, for who lost both the telephone and the recovery codes.
- Removing the user. Somebody added again under a freed name inherits nothing.

No administrator turns off somebody else's from a page: whoever took an administrator's session could then take any user's. The command needs the server.

Turning it on, turning it off, a recovery code that was used, and one taken back are recorded in the audit log and told to its user, among their own notices, with the device and the address. A key, a code or a recovery code is in no log, no audit entry, no address, and no answer after the first showing.

### Programs

`POST /api/v1/session/password` answers `401` with `error: "second_factor"` and a `ticket`; `POST /api/v1/session/code` takes the ticket and the code and answers as the first does. `GET /api/v1/version` announces `second_factor`. The applications ask for the code on a page of the same look, and keep the ticket, on a telephone, while its owner reads the code in another application there: Android may end the one that was left.

An application older than this answer says that the password was not accepted. So the page that turns it on names the version that the applications need, and those of the user that came by with an older one since the server started. A program that is signed in stays signed in.

## Consequences

- A password that somebody else knows opens nothing without the telephone, for whoever turned this on.
- It does not stop a page that imitates this one and passes the code on within its half minute. Only a passkey does, which is bound to the address; it can stand beside this one later.
- Whoever loses the telephone and the recovery codes needs another signed-in device, or somebody with access to the server.
- Whoever holds a live session of a user without a password can choose the first one (ADR 89) and turn this on with it. Its user is told of both, and undoes them on the server.
- A version older than this one does not know what is kept, and asks for the password alone. Going back to one is turning everybody's off until the newer one runs again.

## Alternatives

- **Passkeys now.** Stronger, and they need a name the browser takes for a domain with a certificate it trusts, which is what a server at home gets last.
- **A code by e-mail or message.** Another service in the way of signing in to one's own server, and a mailbox is often open on the same telephone.
- **Asked at every approval too.** The approver has already come in with theirs; asking twice teaches people to type codes without reading why.
- **Imposed by an administrator.** A rule for everybody can come later; what a person turned on themselves they know how to use.
- **No recovery codes, only the server's command.** Somebody away from home with a new telephone would stay out.

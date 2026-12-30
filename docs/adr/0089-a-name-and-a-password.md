# 89. A user signs in with a name and a password

Date: 2026-12-25. Status: accepted. Amends [ADR 17](0017-single-sign-on.md) (paapeOS is still no identity provider for others, and now keeps the passwords of its own users) and [ADR 86](0086-signing-in-without-a-token.md) (another signed-in device is one way in, no longer the first; a program let in as an administrator asks for a proof again).

## Context

ADR 86 took the token out of signing in and put another signed-in device in its place. For somebody alone with one telephone that is a circle: to enter the first device one needs a device that is in. The server's own command breaks it, for who is at a computer with access to the server; an identity provider breaks it, for who has set one up. On the night the first person used the new application on a telephone, the approval was given on the server within seventy seconds, and still they did not get in: the telephone had paused the application, and the code expired.

What a person expects is a name and a password.

## Decision

**A user of the server may have a password. While at least one does, the sign-in page and the applications ask for a name and a password first**; another device, the identity provider, a token and the server's certificate are one step behind.

### How it is kept and checked

- As an **Argon2id** hash (the `argon2` crate, its defaults: 19 MiB, two passes) in the state store, under the user's name and their generation in the roster: somebody added again under a freed name does not inherit it. Never in the configuration, a log, the audit log or an answer.
- At least 8 characters and at most 128, none of the few that anybody tries first, and not the user's name. No other rule: rules about digits and signs make passwords worse.
- A password is right as it was typed, without the spaces at its ends, or with its first letter in the other case. A telephone's keyboard adds the one and changes the other, and the person sees only dots. How many forms are compared depends on the typed text alone, and the three count as one attempt. The spaces at the ends are left out of a new password too. (Added on 2026-12-25, after an owner was refused with the right password.)
- A name that nobody has, a user without a password and a wrong password get the same answer after the same work.
- At most 10 attempts in 10 minutes from one address, and 60 for one user from everywhere. The page says how long to wait. The right password forgets the attempts of its address. The larger number for the user is on purpose: a neighbour cannot shut somebody out from one address. No more than 4096 addresses and names are counted at once: past that the oldest that is not a user's gives way, so that names of nobody neither shut everybody out nor take the count of a user away.
- Two hashes at once; who waits ten seconds for a turn is told to come back.

The name is the one people read, the one everything records, or the address of an account of theirs.

### What it opens

The session of a device let in for that user: with their role, listed under Devices, ended when it is revoked, when the role changes or when the user is taken out. A program sends the same to `POST /api/v1/session/password` and gets a credential of its own, as an approved device does. `GET /api/v1/version` announces the feature `password`, so that a client asks for one only where it works. That route takes `application/json` alone: a page of another site can send a plain form without asking, and would spend the attempts of whoever reads it.

Whoever asked another device and waits in vain is offered the name and the
password before anything else, on the page that nobody answered for a minute
and on the one of a request that expired; the request is withdrawn when they
come in. Where no administrator is signed in, the way beside the password is
the server's own command and not another device. A new server, where no administrator signed in yet, asks for them too
once `paaped password` gave somebody one, with the initial setup one step
behind.

### What it confirms

**A password confirms who its user is, for five minutes, as a token does.** What asks for a proof ([ADR 84](0084-provider-accounts-belong-to-people.md)) leads to `/login?why=prove`, which asks for the password first, and opens a new session in the place of the one there was.

**A program that is let in as an administrator asks for that proof too.** A browser's session is a cookie, which may be a copy, and is asked for a proof before it gives an account, raises a role or issues a credential that acts. A program's credential comes with every request and was taken for its holder's word. So a copied cookie let a program in, and a day later that program did all three. The proof comes before the verification code, which is still good after it. A program with less, and a browser, are let in as before (ADR 86).

**What only a cookie let in is worth that cookie.** The same holds of the two other ways a copied cookie had to make its own proof:

- a password chosen in a session of which only the cookie is known signs its user in and confirms nothing. One confirms that was set by the server's command, chosen by typing one that confirms, or chosen within fifteen minutes of signing in with a proof: a token, an authentication that the provider confirms, the server's command, or a password that confirms. Where the user's does not, the page says so and asks for another proof; the password chosen after it confirms from then on;
- a program that comes in by an invitation from such a session, or with such a password, is let in, and is refused what asks for a proof.

A password that an older version kept confirms: nothing tells how it was chosen. A program that one let in goes on doing what it did.

### How a user comes to have one

- **After being let in** by an invitation, by another device or by the server, a browser of a user without a password shows **Create password** before the home. It may be left for later.
- **At `/password`**, at any time, from a session of their own. Another password asks for the one they have, unless they signed in within the last 15 minutes: that is how somebody who forgot it, and came in some other way, chooses a new one.
- **`paaped password --user NAME`**, on the server, for who has no other way.

Setting a password is recorded with who did it, and told to its user among their own notices, with the device and the address it was done from, or that the server's command did it. So is a password that is taken back. Nobody else is told.

A password signs in with all that its user may do, and outlives the session it was chosen from. So:

- **only a session with the whole role of its user chooses one**: not a browser that was let in for an administrator as a member;
- **a device that another one let in does not on its first day** (ADR 86) when its user reads the whole system. A member's may choose the first one, and is always asked for the one they have before another;
- **undoing an approval undoes what came of it**, whoever it is of.

What came of it is known by an id, not by the time. A session came of the approval that let its device in, or of the one that the password it was opened with was chosen under. Whatever is made from a session keeps a copy of that id: a password, a credential, an invitation, an approval. Undoing one takes back, by that id:

- the password, and every session opened with it, also one that signed out and could be opened again;
- the credentials, with those they issued in turn;
- the invitations and the approvals that nobody used yet;
- every device let in from one of those sessions, and what came of that one in the same way;
- the users that one of these approvals or invitations created, unless something else here is theirs.

What came by another word stays: a password that the user had before, a device that somebody else let in, whatever was done with a token, the provider or the server's own command. So undoing the television does not put out those whom the laptop let in an hour later. The approval itself is kept for its day apart from its session, which may be gone: a browser that signs in again ends the one it was given. It is kept before that session is opened: when it cannot be, nobody is let in, the device is told to try again, and an invitation is not spent. While one is undone nobody is let in, and a password or a credential that was on its way is taken back when its session has ended. What an older version kept has no such id, and is never undone by one.

## Consequences

- A person needs one device, and nothing else, to sign in.
- A live session can give its user a first password, so a copied cookie could. It could let another device in already (ADR 86). Both are recorded and told, and neither confirms who the user is.
- An administrator who has no token, no provider that confirms and no access to the server has no proof until somebody who has that access runs `paaped approve` or `paaped password` for them. They sign in and administer, and let no program in as an administrator.
- A server reached from the internet is now open to guessing, slowly. Its owner may leave passwords unused, or put the server behind the provider; a second factor came with [ADR 90](0090-a-second-factor.md), for the users who turn it on.
- The sessions opened with the former password stay. Whoever changes it because somebody else knew it also revokes those devices.

## Alternatives

- **Passkeys first.** Nothing to guess and nothing to type, but they need a name that the browser takes for a domain and a certificate it trusts, which is what a server at home gets last. They can stand beside the password later.
- **Only the identity provider.** It asks each owner to register an application with a company before the first telephone enters.
- **A one-time link in place of a password.** That is the invitation: somebody has to send it.

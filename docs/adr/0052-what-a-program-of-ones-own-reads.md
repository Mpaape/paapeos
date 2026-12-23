# 52. What a program of one's own reads

Date: 2026-12-22. Status: proposed. Amends
[ADR 22](0022-credentials-and-audience.md) and
[ADR 31](0031-household-people.md).

## Context

A program approved from another device (`ana/laptop`, RFC 8628) acts in
its approver's name and reads none of their own things: ADR 31 let only an
issued credential carry a grant, and left a grant at approval as future
work. Only an operator issues credentials, so a member had no way at all to
let a program of theirs read their messages, photos, decks or files.

## Decision

1. **The approval may carry a grant.** Approving a program, the person
   ticks which of their own things it reads: `messages`, `photos`, `study`,
   `files`, `apps` (`paapeos_core::people::Own`). Nothing is ticked by default, on
   the page `/device` and in `POST /api/v1/device/approve` (`reads`).

2. **Only a person grants, and only what is theirs.** The approver is a
   person signed in as themselves: a browser session, or their own token in
   the API. A program's or an agent's credential approves nothing. The grant
   reads for the approver, never for a name in the request. These are the
   checks of an issued credential's `reads` (ADR 31), shared by both.

3. **Only a program is granted.** A browser signs in as its approver and
   reads what they read; a grant for one is refused. A device an operator
   lets in for someone else (ADR 44) is granted nothing: what is another
   person's is not the operator's to give.

4. **The program stays a program.** It is a `client`, named
   `<approver>/<name>`, with the grant `{ person, reads }`; every use case
   asks `Asker::owner` as for an issued credential. This holds too for a
   program approved by a device that was itself let in for a person: it is
   not that person, and reads only what they tick. A grant means what it
   means for a credential: `messages` includes marking read and replying in
   the person's inboxes, and `study` making, reviewing and removing their
   decks and cards.

5. **It ends with what it rests on.** The grant is kept in the session's
   record, so revoking the device ends it, as does everything that ends a
   program's session. It also ends when the approver's access generation in
   the roster changes (their role changed, they were removed, or removed and
   added again), however they signed in.

6. **It is seen.** The approval and the sign-in are audited with what is
   read (`reading ana's messages`), and the devices list (the page, the
   API's `reads`, `paapeos devices list`) shows it.

A record kept before this has no grant: it loads, and reads nothing.

### The screens of installed apps

`apps` opens the person's screens of installed apps: the app is told the call
is for them ([ADR 14](0014-app-protocol.md)). It is more than reading: the
device also presses the buttons of those screens as that person, within what
its role and the app's grants already allow. So its sentence says both:
"Open my screens of installed apps and use their buttons".

A grant cannot be added to a session, so a device approved before this kind
existed stays without it. The core says so, not each app: where such a
program opens a section that holds an app served over HTTP, a notice above
the app's blocks says to approve the device again, with a link to where
devices are approved.

## Consequences

- A member can let a program of their own read their things without an
  operator and without handing it their token.
- A grant cannot be added to or taken from a session: revoke the device and
  approve it again.
- A copy of a signed-in browser's cookie can approve a program that keeps
  reading after the browser session ends by itself. The copy reads those
  things through the browser already, the approval is in the audit log and
  the devices list, and revoking the device ends it. Granting operator still
  asks for the approver's own proof.
- `paapeos devices approve` grants nothing: ticking is on the page or in the
  API.

## Alternatives

- **A program reads what its approver reads.** Rejected by ADR 31: a
  program is not the person.
- **Issue a credential instead.** It stays the way for an agent that cannot
  show a code; a member issues one too (below).
- **Ask for the approver's token again to grant.** Not chosen: issuing a
  credential with `reads` from a session asks for none, and the two should
  not differ.

## Credentials a member issues

Not every agent can show a code (a cron job, a runner), and only operators
could issue the credential it takes, so a person could not give their own
agent their own things without asking one.

1. **Anyone signed in as themselves issues for their own programs**, whatever
   their role: kind `agent` or `client`, a role up to their own, with `reads`
   as above. A machine joins the pool and an app belongs to the installation:
   both stay an operator's. A program that is no operator's issues nothing.
   An operator, person or program, issues as before (ADR 22).
2. **Each sees and revokes only their own.** A credential is theirs when they
   issued it and are still that person at the same access generation (ADR
   44). Another's answers as if it did not exist, and nothing is recorded. An
   operator sees and revokes every one.
3. **At most eight** for a person who is no operator, expired ones included
   until revoked, besides the server's own limit.
4. **It ends as any credential does**, and with its issuer: a change of their
   role or their removal from the roster refuses it at its next request.
5. **Over MCP** a member's program has `sections` and the reads its grant
   names, nothing that acts. Over the API a `messages` grant also allows
   mark-read and reply, as said above. The credential tools stay an
   operator's.

The Programs page (`/credentials`) offers only what the person may issue and
is linked from the navigation, since members open no Settings.

## Somebody known only through single sign-on

A person of the roster leaves when the house says so, and their credentials
end then. Somebody the server knows only from a sign-in with the identity
provider leaves at the provider, which paapeOS is not told: a credential they
issued would outlive them. So it lasts at most 30 days from its issue,
whatever was asked, and each of their sign-ins extends the live ones to 30
days from then, never past what was asked. One that has ended is not revived,
and one above the role the provider now gives them is left to end. The record
keeps fingerprints of the provider and of the subject, not the name, so
another provider's person of the same name extends nothing. A credential
issued by such a credential rests on the same person. Extensions are audited
as `credential.renew`. People of the roster, API tokens and credentials
issued before this are unchanged.

What follows: a member can take a name no one holds, as an operator could
before, and the name is in the audit log with its issuer's beside it in the
credential. A name of a token or of a person of the roster is still refused.

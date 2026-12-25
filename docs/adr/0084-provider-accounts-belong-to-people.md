# 84. An account of the identity provider belongs to a person

Date: 2026-12-23. Status: proposed. Amends
[ADR 17](0017-single-sign-on.md) (who a signed-in person is, how long a
sign-in is trusted, the proof of a fresh sign-in, the address the button
starts at), [ADR 31](0031-household-people.md) and
[ADR 44](0044-people-in-settings.md) (a person has accounts).

## Context

ADR 17 takes a person's role from the provider's groups and their name from
`preferred_username`. Google sends neither: by its published metadata and
reference, read on 2026-12-23, its ID token holds `sub`, `email`,
`email_verified`, `name` and `picture`. With the defaults nobody gets a role.
With `role_claim = "email"` a listed address does sign in, and then:

- the person is named by the address, which no name of the roster can be, so
  the same human by token and by the provider is two, each with their own
  preferences, devices and things;
- the role follows the address, not the subject, and nothing reads
  `email_verified`: another account that shows the same address gets the
  same role;
- adding one person to a list changes the role mapping, and signs everybody
  out;
- every session, and every device it approved, ends after
  `reauthenticate_after_hours`, to read again groups that do not exist;
- "Sign in again" cannot succeed: it needs `auth_time`, which Google does not
  list among its claims, after a `prompt=login` it does not document.

Apart from that, the button pressed at another name of the server fails: the
cookie that ties the answer to the browser stays on the host where it was
pressed.

## Decision

**A person of the roster has accounts at the provider.** `[people.<name>]
accounts` is a list of at most 8 addresses, in the file or set from Settings,
as every other thing of a person. They are kept and compared in lower case,
the ASCII letters alone: a letter of another script never becomes one of
another person's address. One address belongs to one person.

**The provider's adapter says how its button is drawn**, where the provider
prescribes it: the name on it, its mark and its letter, served from this
server. No adapter prescribes one yet: Google's needs the files of its own
package. Until then, and for any other provider, the button has the look of
this server's.

**The first verified sign-in binds the subject, and from then on the subject
counts.** Once every check of ADR 17 has passed, who the sign-in is, is
decided in this order:

1. The subject is bound to a person, and that binding holds: the roster has
   the person, of the same generation, and still lists the address it was
   bound by. The sign-in is that person, whatever address the token shows.
2. The token's address is a person's account, the provider says that it
   verified it (`email_verified`), and no other subject is bound by it: the
   subject is bound, audited as `sso_account_bound`, and the sign-in is that
   person.
3. The address is a person's account, and is not verified or is bound to
   another subject: refused, audited, whatever the groups say.
4. Otherwise the groups decide, exactly as before.
5. Otherwise it is refused. The default is still to deny, and the first
   account that signs in is never made anything: only the roster gives a
   role.

With `userinfo = true` a claim of the userinfo answer may add an address the
token does not have, or vouch for the very address it has, never for another.
The bindings are kept in the state store, under the provider and the client
id, so another provider starts with none.

**A bound person is the person of the roster.** The session has their name
and the role the roster gives them, checked at every request by the same rule
as a device let in for a person (ADR 44): one identity by token, by invitation
and by account. A name that is also a token's is no conflict, since the
operator declared that it is the same person. A change of role is felt at the
next request in the way ADR 44 already has: it ends the person's sessions,
and the next sign-in, one press, has the new role. A session that silently
grew into an operator's would make every copy of a member's cookie worth more
than when it was stolen.

**Such a session lasts as long as the binding holds**, within the limits of
every session (ADR 12). Its origin has the shape of ADR 17, with a
fingerprint of the person and of the version of their access where the role
mapping stands. Changing the groups or adding a person ends nobody's session.
Taking the address out, removing the person, unlinking the account, or
changing the issuer or the client id ends it, with every device it approved,
at the next request. `reauthenticate_after_hours` does not apply: there are
no groups to read again. A back-channel logout of the subject still ends it.

**An operator can unlink an account.** The action `people_account_unlink`
deletes the binding and keeps the address, for when the account was replaced
at the provider: the next verified sign-in binds anew. Taking an address out
deletes its binding when the settings are applied. A program unlinks only
where `[settings] agents` names it, as for every change of a person.

**What proves that somebody is at the provider now is said for what it is.**
Granting a role that may act asks for a fresh proof (ADR 12, 17). A provider
can confirm an authentication when its metadata lists `auth_time` among
`claims_supported`, or does not list its claims. `[auth.oidc] confirm`
chooses:

- `"authentication"`, the default: as in ADR 17. A provider that cannot
  confirm one is not asked to. The pages say so, and take a token of the
  file instead, when the person holds one.
- `"session"`: the person chooses their account at the provider again
  (`prompt=select_account`), and the answer counts for five minutes when its
  subject is the session's and it came back within five minutes. Another
  subject is refused and the session stays as it was.

The second proves that this browser holds the person's session at the
provider, which a copied cookie of paapeOS does not. **It does not prove that
the person typed a password**: whoever sits at the unlocked browser of an
administrator can let a device in as one. What answers that is that the
owner has to choose it, and that the grant is listed on Devices, audited and
revocable as any other.

**An account is given only by somebody who proved who they are.** ADR 30 kept
what lets people in out of Settings, so that a stolen operator session could
not give itself a lasting way in, and ADR 12 and 44 ask for the approver's
proof before a device is let in. An address is such a way in. A change of
settings after which an account signs somebody in that could not before
(added, moved to another person, or brought back by an earlier version) is
refused when all that says who asks is a browser's cookie. So is one that gives
a higher role to somebody who signs in by themselves, by an account, by a
token of the file or by a password
([ADR 89](0089-a-name-and-a-password.md)): the next sign-in has it. It is taken from a session
opened less than five minutes before by a token typed in that browser,
by a proof at the provider, by the server's own command
([ADR 86](0086-signing-in-without-a-token.md)) or with a password that confirms who its
user is ([ADR 89](0089-a-name-and-a-password.md)), and from what is no cookie: a token, or a
program's credential within its own rules. A program is let in as an administrator
from a browser only after one of these proofs, and one that a cookie alone let in
is refused as that cookie is. The refusal leads to
`/login?why=prove`, which asks for one of them. Each opens a new session in
the place of the one there was, so a copy of the cookie of before does not
gain by it. Taking an address out, unlinking, and every other change ask for
nothing more, as before.

**`/login` is served at the host the provider comes back to.** At another
host name `GET /login` answers `302` to the same page at the host of
`redirect_url`, with `next` kept. Only that page: the API, the MCP server and
paired clients answer at every name, as before. Ports are not compared, since
cookies do not tell them apart. `localhost`, `127.0.0.1` and `[::1]`
stay: through a tunnel, a token there is the way in when the public
address is what does not work. A browser is sent there once and marked
(`moved`): behind a proxy that gives the server another name it would go in
circles.

**Somebody with one of the lists or one account can sign in, or the server
does not start.** Groups are no longer required. `paaped --check` only warns,
because accounts may be set in Settings, which it does not read; and what was
changed in Settings never keeps the server from starting.

## Threats

- **An address written into a profile that is somebody else's.** Never bound
  unless the provider says it verified it; a listed address that is not
  verified is refused even when the groups would let that person in.
- **An address that changes hands** (a mailbox given to another employee, a
  domain that expired). The subject is bound, not the address: the newcomer is
  refused, and the page says that the address is linked to another account.
  Before the first sign-in there is no subject to hold it to: whoever the
  provider then vouches for is taken. List an address its provider is the
  authority for, such as one of its own domain, and see in Settings that it
  was linked.
- **A name freed and given again.** The binding carries the generation of the
  roster, and an address the file lists for the former person is not the next
  one's, also when History goes back.
- **The last operator locks everybody out.** An operator whose account was
  signed in with, and stays listed, counts as a way in; the session of one
  whose address the same change takes out does not.
- **A copied cookie of an operator.** It could give the thief's own address to
  an operator and sign in as them after the cookie is dead. It is asked for a
  proof it does not have, also when it lets a program in to ask in its place, or
  chooses a password. What it can still do is what ADR 30 says of every
  setting: change it, audited and undone from History.
- **Addresses are personal.** They are shown in Settings and in the audit log to
  operators signed in as people; anybody else who reads the log, a program or a
  viewer, reads that somebody signed in or was refused, not with which address.
  They are never written to the server's log nor to an error page.
- **Any account of a public provider completes the sign-in there.** paapeOS is
  what refuses it, within the limits of ADR 17 on what is recorded.

## Consequences

- With Google and no group, a person signs in with one press, is the same
  person as by token, and stays signed in as long as any remembered device.
- A provider with groups behaves as before, and its sessions survive the
  upgrade. The two may be used together.
- A role taken away at the provider means nothing to a person known by an
  account: their role is the roster's, and is changed here.
- When somebody is removed at the provider, their open sessions here go on
  until a back-channel logout, or until an operator takes them out here.
- A provider that cannot confirm an authentication leaves a choice between a
  token and the weaker proof. The default is the token. An operator who has
  neither gives accounts in the file or with `paapeos people accounts`.
- The first sign-in with a real account of Google was not part of the tests:
  the fixtures follow what Google published in December 2026.

## Alternatives

- **The role by address in the lists of groups** (`role_claim = "email"`). It
  works today and stays possible; it is what the context describes.
- **Names of the roster that hold an `@`.** The name is written in every
  record and never changes, and an address does.
- **A person made by their first sign-in**, waiting for an operator. Anybody
  in the world has a Google account: it would be a public form that writes to
  the roster.
- **Any fresh `iat` as the proof of a new authentication.** A provider with an
  open session answers at once, with a new token: it proves nothing.
- **Reading the role at each request without ending the session.** Weighed
  above: the rule of ADR 44 is one rule for every way in.

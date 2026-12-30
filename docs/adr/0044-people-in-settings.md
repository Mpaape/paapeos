# 44. People, their sign-in and their devices, set from Settings

Date: 2026-12-18. Status: accepted, amended by
[ADR 49](0049-access-to-services.md),
[ADR 84](0084-provider-accounts-belong-to-people.md) (a person has accounts at
the identity provider) and [ADR 86](0086-signing-in-without-a-token.md) (approving
a device may create the person, and asks for no proof again). Amends [ADR 30](0030-settings.md) (the
overlay gains the people) and [ADR 12](0012-remembered-devices.md) (a device
may be let in for another person). Amends [ADR 40](0040-device-enrolment.md) (an
invitation may name a person).

## Context

Settings change the services, the name servers and the interface from
paapeOS itself (ADR 30). People do not: a person, their role, their sign-in
and their devices are set by editing `[[auth.tokens]]` in the file, and the
owner hands each person a token to paste. ADR 30 kept all of `[auth]` out of
the overlay on purpose, so that a stolen operator session could not give
itself a lasting way in, and so that nobody could lock the house out of its
own server.

The owner must be able to add a person, give them a role, let their phone
in, see and end their devices, link them to their own folders and inbox,
and manage the tokens of agents and other programs, all from Settings, with
no file and no token pasted, and with the same guarantees: operators only, a
dry run, an audit record, and a way back from Settings → History.

A single-use invitation for a first device was built apart (ADR 40) and
landed while this record was written; it makes an invitation for the
operator who asks, with their personal token. This record does not depend
on it, but leaves the place where an invitation for another person fits.

## Decision

**1. The people live in the settings' state, with the file as the initial
roster.** A person is a name (the identity: what the audit log, sessions,
`options.person` and `readers` say), a role (`operator`, `viewer` or
`member`) and an optional display name. The roster is read from the merged
configuration (`paapeos_core::roster::Roster::from_table`):

- every holder of an `[[auth.tokens]]` entry is a person, with the token's
  role;
- the file may also declare people with no token, as `[people.<name>]`
  (`role`, `display`);
- the overlay (ADR 30) gains `people.<name>`: a display name, a role, the
  sections the person reads (see 4), or `removed`. It is merged as
  `[people.<name>]` over the file, so the screens, `--check`, the history
  and the audit treat it as every other key.

For a name both a token and `[people]` give, `[people]` decides the role.
Removing a person here takes them out of the roster: a token of the file
with their name is refused from then on (the file is not touched, as ADR 30
wants). An added or restored roster identity receives its own generation; a
file token for the former identity cannot sign in as that generation. Renaming changes
the display name only. The name stays, because every record that names the
person keeps naming the same one; a different name is a new person.

Authentication reads the roster live: the composition root hands the
merged roster to it at start and at every save it applies. A token's
principal takes its role from the roster; a session is checked against the
roster on every request and ends, as ADR 12 already does for a token, when
its person leaves the roster or changes role.

**2. A token is never shown after it is made, and a person needs none.**
A person added here holds no token at all. They get in by a device an
operator lets in for them (see 3), and the device keeps a session of its own
(a browser) or a device credential (a program, ADR 12), both kept only as
digests. A program's credential (ADR 22) is shown once, in the answer that
issues it, and the lists show its name, kind, role, issuer and last use,
never the token nor its digest. The overlay, the history and the audit hold
names and roles only.

**3. Devices: listed, revoked and let in per person.** A person's devices
are the sessions and device credentials whose holder is that person, the
same records `/sessions` lists, ended through the same use case
(`people_end_session`). Letting a device in for a person is "invite a
device":

- There are two ways, with the same proof and the same result. The device
  shows a short code (ADR 12) that the operator admits from
  `/device?for=<name>`, or the operator makes an invitation on
  `/device/invite?for=<name>` and the person scans its QR code (ADR 40),
  which needs no code typed. Whoever opens that link first signs in as the
  person: it works once, for ten minutes.
- Either way the operator types their own token again or has just signed in
  at the provider, or uses their personal API token from the terminal.
  A program credential or a session cookie alone cannot admit anyone.
  The grant carries the person's name, roster generation and role. It
  survives the admitting operator's sign-out. The admitting operator holds
  the device and can act as the person briefly; their proof, a durable private
  notice to the person and the audit record are the safeguards. The notice
  is stored before the device can collect its grant, independently of the
  optional communications channels. The person can end the
  device from their own list, which names the admitting operator.

- a device let in for a person is that person's own: a browser or a
  program, it acts as them by their name and reads their own things
  (ADR 31) as their token would, unlike a program approved from another
  device, which acts as `<approver>/<program>` and reads none.


Letting a device in (`device.admit`, apart from the invitation's
`device.invite`) and ending one are recorded in the audit log, and are
not part of the settings' history: going back to an older version never
lets a device in again, and a device ended stays ended.

**4. What each person sees.** The role decides first (ADR 22): an operator
and a viewer read the modules; a member reads only what is shown to the
household. Among the sections that name their readers (`[[sections]]` with
`readers`, ADR 25, 31), the overlay may say which a person reads
(`people.<name>.sees`): the person is then listed in exactly those
sections' `readers.people` when merged, and in no other. A section without a
readers list is decided by its audience alone, and the screen says so
rather than offering a switch that would mean nothing.

**5. Their accounts.** Linking a person to their folders, photos or inbox
sets `options.person` (theirs alone) or adds them to `options.readers`
(shared with them) of that service, through the overlay, exactly as editing
the service would (ADR 30, 31): the same checks, and a credential still
follows its host. Removing a person also takes their name out of every
service's `person` and `readers` in the same version, so a name freed and
taken again later never inherits somebody's inbox. An account that named
nobody else leaves with them: it would otherwise belong to nobody, which its
adapter refuses. History can restore explicit account links; a link declared in the file for
a former identity needs to be linked to the current person explicitly.

**6. Every change is an action of the catalog.** `people_add`,
`people_set` (display name, role, sections), `people_remove` and
`people_link` are settings actions (ADR 30): operators only (an agent only
when `[settings] agents` names it), with a dry run, audited as
`settings.change` with each `people.<name>` key, its old and its new value,
and undone from Settings → History. `people_end_session` and `people_revoke_credential` act on authentication,
operators only, audited, and are not undone. Issuing a program's credential
stays outside the catalog (ADR 23), because its answer is a secret: Settings
links to the Programs page and the command line calls
`POST /api/v1/credentials`.

**7. Nobody locks the house out.** A save that changes the roster (any
`people.*` key, or going back to a version) is refused when, after it, no
person is an operator with a file token or a live device and no group of the identity provider makes one; and
an operator may not remove themselves, or take away their own role of
operator, unless another operator with a way in remains. This holds for undoing too: a
version from before the only operator was added cannot be restored over
them. Revoking the last operator credential stays refused as ADR 30 says.

**8. The screens.** Settings → People lists one line per person (name, role,
devices, where they come from) and the programs (name, role, last use);
opening a person shows their sections, their devices, their accounts and
the forms that change them. The shell, the web pages and the terminal draw
the same blocks; `paapeos people ...` sends the same actions.

**9. Roster visibility and name-keyed state (added by #93).** General settings
remain readable by viewers and operators under ADR 30, but the roster itself
is for operator people only: Settings → People, the `people.*` values in
`GET /api/v1/settings`, and people keys in the settings history (and the
`access.*` rules of ADR 49, which name people) are not shown
to viewer people or to program credentials of any role. State kept under a
person's name is scoped to the roster identity generation
(`paapeos_core::roster::state_key`): shell preferences, study decks, the
notification centre and subscriptions, and centre deliveries prepared for a
user. Generation 0 keeps the bare name for compatibility; a later identity
under a recycled name starts with none of the former person's scoped state.
Program-credential verification and revocation share a lifecycle lock, read
only the credential record during verification, always try every key on
revocation, and reconcile orphaned last-use/name entries when roster access
is reconciled.

## Consequences

- The owner adds, changes and removes people and their devices without the
  file and without handing out a token; the file keeps working as before
  and stays the base `--ignore-settings` starts from.
- The overlay now holds who may sign in, which ADR 30 kept out. What it can
  hold stays narrow: a name, a role, sections and links; never a token, a
  hash, a mode or a provider. It cannot add a way in by itself: a person
  added here gets in only through a device an operator lets in.
- Removing a person or changing their role ends their sessions immediately.
  Removal and role changes revoke their program credentials and grants. The
  access generation advances on every role change, including restoration,
  so an interruption after persisting settings cannot revive an old credential.
  The person keeps their identity generation through a role change. Roster generations
  prevent a reused name or a restored historical version from inheriting
  the former person's sessions or generation-scoped state (shell preferences,
  study decks, notifications and subscriptions).
- Going back to an older version may bring a removed person back to the
  roster, but not their devices: those were ended.
- People who sign in with the provider are not added to the roster: their
  role comes from the provider's groups (ADR 17), and Settings shows their
  sessions. A name of the roster belongs to its person: a sign-in with the
  provider under that name, or a program's credential issued with it, is
  refused, as for a token's name, so nobody reads another person's things
  by sharing a name (ADR 31).
- Every admission for another person requires the admitting operator's personal proof.

## Alternatives

- **A table of people apart from the settings.** It would need its own
  history, its own undo and its own checks; the overlay already has them,
  and keeping people beside the services they read keeps `person` and
  `readers` in one place.
- **Write `[[auth.tokens]]`.** Rejected as in ADR 30: paapeOS never writes
  the file, and a token pasted from a screen is the habit this removes.
- **Rename a person by changing their name.** Every audit record, session,
  deck and link would have to follow, and a name freed would be taken by the
  next person with it.
- **Let the catalog action grant operator to a device.** A copy of an
  operator's cookie would then make a lasting operator device, which ADR 12
  forbids.
- **Make the roster's operator rule count credentials of programs.** A
  program is not a person, and the people screen must never end with nobody
  who can sign in to fix it.

## Defaults chosen without asking

These were chosen as the recommended default while building this record:
renaming changes the display name only; removing a person also unlinks
their accounts; devices and programs are not part of the settings' history;
admission for every role requires the operator's proof; people of the provider are not copied into the roster; a token of
the file named after a removed person is refused, not deleted.

## Amendment, 2026-12-30: a name in the file is told, and given when asked

The rule stands: a name in the file gives nothing to somebody made in Settings.
But nobody was told, and one case kept the server from starting: a source of
files whose `writers` named somebody taken out of its `readers`.

- Every right by name leaves together: `person`, `readers`, `writers` and
  `agents` of a service. A grant of `none` stays, for whoever has the name:
  it is no right, and without it a new person would get what all users get.
- What the file gives by name and is not theirs is said at every start, by
  `paaped --check` and in Settings (People, the person's page, the service's).
  The action `people_from_file` writes it in the settings, exactly, for one
  entry or for all of a person's. Nothing is given without it.
- It is said for as long as the file says it, also after the person was
  unlinked in Settings: the two disagree, and the file is where that ends.
- It is not given over what Settings decided: a service that is another
  account there, or somebody else's, stays as it is.
- A name is freed by a removal, by the file, or by going back to the file's
  value. Each time it leaves the services saved in Settings too, those that are
  disabled or do not fit the file included, and so does going back to a version
  in which another person had it.
- A service that named nobody else leaves with them. An application the file
  opens by it (`[forward_auth]`, `[openid_provider]`) is then closed by an empty
  rule, unless it has a rule, and the server starts.
- A token or an account the file gives to such a name is not offered: that is
  a way to sign in, which is given on the person's page, with its proof.

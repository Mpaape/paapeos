# 43. People, their sign-in and their devices, set from Settings

Date: 2026-12-18. Status: proposed. Amends [ADR 30](0030-settings.md) (the
overlay gains the people) and [ADR 12](0012-remembered-devices.md) (a device
may be let in for another person).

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
wants, and the token works again if the change is undone). Renaming changes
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

- *today*, the new device shows a short code (ADR 12); an operator enters it
  with the person chosen (`people_invite_device`, or `/device?for=<name>`).
  The grant is for the person, with the person's role, and its origin is the
  person's place in the roster (`person:<name>`), not the operator's
  credential: the device lasts as long as the person is in the roster with
  that role, not as long as the operator's session. The rule of ADR 12 that
  a cookie alone grants no role that may act holds: the catalog action lets
  a device in for a member or a viewer, and a device of an operator is let in
  from `/device`, where the operator types their token again or has just
  signed in with the provider.
- a device let in for a person is that person's own: a browser or a
  program, it acts as them by their name and reads their own things
  (ADR 31) as their token would, unlike a program approved from another
  device, which acts as `<approver>/<program>` and reads none.
- *next*, the same place ("invite a device", `people_invite_device`)
  makes a single-use invitation (ADR 40) for the person instead of taking a
  code; the person, the role and the origin stay as here, so the screens, the
  command line and the roster need no change. It waits until the invitation
  itself is hardened, and is not part of this record's first change.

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
adapter refuses. Going back in the history brings it back.

**6. Every change is an action of the catalog.** `people_add`,
`people_set` (display name, role, sections), `people_remove` and
`people_link` are settings actions (ADR 30): operators only (an agent only
when `[settings] agents` names it), with a dry run, audited as
`settings.change` with each `people.<name>` key, its old and its new value,
and undone from Settings → History. `people_invite_device`,
`people_end_session` and `people_revoke_credential` act on authentication,
operators only, audited, and are not undone. Issuing a program's credential
stays outside the catalog (ADR 23), because its answer is a secret: Settings
links to the Programs page and the command line calls
`POST /api/v1/credentials`.

**7. Nobody locks the house out.** A save that changes the roster (any
`people.*` key, or going back to a version) is refused when, after it, no
person is an operator and no group of the identity provider makes one; and
an operator may not remove themselves, or take away their own role of
operator, unless another operator remains. This holds for undoing too: a
version from before the only operator was added cannot be restored over
them. Revoking the last operator credential stays refused as ADR 30 says.

**8. The screens.** Settings → People lists one line per person (name, role,
devices, where they come from) and the programs (name, role, last use);
opening a person shows their sections, their devices, their accounts and
the forms that change them. The shell, the web pages and the terminal draw
the same blocks; `paapeos people ...` sends the same actions.

## Consequences

- The owner adds, changes and removes people and their devices without the
  file and without handing out a token; the file keeps working as before
  and stays the base `--ignore-settings` starts from.
- The overlay now holds who may sign in, which ADR 30 kept out. What it can
  hold stays narrow: a name, a role, sections and links; never a token, a
  hash, a mode or a provider. It cannot add a way in by itself: a person
  added here gets in only through a device an operator lets in.
- Removing a person ends their sessions at their next request, and their
  file token is refused until the change is undone or the token leaves the
  file.
- Going back to an older version may bring a removed person back to the
  roster, but not their devices: those were ended.
- People who sign in with the provider are not added to the roster: their
  role comes from the provider's groups (ADR 17), and Settings shows their
  sessions. A name of the roster belongs to its person: a sign-in with the
  provider under that name, or a program's credential issued with it, is
  refused, as for a token's name, so nobody reads another person's things
  by sharing a name (ADR 31).
- A device let in by code for an operator still needs the operator's token
  typed again; until the invitation of ADR 40 is offered for a person, the
  command line lets in devices of members and viewers only.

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
the catalog's invitation lets in members and viewers, `/device?for=` lets in
operators; people of the provider are not copied into the roster; a token of
the file named after a removed person is refused, not deleted.

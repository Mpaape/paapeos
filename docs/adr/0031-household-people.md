# 31. The household reaches its own things: whose data a section shows

Date: 2026-12-17. Status: proposed, amended by
[ADR 49](0049-access-to-services.md),
[ADR 52](0052-what-a-program-of-ones-own-reads.md) and
[ADR 84](0084-provider-accounts-belong-to-people.md).

## Context

ADR 22 gave the household a role, `member`, that sees only what is shown to
members, and ADR 25, 26 and 29 brought sections that hold a person's own
things: their messages, their photos, their study decks. A member still saw
almost nothing: the routes of those sections were closed to members, and
the use cases read a person's things only for a viewer or an operator.

Three questions had no written answer:

- **Whose data a section shows.** Some sections hold what belongs to one
  person; others hold what the household shares (the house, the games).
- **How a paapeOS person maps to an account in the product behind it.** A
  Matrix inbox or an Immich library is an account of the product, with its
  own user names and e-mail addresses, which may look like the names people
  sign in to paapeOS with.
- **What a program may read.** A person's token used by an agent, a program
  approved from a device, a credential issued for an agent: until now
  whether a program read someone's messages depended on whether its name
  happened to equal that person's.

## Decision

1. **Two kinds of household section.**
   - *A person's own things*: `messages`, `photos` and `study`
     (`paapeos_core::people::Own`). Each shows only the things of the person
     the caller reads for, whatever the caller's role: a member reads their
     own as much as an operator, and an operator reads nobody else's.
   - *Shared by the household*: `home` and `games`. A viewer and an operator
     see them as before. A member sees one only when the owner declared its
     section (`[[sections]]` with id `home` or `games`) with an audience and
     readers that admit them (ADR 22, 25); readers named there narrow the
     viewers too. Undeclared, it is no section to a member: `404` on its
     routes, nothing in the navigation.
   - Finance and health stay as ADR 25 left them: with the readers their
     section names, nobody by default.

2. **The use case decides, from an `Asker`.** Every front end (pages,
   API, MCP, the shell, the command line through the API) passes
   `paapeos_core::people::Asker`: who asks, what kind of caller (a person or
   a kind of program) and what a program's credential was granted.
   `Asker::owner(what)` answers whose `what` the caller reads, and the use
   cases of messages, photos, study, the home, the games and the action
   catalog ask it; no front end decides. A screen is built for the asker of
   its `Texts`; one built for nobody (`people::NOBODY`) shows nobody's
   things.

3. **The mapping from a person to an account is declared by the operator,
   per account.** A `[[services]]` entry of an inbox or a photo library
   names its person in `options.person`: the name that person signs in to
   paapeOS with (a token's or a credential's name, or the name single
   sign-on gives them, ADR 17, which binds it to one subject). Nothing is
   ever matched by a name, a user id or an e-mail address the product
   knows: `@ana:example.org` and `ana@example.org` mean nothing to paapeOS.
   A person may have several accounts; an account belongs to one person.
   Study needs no mapping: decks are kept by paapeOS under the person's
   name.

4. **Without a mapping, the section says so, and nothing else.** A person
   with no inbox or library linked reads "not set up for you yet"; only an
   operator is shown what to add to the configuration. It never falls back
   to an account of somebody else, nor to the installation's.

5. **Programs read no one's own things unless granted them explicitly.**
   A credential issued for a program (ADR 22) carries `reads`, a list of
   `messages`, `photos` and `study`, empty by default. Only a person signed
   in as themselves may grant it, and only their own things: the grant
   reads for the credential's issuer, never for a name in the request. A
   program issuing a credential cannot pass a grant on, and a machine's
   credential reads nobody's things. A program approved from another
   device (`ana/phone`) reads none: a grant at approval is future work.
   The issue is audited with what it reads (`reading ana's messages`).
   `Capability::grantable` keeps excluding personal capabilities: an
   installed app is never granted them.

6. **Members act on what is theirs.** The routes of messages, study and
   photos, the home and the games, and the catalog's action routes
   (`POST /api/v1/actions/{id}`, `GET /api/v1/operations/{id}`,
   `POST /actions/command`) are opened to members, each cut by its use case.
   Acting on the house stays an operator's, except that `[home] people`
   names people who may switch what `[home] allow` allows and that does not
   open or guard the house; a lock, an alarm and a door stay an operator's
   with a confirmation (ADR 26).

7. **MCP is unchanged for members**: it lists and calls only `sections` for
   them (ADR 22), and for their programs also the reads they granted
   ([ADR 52](0052-what-a-program-of-ones-own-reads.md)). An agent reaches a person's things through its own
   credential and that person's grant, never through a member's token used
   by a program.

## Consequences

- A member opens their own messages, photos and decks, and the house and
  the games when the owner shows them, on every front end at once.
- Whether a program reads someone's messages is no longer an accident of
  names: an existing credential reads nobody's things until it is issued
  again with a grant. A program that relied on sharing its person's name
  (a credential issued before single sign-on bound that name) stops
  reading that person's inbox; that is the point.
- A person's own token handed to a program gives the program everything
  the person is. The documentation says to issue the program a credential
  instead.
- A credential's grant reads for whoever issued it. A member issues
  credentials for programs of their own, and so gives an agent their messages
  ([ADR 52](0052-what-a-program-of-ones-own-reads.md)).
- Declaring `home` or `games` for members is a deliberate step, as every
  audience is (ADR 22).

## Alternatives

- **Match accounts by name or e-mail** (`ana` signs in, the inbox whose
  Matrix user is `@ana:…` is hers). Rejected: a product's user names are not
  paapeOS's, a name freed and taken again would hand one person's inbox to
  another, and the owner could not see in one place who reads what.
- **A per-person table** (`[people.ana] messages = "ana-matrix"`). The same
  information as `options.person`, written twice: the account's secret and
  its person would sit in two places that can disagree. Kept as the
  service's option, where its credential already is.
- **Programs read as their person by default.** Rejected: an agent is not
  the person, and a person's own things reach a program only when that
  person said so.
- **Decide in the front ends** (filter what a page or the shell shows).
  Rejected: what the API answers is what leaks (ADR 22).

## Defaults chosen without asking

These were chosen as the recommended default while building this record:
a credential reads none of its issuer's own things unless `reads` says so;
only a person signed in as themselves grants; a device-approved program
reads none; `[home] people` is empty, and never reaches what opens the
house; an undeclared `home` or `games` section is not shown to members;
MCP stays closed to members but for `sections`.

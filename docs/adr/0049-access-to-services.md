# 49. Who reaches each service, app and link

Date: 2026-12-22. Status: proposed. Amends
[ADR 22](0022-credentials-and-audience.md) (a rule may replace the role for one
resource), [ADR 25](0025-personal-modules.md) and
[ADR 31](0031-household-people.md) (a section's readers and an account's person
decide together with the rule of the service behind them) and
[ADR 44](0044-people-in-settings.md) (removing a person also takes them out of
the rules). Amended by [ADR 85](0085-forward-authentication.md): a rule also
closes the address of an application whose reverse proxy asks paapeOS.

## Context

A household shares a server, and not everything on it
([#111](https://github.com/Mpaape/paapeos/issues/111)). Each person already
has an account, sessions, devices, preferences and, through ADR 31, their own
inbox, photos, folders and study decks. What is missing is a decision about
one service, one installed app or one link: a viewer sees them all, a member
none.

Services, apps and links are shown and operated from many places: the shell,
the pages, the JSON API, search, MCP, the context for agents, the event log,
notifications, the topology and the actions. A rule kept in each of them
would be forgotten in one.

## Decision

1. **One pure decision, in the core.** `paapeos_core::access::AccessPolicy`
   answers what a subject is granted of a resource. It does no I/O and knows
   no front end and no product. A resource is a service (by id), an installed
   app (by id) or a link of `[[apps]]` (by the slug of its name).

2. **Four levels, each including the ones before it**: `discover` (know it is
   there), `open` (have its address), `read` (what it holds, in paapeOS) and
   `operate` (its actions). A grant on a service may name the only
   capabilities it covers: this is how a credential the household shares gives
   one person the library and not the downloads.

3. **Rules are written under `[access]`**, one per resource, each with
   `people` (a grant per name), `household` (a grant to everyone signed in as
   a person) and `agents`. Private is a rule that names one person, shared is
   one that names several, household-wide is one with `household`. A person's
   own grant wins over the household's, also when it is less; `none` takes one
   person out without touching the others.

4. **No rule: the role decides, as before.** A viewer reads, an operator
   operates, a member sees nothing, and an installed app keeps the audience of
   its manifest and its section. An existing configuration does not change.

5. **A rule replaces the role for its resource, an operator's included.** An
   operator whom the rule does not name does not see that service's data. They
   administer the house, so Settings still names the service to them and they
   may grant it to themselves; that is a change of settings, audited like any
   other. An empty rule grants nobody anything. Somebody who signs in with the
   identity provider and is not in the roster gets, of a resource with a rule,
   only what the rule names for them or for the household.

6. **Programs act for a person.** A client a person uses (a television or a
   telephone approved from their account, such as `ana/tv`) has that person's
   level. An agent or an app has its owner's level only where the rule says
   `agents = true`. The role a program was let in with is a ceiling: a viewer
   reads and never acts, because that is what its approval said. A program with
   nobody behind it, a machine, and a reader who did not sign in get nothing of
   a resource that has a rule.

7. **A rule never widens what is one person's.** Whose inbox, photos or
   folders a service holds is still said by `options.person` and
   `options.readers` (ADR 31), and who reads a sensitive section by its
   readers (ADR 25). Both must admit.

8. **A name freed takes its grants with it.** Removing a person in Settings,
   or adding someone new under the same name, takes the name out of every rule
   of the file, as ADR 44 does for links to accounts.

9. **A service added in Settings starts private** to the person who added it:
   the same change writes its rule. A new integration is therefore never seen
   by others before somebody grants it. A program that adds one must name the
   person it is for, or it is refused. Removing the service removes the rule
   made here.

   Rules are changed in Settings, on the command line and by the action
   `access_set`, as every other setting: tried first, audited, undone from
   History, laid whole over the file's rule. The first change of something that
   has no rule starts from what each person's role gives them at that moment,
   so granting it to one person does not take it from the others. Agents, and
   people of the identity provider who are not in the roster, are not written
   into it: they have to be let in.

10. **What somebody is not granted does not exist for them**: the answer is
    the one given for an id that was never there. It comes from a view of the
    service cut to the caller, chosen once when the caller is known, not from a
    filter in each place. Callers granted the same share one view.

11. **The product's own address is not paapeOS's.** paapeOS does not proxy a
    product. It shows or hides a link; whoever knows the address reaches the
    product, which decides by itself who gets in. The documentation and the
    screens say so. A link is called protected only when paapeOS sees every
    route of its host asking this server's forward authentication, and its own
    address not answering beside them
    ([ADR 85](0085-forward-authentication.md#what-is-seen)).

12. **Events are checked when they are told, not cut by the view.** The event
    log, its streams, the notification centre and the relay into messages live
    as long as the server, so they hold the rules in force and ask them for
    each event and reader. A subscriber is looked up in the roster; one who is
    not there is told, of what has a rule, only what it grants their name. An
    audited action names its target in free text: whoever has anything hidden
    is told only of their own, in the audit log too, but for the operator who
    administers it. An event about an app that is not installed any more, and
    that no rule names, is told only to who is known to be an operator: nobody
    keeps whom the app was for, so who followed it is not told that it was
    removed.

This record is carried out in steps, meant for one release. Services, installed
apps and links are enforced on every page, route, MCP tool and action, and in
events, notifications and the audit log. Whom a rule names, it lets act or
keeps from acting, whatever their role: see
[below](#what-operate-means-for-whom-the-role-does-not-act). Asking for titles
is given the same way, by `operate` on the request service, and asking for a
subtitle by `operate` on the subtitle manager. A member reaches the services,
the apps, the media catalogue and the requests through their view, on those
routes, the shell and their television, and finds there nothing that no rule
grants. What a rule cannot cut is in the
[security model](../explanation/security.md).

## What operate means for whom the role does not act

An action is about one service, one installed app, or neither. The question is
asked in one place (`Service::may_act_on`), by the use case that carries the
action out, by a dry run and by the screen that offers its button:

- **a rule that names the service for the caller decides**: `operate` lets them
  act, less refuses them, whatever their role;
- **with no rule that names it, the role decides**, as before;
- a service hidden from them is one that is not there.

| Action | About | Capability the grant must cover |
|---|---|---|
| `restart_workload` | its `source` | `cluster` |
| `network_act` | its `source` | `dns_filter`, or `access` to enrol or take out a device |
| `home_act` | the home | `home` |
| `exposure_declare`, `exposure_apply` | the service | none in particular: a grant limited to some capabilities (`only`) does not give it. Applying also takes `operate` on what publishes the service, since it writes there |
| `studio_image_generate` | the generator of the workflow | `images` |
| `updates_apply`, `_postpone`, `_skip`, `_pin`, `_auto`, `_restore` | the service that runs the image | `cluster` |
| `media_watch` | its `source` | `media` |
| `gaming_wake`, `gaming_wake_cancel` | the computer | `gaming-computers` |
| `games_send` | the television, by a rule of `[access.televisions]`; whoever it is signed in as always may ([ADR 50](0050-playing-games.md)) | none |
| an installed app's own actions | the app | an app has none; the rule replaces the audience of the app and of the action |

Every other action is about no single service and keeps its role: people,
settings and rules, credentials, the pool, communications, the speed test,
updates as a whole, and a person's own things. Renewing a certificate
(`certificates_renew`) names a service and keeps the role all the same, since
public authorities limit how many they issue; a rule may still take it from an
operator. So do the actions on a video converter (`consoles_select`,
`consoles_set`, `consoles_restore`), which
[ADR 61](0061-consoles-through-a-converter.md) leaves to operators.
Installing, updating, removing and switching off an app keep the role
too, also through updates: that is administering the server, not using the app. `actions/resource.rs` holds this table, and a
test fails for an action it does not decide.

What `operate` does not give:

- **The house keeps its own boundary.** `operate` on the home counts as being
  named in `[home] people` (ADR 31), and no more: signed in as oneself, on what
  `[home] allow` names, where the home section is shown to them. What opens or
  guards the house stays with operators.
- **What an action asks besides stays asked**: a confirmation, the scopes of
  `[actions]`, `[network] remote_access`, `[updates] apply`, the limit of
  actions, the audit log.
- **Nothing else opens**: no screen, no setting, no secret, no log of a
  workload or of a DNS filter, and no other capability of the same service.
- **The ceiling of a program stays**: one let in as a viewer only reads, and an
  agent has what its person has only where the rule says `agents = true`.

The lists describe the server, not the caller. `GET /api/v1/actions` stays for
viewers and above, whole, each action with the role it needs when no rule
speaks; it is not opened to members, whose screens carry the buttons of what
they may do, and who may already call `POST /api/v1/actions/{id}`. MCP's
`tools/list` was never cut to what each role may run, and is not cut by rule
either; a member's program is offered, there, only the tools opened to members.

### What a rule keeps from settings, the audit log and a film

**Hidden is not there for a change of settings either.** An operator
administers the server in person, or with a client they use, also what they do
not see. A program that `[settings] agents` lets change settings does not: a
service, installed app or link hidden from it cannot be changed, disabled,
removed, linked to a person or given a rule by it, and the answer is the one
for an id nothing has, in the same words and after the same reading. Two things
follow from that. An id is one name for the whole server, so adding a whole new
service or app under a taken one is refused, and tells that it is taken. And
going back to an older version leaves what is hidden from the program as it is
now, and does not bring back a service that is gone and had a rule.

**A service that is gone is not named.** Its rule may have gone with it, and
nobody keeps that it was private. For whoever does not administer the server
it is as with a rule: the history of the settings and their list leave its key
out, and the audit log says only the family of the key (`services`). Who adds
or takes out a service still reads its key in the answer to that change.

**The text of a rule is for operators who are people.** A rule names people and
what is private to them. As with the roster (ADR 44), only an operator signed in
as a person reads a change of `access.*` or `people.*`, in the audit log and in
the answer of the action, tried or made. Anybody else, their own client and
agents included, reads that a setting changed, the family of its key (`access`,
`people`), who changed it and when: neither its text nor the reason given. The
filters of the log find nothing more than its reader is told.

**A saved setting ends only the films it concerns.** A film that is playing is
handed to the service with the new settings when all of this is as it was: the
`[[services]]` entry of its source, whole; the person, still in the roster with
the same generation and role; what they see of that source, with every rule that
names the source or the person. Anything else ends it at once, and so does what
cannot be told, such as a person who is in no roster. A film that ended does not
start again when the setting is put back.

## Consequences

- One function to read and to test for "who may". Changing what an operator
  sees of a private service is a change in one place.
- A rule that names a service or link the configuration does not have is a
  warning, not an error: the service may be disabled for a while and must find
  its rule again. An error would also make a service named in the file
  impossible to remove from Settings.
- A rule for an installed app that does not exist gives no warning: installed
  apps are kept in the state, not in the configuration.
- A link's rule is tied to its name. Renaming the link leaves its rule behind,
  and the warning says so.
- A member may be granted `operate` on one service without becoming an
  operator of the house.
- A rule replaces the role of a person, not that of a program. A viewer who
  was granted `operate` on a service acts on it when signed in themselves; a
  device or an agent let in as a viewer only reads it. For a program that
  acts, let it in with a role that may, or make the person a member: a
  member's devices have what the member has.
- Each view keeps what it read for itself for a few seconds, so services are
  asked once for each different set of grants. Their health is asked once for
  all.
- A service that stands in front of others (a cluster, a proxy, a monitor) may
  still name a hidden one in what it says. Hiding that means a rule for it too.

## Alternatives

- **A policy engine** (Cedar, Casbin). Both have suitable licences, and both
  bring a second language for what is a table of names and four levels.
- **Rules under each person** (`[people.ana] services = [...]`). The question
  that must never be answered wrongly is "who reaches this service", and it
  would be spread over every person. A new private service would also need an
  entry for everybody.
- **Groups.** A household has few people. `household` covers the common case,
  and groups can be added later without changing what a rule means.
- **Only ever narrowing the role.** A member could then be granted nothing,
  and would have to be made a viewer of the whole lab to open one app.
- **Operators see everything.** Simpler, but then nothing on the server is
  private in a house where the operator is one of the family.

# 22. Credentials of programs, and who sees what

Date: 2026-12-17. Status: proposed, amended by
[ADR 49](0049-access-to-services.md) and
[ADR 52](0052-what-a-program-of-ones-own-reads.md).

## Context

Two gaps showed once paapeOS had programs and a household using it.

**Programs.** A program's token lived in the configuration file
(`[[auth.tokens]]`): giving an agent its own token meant editing the file
and restarting the server, and taking it away meant the same. A program
approved from another device (RFC 8628 device sign-in) acted *as the
person who approved it*, so two agents approved by one person were the
same actor in the audit log: nobody could tell which one restarted a
workload. The log also did not say through which front end a request came,
nor why.

**Audience.** Every signed-in person was at least a viewer, and a viewer
reads the whole lab: the inventory (addresses, hardware), the context for
agents, the audit log. A household member who should only see the
family's apps had no role to hold, and the apps had no way to say who they
are for.

## Decision

**Credentials in the internal database.** An operator issues a credential
for a program through `POST /api/v1/credentials`, the Programs page
(`/credentials`), `paapeos agents new <name>` or the MCP tool
`credential_create`. It has a name of its own (the actor in the audit
log), a kind (`agent`, `client`, `machine`, `app`; a person is never
issued one), a role, an owner (who issued it) and an optional expiry. Its
token, `paapeos_cred_<id>_<secret>`, is shown once; the server keeps only
the SHA-256 of the secret, in the state store under `credentials/<id>`,
and checks it at every request, so a revoked credential is refused at the
program's next request without a restart. Issuing and revoking are
audited, `requested` before anything changes, then the result.

- **A role is never raised.** The role asked for is at most the issuer's,
  and only a role a person may hold (`member`, `viewer`, `operator`); only
  an operator issues, or a person for programs of their own
  ([ADR 52](0052-what-a-program-of-ones-own-reads.md)). A credential issued
  to an operator program may issue others, never above itself.
- **One name, one holder.** A name already held by a token of the
  configuration or another credential is refused; names cannot contain
  `/` nor start with `sso-`, so a credential is never mistaken for a
  person signed in with the identity provider nor for a program approved
  from a device.
- **The configuration's tokens are unchanged.** They remain the seed an
  owner boots with.
- **Device approval names the program.** A program approved from another
  device acts as `<approver>/<name>`: the approver types the name on the
  approval form, or the server makes up `<approver>/program-<8 hex>`. It
  lives as long as its approver's token, counts against its approver's
  sessions, and the approver sees and revokes it, as before.
- **Callers have a kind.** `GET /api/v1/whoami` says `kind`: `person`,
  `client` (a device-approved program), the kind of an issued credential,
  or `machine` for a machine of the pool.

**Audit events carry more.** An event has an `id`, given by the log as it
writes it (the row's number; larger for a later event), `via` (`web`,
`api`, `cli`, `mcp`, `app`: the front end the request came through) and an
optional `reason`. The web layer runs each request inside an audit context
(`paapeos_app::audit::within`); the audit log, wrapped once by the
composition root (`paapeos_app::audit::stamped`), adds the context to
every event written during the request, so no use case passes them along.
The reason comes from `X-Paapeos-Reason` or an MCP tool's `reason`
argument; it is the caller's own words, **untrusted**: cleaned of control
and invisible characters, cut to 200 characters, and shown as a quotation.
`X-Paapeos-Client: cli` is a label the command line sends, never a
permission. `GET /api/v1/audit` filters by `actor`, `action`, `target`
(contained), `since` and `outcome`, over the newest 10000 events.

**A member role, and audiences.** `member` ranks below `viewer`: a person
who sees only what is shown to members. An **audience** (`member`,
`viewer`, `operator`) says the lowest role a thing is shown to:

- a built-in module's screen: `viewer`, always;
- a section: `audience` in `[[sections]]`, `viewer` when absent;
- an app: `app.audience` in its manifest, `viewer` when absent;
- an app's action: `audience` in `[[actions]]`, `operator` when absent
  (`member` for one with `role = "member"`).

An audience only narrows: it never lets a member read the lab, nor carry out
an action whose role is not theirs. Who is not in a section's audience
sees none of its apps. The use cases enforce it: the apps use case hides a
section, its apps, their widgets and their search results from who is not
in the audience (an app that may not be shown is never asked to search),
and refuses its actions; `Service::shows` guards a module's screen; the
section catalog gives each caller only their sections, for
`/api/v1/sections`, the navigation and MCP. The front ends only draw what
the use cases answer.

**A member acts only through an action made for members** (amended
2026-12-23). An app may declare an action with `role = "member"`
([ADR 13](0013-app-manifest.md)). It is carried out for a member or a viewer
when an operator granted it to the app, the audiences of the app, its section
and the action admit them, and they are a person. A program acts there for a
person only with that person's grant to open their apps
([ADR 52](0052-what-a-program-of-ones-own-reads.md)); its role alone, given to
read, starts nothing. A rule of access that names the app still decides alone
([ADR 49](0049-access-to-services.md)). One function
(`paapeos_app::apps::Apps::may_run`) answers this for a button that is drawn
and for an action that runs. An action about the caller's own data leaves an
audit entry without what it was, which only operators and the caller read, and
no event.

**Members reach few routes, on purpose.** Each route of the catalog says
whether members may call it (`"members": true` in `/api/v1/routes`). Every
other route answers a member `403`, whatever its access rule, so a route
added later is closed to members until someone opens it and cuts its use
case to the audience. A test walks the whole catalog as a member and pins
the list. A member gets `403` from `/api/v1/inventory`, `/context.md` and
`/api/v1/audit`. MCP lists and calls for a member only the tools shown to
members (`sections`).

**Single sign-on.** `[auth.oidc] member_groups` maps provider groups to
`member`, below `operator_groups` and `viewer_groups`. Without it the
policy fingerprint is what it was, so upgrading signs nobody out.

## Consequences

- An owner gives an agent its own identity in seconds and takes it away at
  once; the audit log tells programs apart, says where a request came from
  and why, and can be searched.
- Every request that carries an issued credential reads the state store
  once more. The store is local (redb), and a lookup by key is cheap; a
  revoked credential is never cached.
- A program approved from a device has a new name: scripts that compared
  `whoami`'s name with the approver's must expect `<approver>/<name>`.
- A household can sign in without reading the lab. What members see grows
  only by declaring it: a section or an app with `audience = "member"`.
  Built-in modules stay with viewers; a member landing on `/` is refused
  until the visual shell gives members a home.
- Opening a route to members is a deliberate change in two places (the
  catalog and the test's list), reviewed as such.
- The reason is free text from callers: front ends must keep it marked as
  untrusted, as they do with what apps write.

## Alternatives

- **Keep programs in the configuration file**, reloaded on change: still
  an edit for each program, a secret on disk in plain sight of whoever
  reads the file, and no record of who issued it.
- **Issue credentials as device sessions** (the RFC 8628 flow with a name):
  kept for programs that can show a code, but a program that cannot (a
  cron job, a CI runner) needs a credential an operator hands to it.
- **Pass `via` and `reason` through every use case** as arguments: dozens
  of signatures changed, and any one forgotten records nothing. A context
  for the request's task records them everywhere at once; work spawned on
  another task carries none, which is right for what the server does on
  its own.
- **Hide routes from members in the front end only**: what the API answers
  is what leaks. The guard and the use cases both refuse, and the test
  walks the API.
- **Make audience widen as well as narrow** (an action a member may carry
  out): still refused. When apps needed members to act, the action's role
  says so and the operator grants it; the audience only narrows it.

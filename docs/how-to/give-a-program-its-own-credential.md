# Give a program its own credential

An agent, a script on a machine or a client app should not share your
token: give it a credential of its own. It then has a name of its own in
the audit log, a role no higher than yours, and you take it away at once,
without editing the configuration or restarting ([ADR 22](../adr/0022-credentials-and-audience.md)).

You need to be signed in as yourself (your token or your session), and
`[state] path` set so the credential survives a restart. An operator manages
every credential. Anyone else, a member included, manages those of their own
programs: at most eight, for an `agent` or a `client`, with a role no higher
than their own ([ADR 52](../adr/0052-what-a-program-of-ones-own-reads.md)).
The commands below then take your own token in `PAAPEOS_TOKEN`, with
`--role member` for a member.

A credential of somebody known only through single sign-on, not a person of
the house, lasts at most 30 days, whatever was asked, and each new sign-in
extends it: the server cannot see when the identity provider lets that person
go.

## From the command line

```sh
paapeos agents new hermes --kind agent --role viewer --expires-in-days 90 \
  --reason "reads the lab for the morning report"
```

On the page **Programs**, a credential that may act (`operator`) asks you to
confirm that it is you: with your password, the token you signed in with, typed
again, or a fresh sign-in at the identity provider. A copied cookie must not
become a credential that outlives it.

The last line printed is the token, shown this once: give it to the
program (as `Authorization: Bearer`, or `PAAPEOS_TOKEN` for `paapeos`).
The server keeps only its digest.

```sh
PAAPEOS_TOKEN=paapeos_cred_… paapeos whoami   # hermes · viewer · agent
paapeos agents list                          # id, name, kind, owner, end
paapeos audit --actor hermes                 # what it did
paapeos agents revoke <id> --reason "rotated"
```

After `revoke`, the program's next request gets `401`.

## Let it read your own messages, photos or decks

A program reads no one's messages, photos, study decks or files, yours included,
unless its credential was granted them ([ADR 31](../adr/0031-household-people.md)).
Grant only what it needs, signed in as yourself:

```sh
paapeos agents new study-coach --kind agent --reads study \
  --reason "quizzes me from my decks"
```

The kinds are `messages`, `photos`, `study`, `files` and `apps`, your screens
of installed apps and their buttons. It then reads your decks, and only yours: the grant is for whoever issued
it, never for a name in the request. Two of them are more than reading: with
`messages` the program can also reply as you and mark your messages read, and
with `study` it can also add, answer and remove your decks and cards. A program cannot pass a grant on, and
a machine's credential is never granted one. Do not hand a program your
own token instead: it would then be you, for everything.

## From the web interface

Open **Programs** (`/credentials`, next to **Devices** in the navigation),
fill in the form, tick what of your own things the program reads, if any, and
copy the token from the page that follows; it is not shown again. The same
page revokes.

## From the API or an agent

`POST /api/v1/credentials` with `{"name": "hermes", "kind": "agent"}`, or,
for an operator, the MCP tool `credential_create`; see the [API reference](../reference/api.md#credentials-of-programs).
Send `X-Paapeos-Reason` to say why: it is written in the audit log, marked
as the caller's own words.

## A program on another device

A program that can show a code (`paapeos login` on a headless machine)
signs in from another device instead ([sign in on a new device](sign-in-on-a-new-device.md)).
On the approval page, type its name: it acts as `<you>/<name>`, so two
programs you approve are two actors in the log.

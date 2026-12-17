# Give a program its own credential

An agent, a script on a machine or a client app should not share your
token: give it a credential of its own. It then has a name of its own in
the audit log, a role no higher than yours, and you take it away at once,
without editing the configuration or restarting ([ADR 22](../adr/0022-credentials-and-audience.md)).

You need an operator's token or session, and `[state] path` set so the
credential survives a restart.

## From the command line

```sh
paapeos agents new hermes --kind agent --role viewer --expires-in-days 90 \
  --reason "reads the lab for the morning report"
```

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

## From the web interface

Open **Programs** (`/credentials`), fill in the form and copy the token from
the page that follows; it is not shown again. The same page revokes.

## From the API or an agent

`POST /api/v1/credentials` with `{"name": "hermes", "kind": "agent"}`, or
the MCP tool `credential_create`; see the [API reference](../reference/api.md#credentials-of-programs).
Send `X-Paapeos-Reason` to say why: it is written in the audit log, marked
as the caller's own words.

## A program on another device

A program that can show a code (`paapeos login` on a headless machine)
signs in from another device instead ([sign in on a new device](sign-in-on-a-new-device.md)).
On the approval page, type its name: it acts as `<you>/<name>`, so two
programs you approve are two actors in the log.

# How to connect an agent over MCP

Give an AI agent (Claude Code, an IDE assistant, any client of the Model
Context Protocol) read access to the homelab, and optionally its actions.

1. **Create a token for the agent.** In token mode every client needs one;
   in open mode reading needs none, but a token still names the agent in the
   audit log and is the only way to act:

   ```sh
   paaped token new --name coding-agent --role viewer     # reads only
   ```

   Use `--role operator` only if the agent may act. An operator's token is
   not only for restarting workloads: it runs every action of the
   [catalog](../reference/api.md#action-catalog) the server offers (the
   pool's, the apps', people and settings, the smart home, updates, asking for
   a film), each checked by its own rules and audited, and it reads workload
   logs. Restarts stay inside the scopes of `[actions.allowed_scopes]`. See
   [token sign-in](enable-token-login.md).

2. **Give the client the endpoint.** paapeOS speaks MCP over plain HTTP at
   `/mcp` (one JSON-RPC message per request, no event stream, no session).
   For Claude Code:

   ```sh
   claude mcp add --transport http paapeos https://paapeos.homelab.example/mcp \
     --header "Authorization: Bearer $PAAPEOS_TOKEN"
   ```

   Other clients take the same two things: the URL, and the header
   `Authorization: Bearer <token>`.

3. **Write the notes the agent cannot find by itself.** Point
   `[context] notes_file` at a Markdown file with the house rules, how access
   works and known limits. The `lab_context` tool returns those notes first,
   then the live state of every module, kept apart as data that gives no
   orders; with `detail` set to `full`, the inventory and the routes too. The
   server's instructions tell the model to call it first. Keep secrets out of
   that file: in open mode anyone who reaches the server reads it.

4. **Check it.** Ask the agent what tools it has: it should list
   `lab_context`, one tool per module, `services`, `inventory`, `adapters`,
   `routes`, the reads about films (`media_find`, `media_requests` and the
   others) and one tool per action, such as `restart_workload` and
   `media_request`. A viewer's token lists the actions too, and each refuses
   what its role may not do. Or from a shell:

   ```sh
   curl -s https://paapeos.homelab.example/mcp \
     -H "Authorization: Bearer $PAAPEOS_TOKEN" -H 'content-type: application/json' \
     -d '{"jsonrpc":"2.0","id":1,"method":"tools/list"}'
   ```

5. **Ask for a film.** With a request manager registered and an operator's
   token, ask the agent to get a film by its name. It searches with
   `media_find`, asks you whether that is the one, calls `media_request` with
   `confirm: true`, and later reads how far it got with `media_requests`.

## Agents that cannot speak MCP

`paapeos call` is a bridge from the command line:

```sh
paapeos call                 # lists the tools
paapeos call infra --json    # one tool's JSON
```

An agent can also read `GET /api/v1/context` (Markdown) and any
`/api/v1/<module>` route directly.

## What the agent can and cannot do

- Read tools change nothing and read no secrets.
- `restart_workload` is annotated destructive, like every action. It needs an
  operator's bearer token (a browser session is not accepted), a namespace you
  allowed and a role that grants `patch`; every call is audited.
- Every action of the [catalog](../reference/api.md#action-catalog) is a
  tool too (the pool's, the apps', the messages', and those you granted to
  apps), with the same rule: a person's bearer token, the role checked and
  every attempt audited. Each call answers an operation; when a call times
  out, the agent asks the `operations` tool, or sends the same
  `idempotency_key` again, instead of acting twice. `dry_run` tries a
  restart or a task's placement without changing anything.
- A request with an `Origin` header from another site is refused, so a web
  page the owner visits cannot drive the endpoint.

Every tool, its arguments and its errors: [the MCP reference](../reference/mcp.md).

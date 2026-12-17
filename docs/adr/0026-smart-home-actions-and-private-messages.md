# 26. Smart-home actions and private messages

Date: 2026-12-17. Status: proposed.

## Context

0.10 brings modules as apps (AGENTS.md, item 6). Four of them need data
paapeOS reads itself, with no app of their own to serve it: a smart home
(Home Assistant), a person's messages (Matrix), a game library (RomM) and
study cards (kept by paapeOS). ADR 3 keeps `Module` closed and ADR 16 makes
new groups of the navigation declared sections, so none of them may become
a module.

Two of them are unlike everything paapeOS did so far:

- The home is the first place where an action can open the house: a lock,
  an alarm, a garage door. A restart of a workload is undone by the next
  one; an unlocked door may not be.
- Messages are the first data that belongs to one person and not to the
  installation. Every reader so far sees every module; an operator sees
  everything. A person's messages must not reach an operator, an agent with
  another person's token, the context for agents, the logs or the audit
  log. Messages are also inbound: ADR 18's communications layer sends, it
  never reads a person's inbox.

## Decision

### Where they show

1. **A declared section shows its domain first.** A section declared in
   `[[sections]]` whose id is `home`, `messages`, `games` or `study` shows
   that domain's blocks before the apps placed in it (on its page and at
   `GET /api/v1/sections/{id}/apps`). The id is the convention; the owner
   still chooses its names, icon and place, and a section not declared does
   not show (the data stays reachable from the API, the command line, the
   terminal interface and MCP). `Module` does not change; a domain's screen
   names `Module::Apps`, as a declared section's does.
2. **Each domain has its own routes** (`/api/v1/home`, `/api/v1/messages`,
   `/api/v1/games`, `/api/v1/study`), a screen at `.../ui`, a command
   (`paapeos home`...) and a tab in the terminal interface after the
   modules. Screens are read-only blocks: actions go through the API, the
   command line and MCP, which check and audit them. Each is an action of
   the catalog ([ADR 23](0023-action-catalog.md)): `home_act`,
   `messages_read`, `messages_reply` and the `study_*` ones. Buttons on
   these screens come with the shell.
3. **Ports are named by domain, not product.** `HomeProvider`,
   `InboxProvider` and `GameLibrary` live in their own modules of the core
   (`paapeos_core::home`, `messages`, `games`); each is a capability
   (`home`, `messages`, `games`) of the registry. Study has no port: its
   decks are in paapeOS's own store.

### Smart-home actions

4. **Read-only unless named.** `[home] allow` lists exact device ids
   (`light.kitchen`) or whole domains (`light.*`); nothing is allowed by
   default. The actions are on, off, dim, set temperature and run scene.
5. **What opens the house is never reached by a pattern.** A lock, an
   alarm and a cover that is not a blind (a door, gate, garage door or
   window, or a cover that does not say what it is) are *sensitive*. Only
   their exact id in `[home] allow` makes them actionable, and then every
   action on them must be confirmed (`confirm: true`); without it the
   request is refused, audited, and answers `409` with
   `needs_confirmation`.
6. **Audited and throttled like restarts.** Only an operator; the device
   is looked up on the server at that moment, not taken from the request;
   every attempt is audited as `home.<action>` with the device's id
   (`requested` before the server is asked, then the outcome; a refusal as
   one event); the per-caller limit is the restart's, shared with it.

### Private messages

7. **An inbox belongs to one person.** A `[[services]]` entry of an inbox
   adapter names its person (`options.person`, a principal's name as a
   token or a sign-in gives it). Only a caller with that exact name reads
   it, replies through it or marks it read. There is no override for
   operators, and a caller with no name (open mode without a token) reads
   no inbox.
8. **Content never leaves the person's own answers.** Messages are not in
   `/context.md`, not in the event bus, not in a capability an app can be
   granted, not cached across callers, not in errors or logs, and not in
   the audit log: a reply is audited as `messages.reply`, a mark as
   `messages.read`, with the inbox's id as the target and no room, no
   sender and no text. MCP serves an inbox only to its person's own bearer
   token, marked untrusted (a message is written by someone else).
9. **Encrypted rooms are said, not faked.** paapeOS does not implement
   end-to-end encryption. A room whose state says it is encrypted is listed
   as encrypted, its messages are not shown, and replying to it is refused:
   paapeOS will not send plain text into a room its members expect to be
   encrypted.

## Consequences

- A household gets the house, its messages, its games and its study cards
  in paapeOS without a new module, and an owner who does not declare the
  sections sees no change in the navigation.
- The section ids `home`, `messages`, `games` and `study` mean something;
  a declared section with one of them shows that domain, configured or not
  (then it says it is not configured, and how).
- Confirming is a second request. A client asks the person and sends the
  same request with `confirm`; the command line does this, the screens do
  not act yet.
- A person's inbox is invisible to operators by design: an operator who
  needs to know whether an inbox works reads the service map's health, not
  the messages.
- Encrypted Matrix rooms, which are the default for direct messages in
  most clients, are not readable in paapeOS until end-to-end encryption is
  implemented.

## Alternatives

- **Modules for each domain.** Rejected by ADR 3 and 16: every front end
  would have to change for each.
- **Installed apps served over HTTP.** Each domain would need a program of
  its own to run beside paapeOS for data paapeOS can read itself, and an
  app protocol for private data per person that does not exist.
- **Allowing sensitive devices by pattern, with a confirmation.** Rejected:
  `lock.*` would silently cover a lock added to the house later.
- **Letting operators read every inbox.** Rejected: an operator runs the
  installation, not the household's conversations.
- **Decrypting with a device key paapeOS keeps.** Not now: it makes paapeOS
  a Matrix device that must verify, back up and rotate keys, which is a
  decision of its own.

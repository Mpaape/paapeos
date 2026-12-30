# 30. Settings: a checked overlay over the file, applied live

Date: 2026-12-17. Status: proposed. Amended by [ADR 44](0044-people-in-settings.md) (the overlay holds the people) and [ADR 86](0086-signing-in-without-a-token.md) (`interface.theme` unset is the approved theme, and applies to every page). The recovery of decision 5 is amended [below](#amendment-2026-12-30-only-what-does-not-fit-is-left-out).

## Context

The owner wants to configure the lab from paapeOS itself: its services,
the DNS servers and names it compares, the certificates it watches, the
people who sign in and the interface. Until now every one of these lived
only in `config.toml`, which is often mounted read-only (a Kubernetes
ConfigMap, a file owned by root, a git checkout) and needs a restart to be
read again. A screen that wrote into that file would fight the operator's
own tooling, and a screen that could change everything would turn any
operator session into a way to take over the machine.

## Decision

**1. The file is the declared base; changes made here are an overlay.**
paapeOS never writes `config.toml`. What is changed at runtime is an
*overlay*: a typed, versioned record (`paapeos_core::settings::Overlay`)
kept in the internal store (`[state]`, under `settings/`). At start, and at
every save, the overlay is merged over the file's TOML and the result goes
through the same reading and checks as `paaped --check`
(`Settings::from_table`, then every adapter, channel and workflow is
built). There is no second validator.

**2. What wins.** For a key the overlay sets, the overlay wins; for every
other key, the file. Precisely:

| Overlay key | Merged as |
|---|---|
| `services.<id>` | The whole `[[services]]` entry with that `id`: it replaces the file's entry with the same id, or is added after the file's entries. Fields are not merged one by one: a service is read from one place. |
| `services.<id>` disabled | The service is left out of the result, whether it came from the file or from here. |
| `network.resolvers`, `network.names` | The whole list replaces the file's list. |
| `network.measure` | The value replaces the file's ([ADR 94](0094-the-network-measures-itself.md)). |
| `comms.routes` | The whole list replaces the file's list. Channels, their secrets, users and quiet hours stay in the file. |
| `server.default_lang`, `server.shell` | The value replaces the file's. |
| `interface.theme` | The value replaces the file's. |
| `interface.sections.<id>.order`, `.hidden` | Each value replaces the file's for that section. |

Every value on the settings screens says where it comes from: **default**
(neither defines it), **file** or **changed here**. When the file also
defines a key changed here, the screen shows the file's value beside it.
"Back to the file's value" removes the key from the overlay; it is always
possible and always offered when something was changed here.

**3. Saving is one path.** Every change is an action of the catalog
(ADR 23), so the API, MCP, `paapeos settings` and the terminal interface
get it from one declaration. A save:

1. checks the caller: an operator, a person or a client a person approved
   (an agent's or app's credential is refused unless its name is listed in
   `[settings] agents`, in the file);
2. builds the new overlay and refuses what the overlay may not hold (see 6);
3. merges and checks the whole result as `--check` does; a dry run stops
   here and answers what would change, and, for a service, whether it
   answers (the "test the connection" button);
4. compares and swaps on the version the caller read (`version`): a save
   based on an older version is refused with `conflict`, nothing written;
5. writes the new version and keeps the previous one in the history (the
   last 100);
6. applies it (see 4);
7. audits `settings.change`: who, which key, the old and the new value,
   never a secret (there is none to write: see 7).

Saves are serialised in the server (one process opens the store), so the
check of the version and the write cannot interleave. "Go back to version
N" saves N's content as a new version, through the same steps.

**4. Applying.** A new `AppState` is assembled from the merged result and
swapped in under the router; requests already running finish on the old
one. Live: the service registry and its adapters, the DNS servers and
names, the declared apps, the sections' order and visibility, the default
language and theme, and the shell on or off. What is built once at start
stays: the listener, authentication, the state store, the machine pool,
the app platform, the communications channels and routes, the event bus.
None of these can be changed here in this version, so no change made here
needs a restart, with one exception the screen states plainly: installed
apps (`[app_platform]`) learn of a service added or removed here at the
next restart. A result that fails to build leaves the running one
untouched and is not written.

**5. Recovery.** A bad overlay never stops the server. When the file and
the overlay together fail the checks at start (a file edited since, an
adapter that went away, a store that cannot be read), the server logs the
error, starts on the file alone, and the settings screens say so with the
reason. `paaped --ignore-settings` starts on the file alone on purpose
(amended by [ADR 44](0044-people-in-settings.md), which retains roster changes),
and `paaped settings reset` (with the server stopped) saves an empty
overlay as a new version, keeping the history. A file that is invalid on
its own still stops the start, as before.

**6. What stays in the file, and why.** The overlay must never become a
way to read the server's files, to run a command, or to send a credential
somewhere it was not meant to go. Threat model: an attacker holds an
operator session (a stolen remembered device, a cross-site request that
slipped through, an agent prompt-injected into calling the API) and wants
to escalate to the machine, keep their access, or exfiltrate secrets.

- **File only:** `[server] listen`, `public_url`, `trusted_proxies`,
  `title`; all of `[auth]` (mode, tokens, token files, single sign-on);
  `[forward_auth]` (which hosts are let through, ADR 85); `[state]`;
  `[http]` (time limit and extra CA files); `[pool]` and
  `[pool.kubernetes]` (they run commands); `[app_platform]`; `[comms]`
  (channels hold credentials); `[actions]`, `[home]` (what may be acted
  on); `[studio]` (it reads workflow files); `[context]` (it reads a
  file); `[network] remote_access` and `query_log` (they let devices in
  and show what people browse); `[[inventory]]`, `[[apps]]`,
  `[[agents]]`, `[[sections]]` declarations, `[events]`, `[providers]`,
  and `[settings]` itself. The overlay's type has no field for any of
  them, so it cannot carry one.
- **Nobody locks themselves out.** Nothing that decides who signs in is
  in the overlay. The People screen ends sessions and revokes credentials
  through the existing paths (ADR 12, 17, 22); revoking the last live
  operator credential is refused when no operator token of the file and
  no single sign-on group gives an operator a way in.
- **A credential follows its host.** Changing the `url` or the adapter of
  a service that has a `token_file` (or a `*_file` option) is refused
  unless the same request gives the file again: an operator must say, in
  the request that moves the address, that the credential goes there too.
  The screens never fill these fields in. A `kubernetes` service given a
  `url` here must also give its `token_file`, since without one it would
  send the pod's own service account token.
- **Files only from where the operator allows.** A `token_file` or any
  `*_file` option set here must be a file inside `[settings] files_dir`,
  an absolute directory the operator names in the file; without it (the
  default), only the reference the file already gives that same service
  may be given again. The path is checked after resolving `..` and links.
- **Addresses** are `http` or `https` (the file's own rule), so no other
  scheme reaches an adapter.

**7. No secret in this feature.** Nothing here takes, stores or returns a
secret: credentials stay references to files or the environment, as in the
file. The overlay, its history, the audit log and every screen hold paths
and addresses only.

**8. The screens.** Settings are places of the block contract
(`Target::Settings`), built in `paapeos-app`: Services (a list, then one
service: its state and origin, edit, test, disable, back to the file,
remove), Network and DNS, Certificates (read only: the hosts watched, each
with its expiry, and the extra CA files in use), People (who signed in,
their role and where it comes from, sessions, remembered devices and
credentials) and Interface (default language and theme, the shell, the
sections' order and visibility). A person's own language and theme still
win for them. The shell's Settings window lists them as categories; the
web draws them at `/settings`.

## Consequences

- A read-only `config.toml` no longer blocks the owner, and nothing they
  change here is lost on restart or when the file is replaced: the file
  and the overlay are both kept, and each value says where it comes from.
- The file stays the operator's: what it declares is what a server with
  `--ignore-settings` runs, and a key changed here can always go back to
  it.
- A second source of truth costs something: someone reading only the file
  no longer sees everything. `paapeos settings show` and the screens show
  the merged result with its origins, and `--check` checks the file alone
  (the overlay is checked at every save and every start).
- Live apply rebuilds adapters; their caches start empty, so the first
  page after a save asks every service again.
- Operations of the catalog and throttles survive an apply; in-flight
  requests finish on the state they started with.
- Ending a session and revoking a credential from the People screen are
  actions of the catalog (`people_end_session`,
  `people_revoke_credential`), so the screens, the terminal and MCP reach
  them the same way. They call the same use cases as the Devices and
  Programs pages; issuing a credential stays outside the catalog, as ADR 23
  decided, because it hands out a secret.
- The file gains `[interface]` (the default theme, the sections' order and
  visibility), so every key the overlay holds is also a key of the file, and
  `[settings]` (`enabled`, `files_dir`, `agents`).
- Reading the settings needs a viewer or an operator who signed in, even
  in open mode: they name files and addresses an anonymous reader of an
  open server has no need for.
- The communications routes are not in the overlay in this version: no
  screen changes them yet, and the channels they name hold credentials.
- Certificates are read with a TLS handshake that stops once the
  certificate is seen: nothing is sent to the service, and only the
  addresses the configuration already names are asked.

## Alternatives

- **Write the file.** It fights read-only mounts and the operator's own
  tooling (git, Ansible, ConfigMaps), loses comments, and turns a screen
  into a way to edit any key, `[auth]` included.
- **A second configuration file paapeOS owns.** It needs a writable path
  next to the file and a second parser; the store already exists, is
  private, and keeps history.
- **Overlay any key.** Simpler to describe, but every key would need the
  threat analysis above; a typed overlay with a short list of keys is one
  the compiler checks.
- **Restart instead of applying live.** Simpler, but a saved setting would
  take effect only when someone restarts the server, and a mistake would
  surface only then.

## Amendment, 2026-12-30: only what does not fit is left out

Decision 5 dropped every change when one of them did not fit the file, and the
server did not start when that one was about people. Now each is judged alone
(`paapeos_core::settings::settle`): the settings are laid over the file and
checked, and the first with which the result fails is found by halves and left
out, until the rest passes.

What may be left out follows one rule: what decides who reaches something is
never dropped, it closes. The interface, the network and the routes go back to
the file's value. An access rule becomes one that grants nobody anything. A
service is the file's, closed to everybody, since its saved entry may have
disabled it or taken somebody out of it. Of a person, a section that names no
readers and an account that is another person's in the file are left out; one
whom neither side gives a role any more is removed. That somebody was removed,
their role and their generation are not left out: when these do not pass, the
server does not start, since it would not know whom it lets in.

What is left out stays saved, is shown with its reason, and does not keep other
settings from being changed. A change that would add another is refused, as
before. Who may use a service that is left out, or is linked to it, cannot be
changed until the service is repaired, and it is repaired from what was saved,
not from the file's entry, which may name whom Settings took out.

`paaped --check` checks the file with the settings saved in the server, which
it asks of the server that runs on the same machine, with the key of
[ADR 86](0086-signing-in-without-a-token.md), or reads in the state of one that
is stopped. It says so when it could not.

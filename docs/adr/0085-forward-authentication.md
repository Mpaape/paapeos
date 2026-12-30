# 85. One sign-in for the applications behind the reverse proxy

Date: 2026-12-23. Status: proposed. Amends [ADR 17](0017-single-sign-on.md)
(paapeOS is still no identity provider, but it answers a reverse proxy, and the
applications behind it stop while it restarts) and point 11 of
[ADR 49](0049-access-to-services.md) (a rule also closes an application's own
address, when its reverse proxy asks paapeOS). Amended on 2026-12-30: paapeOS
is also [an OpenID Connect provider](#an-openid-connect-provider) for the
applications that the operator declares, which this record had rejected.

## Context

Many applications of a homelab have no sign-in, one login for everybody, or
accounts of their own that nobody keeps up. A person signed in to paapeOS meets
each of those again. ADR 17 sent them to a second service beside the reverse
proxy, which knows the provider's groups and none of paapeOS's people, devices
or rules, and which a server without a provider cannot use at all.

Reverse proxies can ask another server about each request before passing it on
("forward authentication"). paapeOS already knows who is signed in, on which
device, and what each person may open.

## Decision

1. **paapeOS answers yes or no, and nothing more.** `GET /forward-auth` is
   asked by a proxy named in `server.trusted_proxies`. paapeOS still keeps no
   passwords, issues no identity tokens and proxies no traffic. What kind of
   question a request is, is decided in the core
   (`paapeos_core::forward_auth`), with no I/O and no product's name.

2. **What is not named is refused.** `[forward_auth.apps]` names each host,
   exactly. A host that no entry names gets `403`: the other default would open
   every forgotten application to whoever is signed in. An entry names the link,
   the service or the installed app whose rule of `[access]` decides; `open` is
   enough, and with no rule the role decides, as everywhere (ADR 49). Which apps
   are installed is not in the configuration, so an entry for one must have its
   rule written.

3. **The route stands outside every other layer.** One layer answers `204` to
   whoever says it is paapeOS, and a proxy takes any `2xx` for a yes; another
   refuses a bearer token that is an application's own and counts a refused
   sign-in. The route reads five headers of the browser and never
   `Authorization`. Only two of its answers are `200`: a path the entry says the
   application checks itself, and a person who is let through.

4. **The session cookie never leaves paapeOS.** It is `SameSite=Strict` and of
   one host, and stays so. No cookie is set for a parent domain, where every
   application would receive it. Instead:
   - The application's host gets a random *try*, in a `__Host-` cookie; its
     SHA-256 goes to `/login/continue` with the address asked for.
   - Who is signed in there with a browser, and is granted the application, is
     sent back with a *ticket*: 256 random bits, kept in memory as a digest, for
     60 seconds, spent once, for that host, that session and that try. A link
     with somebody else's ticket signs nobody in as them.
   - `/.paapeos/enter`, a path the proxy answers from this route and the
     application never sees, changes the ticket for a *pass*.

5. **A pass proves nothing alone.** It is the session's id and the time, under
   an HMAC-SHA-256 with the host. At every request the session behind it is
   asked for with the checks any request to paapeOS makes, and so is the rule.
   Signing out, **Revoke**, removing a person, and a change of role or of a rule
   close every application at the next request. There is no list of passes, and
   none counts among a person's sessions. A pass past half its time is renewed,
   unseen, when a page is opened.

6. **Only a page being opened is sent to sign in.** Everything else gets `401`
   in JSON: a script would follow a redirect to a page it cannot read, and the
   sign-in page is never shown in a frame.

7. **Pages that move on, not redirects.** `/login/continue` first answers a page
   that comes back to itself, because the session cookie does not come with a
   navigation that began at the application, and leaves with another page,
   because browsers check every redirect after a form against `form-action`
   (ADR 17). A browser that keeps no cookie is told so on a page of paapeOS, and
   is never sent back into the application by itself: it would go round for
   ever.

   **A window of paapeOS on a person's own device** (added on 2026-12-30). The
   applications for a computer and a phone show an application in a window that
   stays on its host and holds nothing of paapeOS: it could not follow these
   pages, and stayed empty. Now the program answers in their place. When the
   application sends its window to `/login/continue`, the program asks
   `POST /api/v1/session/application` with its own credential and the two values
   of that address, and loads the ticket it is given. It asks only when the page
   to come back to is of the window's own application, and loads only that
   application's `/.paapeos/enter`: neither a page nor an answer takes the
   window, or the ticket, to another host. The credential goes to paapeOS alone.
   The try is in a cookie of the window, so the ticket is worth nothing in
   another. The session is the device's, and signing it out ends the pass. Only a
   person's own device is answered: one that signed in with their name and
   password, or was let in for them. A program that acts for somebody is not,
   because the application would take it for the person; there the page opens in
   the system's browser. So does it when the application sends its window to a
   server that the device knows by another address, or when the window kept no
   cookie: one that has shown nothing does not stay empty.
8. **Sessions are answered from memory, exactly.** A page of an application is
   many files, each asked about. The server keeps every session in memory, and
   each write goes to the state store and to the memory in one turn, to its end
   even when the request that asked for it is gone. A copy refreshed now and
   then would be simpler and would let a revoked session in for a while.

9. **The application is told a name only when asked to be.** With
   `identity_headers`, `Remote-User`, `Remote-Name`, `Remote-Groups` and, for who
   has an account at the identity provider, `Remote-Email` go with
   a `200`. The proxy must remove them from what the browser sent.

## What is seen

A configuration says what the owner means. What the screens say comes from
what was seen, and is one of three words for each entry:

- **Sign-in required.** Every route of the host that the proxy adapters read,
  `http` and `https`, asks this server, and the application's own address,
  where it has one that is not the host, did not answer the probe or asked for
  a sign-in.
- **Open on the network.** A route of the host asks for no sign-in, or the own
  address answers without asking. The address is named. An application told who
  asks (`identity_headers`) believes whoever reaches it, so for it any answer
  of its own address counts, also a sign-in page. It is said only of an address
  that the network reaches. One of a cluster's own (`*.svc`,
  `*.svc.cluster.local`, or the address that the cluster gives a service) may be
  reached by what runs in the cluster alone. The name does not show it: the same
  service may have a load balancer, a port of every machine or an address its
  owner wrote, another service may give the same programs one of these, and a
  proxy may lead there by another host. So the cluster is asked, for the port of
  the address. When it says that nothing else leads there, the address does not
  decide the word, and Security and the settings say it apart, with a correction
  that is optional. When something does, it is open on the network.
- **Not verified.** Everything else: no proxy adapter, a host no adapter has, a
  source of routes that did not answer, a route that asks another server, a
  route from a tunnel or a cluster Ingress whose check cannot be read, or an own
  address that was not asked. So is an address of a cluster that could not be
  judged: the cluster was not read, does not know the service, sends it to an
  address outside (no selector, `ExternalName`), or answers there to this server,
  which does not run in it. When it lets in, Security lists it under "Not known".

10. **A route asks this server only when the proxy asks about the request it
    holds.** The adapters report the address each forward authentication asks.
    It counts when it is `<public_url>/forward-auth` or one of
    `forward_auth.asked_at`, compared by scheme, host, port and path, and when
    the proxy says the method, path, host and scheme itself: a Traefik
    `forwardAuth` with `trustForwardHeader`, or a Caddy one that does not set
    `X-Forwarded-Method` and `X-Forwarded-Uri`, lets a browser choose what the
    question is about, and is not counted. Every way in behind a route must ask.
11. **Wider routes are counted.** A pattern of names, or a rule of paths alone,
    that may take the host's requests before its own route keeps it from being
    "required".

The words stand in Security, in the settings and on the page of the
applications, and not on the icons of the shell: an icon says what a thing is,
and whether it needs somebody.

What "required" does not say: that nothing else reaches the application. Its
address is known when a link, a service or an installed app gives one; the
ports behind a route are not probed, and the probe sees the network from the
server, not from every place. An address that does not answer the server may
answer another machine.

The lines each proxy needs are kept in one place in the tree, shown on the
settings page and run by the live tests.

## Threats

- **A forgotten application, a wrong host.** Refused, with no redirect and no
  cookie. Tested.
- **Somebody who asks in the proxy's place.** Refused by the peer's address,
  before anything else is read. `trusted_proxies` must name the proxy alone:
  whoever else is in that network can ask, and learns only what a pass they
  already hold is worth.
- **A program that says it is paapeOS, or sends any bearer token.** Changes no
  answer. Tested, here and through a real proxy.
- **A path that means one thing to the proxy and another to the application.**
  A path is decoded once; one with `..`, `//`, `\`, a control character, an
  encoded slash, an encoding inside an encoding or a bare `#` is never skipped.
  Tested.
- **A stolen or planted ticket.** It works once, for a minute, on one host and
  in the browser whose try it was made for. Tested.
- **A stolen pass.** It opens one application, as long as the session lives, for
  `pass_hours` at most. The application receives it, as it would its own
  session's cookie; it is worth nothing on another host nor on paapeOS. Tested.
- **A page in a window of paapeOS that asks to be let in elsewhere.** It is
  answered for its own application alone, and the ticket is for the cookie of
  that window. Tested.
- **An open redirect.** `to` must be `https` with a host an entry names, and the
  way back is a path of that host. Tested.
- **The state file.** It now holds the key of the passes, and the sessions' ids
  beside it: whoever reads the file can enter the applications as anybody who
  is signed in. Of the sessions it held only digests before. It must be readable by the
  server alone, and so must its copies.
- **A flood.** Tickets are bounded, 256 in all and 16 for a session; entries are
  audited within the limits of ADR 17; nothing is kept for a request without a
  session. Tested.

## Consequences

- One sign-in, by any way paapeOS offers, opens every application a person is
  granted, and one button closes them all.
- paapeOS becomes something those applications need. While it restarts, the
  proxy answers an error for each. ADR 17 counted this against being a provider;
  here it is accepted, for the applications the owner names and no other. The
  guide says what to keep out: the password vault, name resolution, the proxy's
  administration and paapeOS itself.
- A rule of `[access]` now closes an application's own address too, when it is
  behind the proxy, and only then. The screens still say that paapeOS shows or
  hides, which stays true of every other.
- What is already open is not cut: a web socket, a film, a download.
- An application with accounts of its own still asks, until it is told to trust
  `Remote-User`.

## Alternatives

- **A cookie for the parent domain**, as most such services set. Simpler: no
  ticket and no try. But each application would receive every person's sign-in
  to all of them, and any host under the domain could plant one.
- **Being an OpenID Connect provider for the applications.** Rejected at first,
  as in ADR 17: consent, keys and clients to keep, for applications that mostly
  have no such support. [Taken up](#an-openid-connect-provider) for those that
  have it.
- **Proxying the applications through paapeOS.** It would carry every film and
  download, and break each application that does not expect a path before its
  own.
- **A pass that carries the person and the role**, checked without a session. No
  memory of sessions would be needed, and nothing could be revoked before the
  pass ended.

## An OpenID Connect provider

Added on 2026-12-30. Amends this record, [ADR 17](0017-single-sign-on.md) ("paapeOS
is not an identity provider, and will not become one") and
[ADR 89](0089-a-name-and-a-password.md) (its passwords are for paapeOS alone).

### Why now

The owner's model hub, code host and password vault are behind no common sign-in.
A check at the reverse proxy does not fit them: their programs (`git`, tokens,
agents, the applications of the vault) come to the same addresses with
credentials of their own, and the proxy would answer them first. All three speak
OpenID Connect, which touches only the page where a person signs in.

What ADR 17 counted against it has changed. paapeOS keeps passwords since ADR 89
and a second factor since ADR 90, so there is something to sign in with where no
provider runs. What is left of the objection, that these applications then need
paapeOS to sign somebody in, is answered by keeping each one's own way in open:
the guide gives settings that do, and says to try them.

### Decision

1. **The operator declares each application** in `[openid_provider.clients]`: its
   secret in a file, its whole addresses, compared letter by letter, and the link,
   service or app whose rule of `[access]` says who enters. Nobody registers one
   by asking. There is no page of consent: whoever declares it consents for the
   server, and an application is told a name, an address and a role, no more.

2. **One flow**: the authorization code with PKCE `S256`, always, also with a
   secret. No implicit flow, no password grant, no refresh token. All three
   applications send it.

3. **It uses what there is.** Signing in, the session, the second factor and its
   limits are those of ADR 12, 89 and 90. Only a user of the roster enters:
   whoever the identity provider's groups alone let in has no name here that is
   surely theirs for good. The subject is the user's name with their generation,
   so somebody added again under a freed name does not enter what was another's.

4. **A code of an authenticator app, by default.** An application may ask for none
   (`second_factor = false`), and after how long it is asked again
   (`ask_again_hours`). Who has no second factor does not enter, and turns it on
   there (ADR 90): the code that turns it on is the one the application asks for,
   and it opens at the end. When a code was last typed is kept in memory, by session: a restart
   asks again. So does a browser that signed out and was opened again with its
   button (ADR 86), and a second factor that was turned off or changed since. An
   application may ask for more (`max_age`, `prompt=login`), never for less.

5. **A code lives a minute and is good once**, for one application, one address
   and the browser that holds the secret of its challenge. It is spent by whoever
   presents it with a right secret, whatever else is wrong. One that comes again
   ends the token that was given for it.

6. **Nothing given outlives the session.** A code and an access token hold the id
   of a session and prove nothing alone, as a pass does: at each use the session
   has to live and the rule to grant the application. A session that was signed out
   and opened again is, for them, another one. The ID token cannot be taken
   back; it is good for ten minutes, for who reads it once.

7. **Keys rotate by themselves**, every thirty days: RSA of 2048 bits, because
   RS256 is the one signature every client has to read. The one before is
   published for a day more. They are in the state store, readable, as the key of
   the second factor is.

8. **What the applications ask stands outside the layers of the API**, as the
   question of the proxy does. Their secrets and tokens are no credentials of
   paapeOS, and paapeOS's are none of theirs.

9. **Every entry is in the audit log** before the application is answered, with
   who, where to and from where. When it cannot be written, nobody enters.
   Refusals are recorded within the limits of ADR 17.

### Which crates

The rule is to write nothing that a mature crate does. On crates.io, 2026-12-30:

| Crate | What it is | Why, or why not |
|---|---|---|
| [`openidconnect`](https://crates.io/crates/openidconnect) 4.1.1 | The messages, keys, signatures and claims of the protocol, for both sides, since 2018; 7.4 million downloads in 90 days. MIT, Rust 1.88 | **Used.** Vaultwarden itself reads its provider with it. It says that it is no whole provider: sessions, codes and rules are the server's. From 4.1.1 it is on `rsa` 0.10, without RUSTSEC-2023-0071, and on the `rsa`, `p256` and `ed25519-dalek` that were here. What it costs: about thirty crates more, among them `chrono`, which RUSTSEC-2026-0543 says nobody maintains. No fault of it is known; nothing of ours names it, and `cargo deny` fails the day one is |
| [`oauth-as`](https://crates.io/crates/oauth-as) 1.2 | An OAuth 2.1 authorization server as a library, certified for FAPI 2.0 | A good one, and OAuth only: no ID token, no userinfo. Three months of 1.0, one author; its RS256 is on `rsa` 0.9. What it would take over, the state of a code, is about a hundred lines that have to know our session anyway |
| [`oxide-auth`](https://crates.io/crates/oxide-auth) 0.6 | An OAuth 2.0 server | No OpenID Connect, last release in June 2024, `sha2`, `hmac` and `rand` of two generations ago |
| [`authkestra-op`](https://crates.io/crates/authkestra-op) 0.18 | An OpenID provider in a framework | Close to what is wanted; a new minor version about every week, and it brings sessions and stores of its own |
| [`oauth-provider`](https://crates.io/crates/oauth-provider) 0.1 | An OAuth 2.1 core | Weeks old, needs Rust 1.94, no OpenID Connect |
| [`jsonwebtoken`](https://crates.io/crates/jsonwebtoken) 12 | JWTs | The signature alone; the messages would be ours to write |
| [Rauthy](https://github.com/sebadob/rauthy), Dex, Authelia | Whole providers | Another server with accounts of its own to run and keep in step: what a homelab that has none does not want. One that has one uses ADR 17 |

By hand, because none does it: reading the request and who may be told what is
wrong with it (`paapeos_core::openid`), a code being good once and for one
browser, tokens tied to a session, and the replacing of keys
(`paapeos_app::openid`). The key itself is made by `rsa`.

### Threats

- **An application's address that is not its own.** The browser goes nowhere, and
  a page says so. Compared whole, with no pattern. Tested.
- **A stolen code.** It needs the application's secret and the browser's, within a
  minute, before the application spends it; and coming second ends what the first
  one was given. Tested.
- **A stolen access token.** It reads one person's name, address and role until
  their session ends, for an hour at most, and opens nothing of the API. Tested.
- **Whoever sits at a browser that signed out.** One button opens its session
  again (ADR 86), and no application: the code is asked, and what was given before
  is worth nothing. Tested.
- **A clock that was ahead.** What was made then does not last until that time
  comes, a key that signs included. Tested.
- **A secret that leaks.** It gives nobody in: a code still has to come from a
  browser that signed in, to an address that is declared. Change it all the same.
- **The state file.** It holds the keys that sign. Whoever reads it can say to any
  of these applications that they are anybody. This record and ADR 90 already ask
  that it, and its copies, are read by the server alone; now the vault's account hangs on
  it too, and still not its contents: the master password opens those.
- **A link that signs somebody in to another's account.** The application's
  `state`, `nonce` and challenge are its own to check, and all three do; `iss`
  comes with every answer.
- **A link that signs somebody out.** They are asked first. Tested.
- **Guessing codes of the authenticator app.** They count with those of ADR 90.
- **A page that imitates paapeOS.** As in ADR 90: not answered.

### What is not done

- **Signing out does not reach the applications.** None of the three listens for
  it. Each keeps its own session, and the guide says to sign out there too.
- **No refresh token.** Vaultwarden without `SSO_AUTH_ONLY_NOT_SESSION` would want
  one to keep its applications signed in; with it, it does not.
- **No page in Settings.** The applications are in the file, as `[forward_auth]`
  is.

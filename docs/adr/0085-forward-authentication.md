# 85. One sign-in for the applications behind the reverse proxy

Date: 2026-12-23. Status: proposed. Amends [ADR 17](0017-single-sign-on.md)
(paapeOS is still no identity provider, but it answers a reverse proxy, and the
applications behind it stop while it restarts) and point 11 of
[ADR 49](0049-access-to-services.md) (a rule also closes an application's own
address, when its reverse proxy asks paapeOS).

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
  of its own address counts, also a sign-in page.
- **Not verified.** Everything else: no proxy adapter, a host no adapter has, a
  source of routes that did not answer, a route that asks another server, a
  route from a tunnel or a cluster Ingress whose check cannot be read, or an own
  address that was not asked.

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
- **Being an OpenID Connect provider for the applications.** Rejected in ADR 17,
  and still: consent, keys and clients to keep, for applications that mostly
  have no such support.
- **Proxying the applications through paapeOS.** It would carry every film and
  download, and break each application that does not expect a path before its
  own.
- **A pass that carries the person and the role**, checked without a session. No
  memory of sessions would be needed, and nothing could be revoked before the
  pass ended.

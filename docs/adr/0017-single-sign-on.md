# 17. Single sign-on: paapeOS as an OpenID Connect relying party

Date: 2026-12-16. Status: proposed. Amends [ADR 4](0004-actions-with-tokens-and-audit.md) (a third way to prove who you are) and builds on [ADR 12](0012-remembered-devices.md) (sessions).

## Context

The owner signs in by pasting a 64-character API token, or by approving a new device from one already signed in (ADR 12). Many homelabs already run an identity provider for their other apps, and the people of the house have an account there. Each app with a login of its own means another password, another place to revoke someone, and another session that does not end when the person leaves.

The roadmap asks for single sign-on next: paapeOS is an OpenID Connect relying party for people, with any standards-compliant provider and none assumed; roles come from the provider's groups; tokens stay for machines and agents; the apps paapeOS lists sign in through the same provider; and nothing downstream invents a login of its own.

paapeOS is one binary with its own embedded database. It runs where there may be no provider at all, so tokens and device sign-in must keep working without one.

## Decision

**A third mode, `oidc`.** `[auth] mode = "oidc"` behaves as `token` (every route that is not public needs a signed-in caller) and adds "Sign in with \<provider\>" to the sign-in page. API tokens, device credentials, machine credentials and apps' secrets ([ADR 14](0014-app-protocol.md)) keep working in it, and each bearer token is one kind of caller: a device credential or a configured token, else an app's secret (only on the app's own route), else a machine's credential; a bearer token always wins over a session cookie sent with it. `[auth.oidc]` configures it and is refused in the other modes; `open` and `token` are unchanged. Nothing in the code names a provider: the provider's display name comes from `provider_name`.

**The flow is the authorization code flow with PKCE, and every check is ours.** The checks live in the use case (`paapeos_app::sso`), the network in an adapter (`paapeos_providers::oidc`) behind a port (`paapeos_core::identity::IdentityProvider`) that only moves documents:

1. The button is a same-site `POST /login/sso`. The server makes a `state`, a `nonce` and a PKCE verifier (256 random bits each), keeps them in memory for ten minutes (at most 64 sign-ins in progress; the oldest goes first), sets the `state` in an `HttpOnly; Secure; SameSite=Lax` cookie named with the `__Host-` prefix (so only this host can set it, not a sibling under the same domain), and sends the browser on to the provider's authorization endpoint (see below why not by a redirect) with `code_challenge_method=S256`.
2. The provider sends the browser back to `GET /login/sso/callback`. The `state` must be one this server handed out, to this browser (the cookie, compared in constant time), less than ten minutes ago; it is removed at once, so an answer works once.
3. If the answer has `iss` (RFC 9207), it must be the configured issuer, and if the provider's metadata says it always sends `iss`, an answer without it is refused. The provider's metadata must name exactly the configured issuer, every endpoint must be `https`, and a provider that lists PKCE methods must list `S256`.
4. The code is exchanged at the token endpoint with the verifier, and the client secret by HTTP Basic when there is one.
5. The ID token's signature is checked with the provider's published keys (JWKS). Only asymmetric algorithms are accepted (RS256/384/512, PS256/384/512, ES256, ES384, EdDSA with Ed25519; RSA keys of 2048 bits at least). `none`, the HMAC family, an unknown algorithm and a `crit` header are refused before any key is looked at. A key is chosen by `kid`, key type, `use` and `alg`; `jku`, `jwk`, `x5u` and `x5c` headers are never followed.
6. Its claims must be right: `iss` exactly the issuer, `aud` containing the client id, `azp` the client id when present or when there are several audiences, `exp` not passed, `iat` not in the future and `nbf`, when present, reached (a minute of leeway each way), `nonce` the one of this sign-in, and `at_hash` matching when present. With `userinfo = true` the userinfo endpoint is read too, its `sub` must be the token's, and the token's claims win over it.
7. The role comes from one claim (`groups` by default; a name or a dotted path): a value listed in `operator_groups` gives operator, one in `viewer_groups` gives viewer, anything else gives nothing. **The default is deny.** The person's name is `preferred_username` (configurable) when it is a plain name, else `sso-` and a fingerprint of the subject; a name that is also an API token's is refused.

**The result is the session ADR 12 already has.** The callback opens the same browser session a token opens, remembered when the person ticked "Remember this device", with the same cookie, rotation, Devices page, revocation and audit. Its origin is `oidc:<fingerprint of issuer and client id>:<fingerprint of the role mapping>:<fingerprint of subject>[:<fingerprint of the provider's session id>]`: only fingerprints are stored. The role mapping is the role claim, the operator and viewer groups (in any order) and the name claim. A session from the provider is valid while single sign-on is on with the same issuer, client id and role mapping; turning it off, pointing it elsewhere or changing who gets which role ends those sessions at their next request, as removing a token or changing its role ends its own. Its role never grows past the one the groups gave at sign-in.

Because the callback is the end of a navigation that started at the provider, a redirect from it would arrive without the `SameSite=Strict` session cookie. The callback answers with a short page that moves on by itself (a `Refresh` header, and a link), which is a new navigation from this site.

**Device sign-in keeps working, and an SSO session approves it.** `paapeos login` still asks for a code. A person signed in with the provider approves it on `/device` exactly as before. Granting viewer needs nothing more. Granting operator needs, as for a token session, a fresh proof: a token session types its token again, and a session from the provider counts as fresh for five minutes after signing in there. The device credential carries the approver's origin, so it ends with single sign-on and with a back-channel logout of that session.

**Signing out.** The provider can end sessions with a back-channel logout (`POST /login/sso/logout`, a signed logout token with the back-channel event, `iss`, `aud`, a recent `iat`, `nbf` reached when present, a `jti` used once, `sub` or `sid`, and no `nonce`); the sessions of that subject, or of that provider session, end and are audited as ended by the identity provider, with the devices they approved; their event streams ([ADR 15](0015-event-bus.md)) end before they send anything more. Signing out of paapeOS from a session opened with the provider shows a page that offers, as a link, signing out at the provider too (RP-initiated logout, `client_id` and `post_logout_redirect_uri`), when the provider offers it and `logout` is on. It is a link and not a redirect, because signing out at the provider signs the person out of every other app, and a person may not want that.

**Every page keeps `form-action 'self'`, the sign-in page too.** Browsers check every redirect that follows a form's submission against `form-action`, not only the last one, and a provider may send the browser through other origins before its login page (a separate login host, or an upstream provider it brokers). No policy can list those in advance, so the button's answer is not a redirect: it is a short page that moves on to the provider by itself (a `Refresh` header, and a link), a new navigation that `form-action` does not cover. The sign-in page then needs nothing from the provider to be served.

**paapeOS is not an identity provider, and will not become one.** The apps it lists sign in through the same provider, either with their own OpenID Connect support or behind forward authentication at the reverse proxy ([how-to](../how-to/put-apps-behind-the-same-provider.md)). Being a provider would mean keeping passwords, second factors, recovery, consent screens and signing keys, and every app's login would fail when paapeOS is down for an update. Identity providers are mature, separate, audited projects; paapeOS reads their answer and keeps its own concern, which is showing and operating the lab.

**Crates.** Signatures are checked with RustCrypto crates only (`rsa` 0.10, `p256` and `p384` 0.14, `ed25519-dalek` 3, `sha2` 0.11), with `base64` for the encoding: pure Rust, maintained, MIT or Apache-2.0 (BSD-3-Clause for `ed25519-dalek`), all allowed by `deny.toml`. `rsa` 0.10 is the release that fixes RUSTSEC-2023-0071, which in any case concerns decryption, which paapeOS never does. A JOSE or OpenID Connect library was not taken: the checks are short, and owning them keeps the refusals of `none`, HMAC and header keys explicit and tested.

## Threats

- **Forged or altered ID token.** Signatures are checked against the provider's published keys; `none`, HMAC with the public key as a secret (algorithm confusion) and keys carried in the token's header are refused. A changed payload fails the signature. Tested with each.
- **Token for another client or from another issuer.** `aud`, `azp` and `iss` are checked exactly. Tested.
- **Expired, early or replayed token.** `exp`, `nbf` and `iat` with a minute of leeway; the `nonce` ties the token to one sign-in, whose state is removed when used, so neither the answer nor the token can be used twice. Tested.
- **Login CSRF (an attacker's answer pushed into a victim's browser).** The `state` must match the cookie of the browser that started the sign-in, a `__Host-` cookie that a sibling host under the same domain cannot set. (The session cookie has no such prefix yet; see ADR 12.) Tested.
- **Mix-up (an answer from another provider, or meant for one).** One provider per installation, exact issuer in the metadata, RFC 9207 `iss` checked when sent and required when promised; the code is never sent to a token endpoint other than the configured provider's. Tested.
- **Open redirect through the return address.** Only a local path (`/…`, not `//…`, no backslash or control character) is kept; anything else becomes `/`. The provider's redirect URI is fixed in the configuration. Tested with absolute, scheme-relative, backslash, tab and `javascript:` attempts.
- **Key rollover and key floods.** Keys are cached for an hour; a token naming an unknown key refreshes them, at most once a minute, so a stream of tokens with made-up key ids cannot flood the provider, and a withdrawn key stops being trusted at the next refresh. Tested.
- **Downgrade of PKCE.** Only `S256` is sent; a provider that lists methods without it is refused.
- **Someone in the provider who should not be here.** Default deny: no listed group, no session. The refusal is audited with their name, as is a name that is an API token's.
- **A forged back-channel logout.** Signed, with the event, recent, `jti` once, no `nonce`; anything else is refused with `400` and audited. Tested.
- **A stolen session cookie.** As in ADR 12: rotation, revocation, `HttpOnly; Secure; SameSite=Strict`. Granting operator to a new device from it needs a fresh sign-in at the provider.
- **The client secret.** Read from a file at start, never logged (its `Debug` is redacted), sent only to the token endpoint by HTTP Basic. Error messages from the provider keep only the OAuth error code.
- **A provider that is down or slow.** Only one request at a time asks the provider for its metadata or keys; the others wait for that answer. A failure is remembered for 30 seconds and answered at once meanwhile, so a stream of requests while the provider is down neither waits on it each time nor becomes a stream of requests to it. The sign-in page does not ask the provider anything. Tested.
- **A provider that answers too much.** Every answer from the provider (metadata, keys, token, userinfo) is read up to 256 KiB and refused beyond, and a key set may hold at most 64 keys.
- **A state flood.** At most 64 sign-ins in progress, ten minutes each, and at most 8 from one address; beyond either, the oldest (of that address first) is dropped. A flood from one address cannot push out the sign-ins of others; one from many addresses can make a sign-in in progress fail, which the person then starts again, but cannot grow memory. Tested.
- **An audit flood.** The callback and the back-channel logout are public, and a refusal there is audited. Refusals are recorded at most 10 a minute per address and 60 a minute in all; the next one says that further ones are not recorded, and they are not, as for token sign-ins and device requests. A recorded reason is cut to 300 characters, whatever a forged token carries. Tested.

## Consequences

- People sign in with the account they already have, and are signed out everywhere when the owner removes them at the provider (at their next sign-in, or at once with back-channel logout).
- Groups are read at sign-in. A change of group at the provider applies at the next sign-in; until then, the session keeps its role. Revoking the session, or a back-channel logout, ends it at once.
- A restart cancels sign-ins in progress (ten minutes at most); sessions themselves survive, as in ADR 12.
- Back-channel logout only reaches paapeOS if the provider can reach `/login/sso/logout`.
- The provider must be reachable for anyone to sign in with it; tokens and device sign-in remain for when it is not.
- The pages that move on by themselves, before the provider and after it, cost two extra page loads per sign-in.

## Alternatives

- **A JOSE or OpenID Connect crate** (`jsonwebtoken`, `openidconnect`). Both are maintained, and either would do; the first brings its own algorithm handling and pulls a crypto back end of its own choice, the second a larger dependency tree and an HTTP stack. The checks needed here fit in a few hundred lines, with each refusal named and tested.
- **Forward authentication only** (a proxy in front of paapeOS that sets a header with the user). It moves the trust to a header any process on the network path could set, needs a proxy everyone may not have, and cannot do back-channel logout or role mapping in one place. paapeOS speaks OpenID Connect itself; the proxy remains the way for apps that cannot.
- **paapeOS as the identity provider.** Rejected above.
- **The implicit or hybrid flow.** Deprecated by current OAuth guidance; tokens in the URL fragment are exposed to the browser's history and scripts.
- **Keeping the ID token for `id_token_hint` at logout.** It would put a signed credential of the person in the state file. Signing out at the provider uses `client_id` instead, which the specification allows.
- **A redirect straight after the callback.** The `SameSite=Strict` session cookie would not arrive with it; relaxing the session cookie to `Lax` would weaken every other page.

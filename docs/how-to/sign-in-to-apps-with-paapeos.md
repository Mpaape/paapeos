# Sign in to your apps with paapeOS

An app that supports OpenID Connect ("SSO", "OAuth" or "OIDC login" in its
settings) can sign people in with paapeOS itself: one name, one password and one
code of an authenticator app for all of them, and one place to take somebody
out. This page declares an app, and gives the settings of Hangar, Forgejo and
Vaultwarden.

Only the page where a person signs in changes. **Programs go on as they are**:
`git` over SSH or with a token, access tokens, API keys, agents and the apps of
the password vault never come by here. What each of the three accepts is said
[below](#what-goes-on-as-before), checked in its source.

When your people already have an identity provider, use [the other
guide](put-apps-behind-the-same-provider.md). For an app without OpenID Connect,
use its [way 2](put-apps-behind-the-same-provider.md#way-2-forward-authentication-at-the-reverse-proxy).

## Before you begin

- `[server] public_url` is an `https://` address, and **each app reaches it from
  where it runs**: it asks paapeOS for the keys and the tokens by itself. When
  the certificate is of an authority of your own, the app has to trust it too:
  add it to the authorities of its container.
- `[state] path` is set, or every restart makes new keys and ends every session.
- Every app answers at an `https://` address. paapeOS sends nobody to an
  `http://` one.
- Each person has turned on [two-step
  verification](sign-in-on-a-new-device.md#with-a-code-of-an-authenticator-app-too)
  (the system's menu, **Two-step verification**), or does the first time an app asks
  for a code: it leads there, and opens at the end. An app asks for a code unless you
  say otherwise.
- Each person has an address (`accounts`), written by an administrator in
  Settings, **People**, or in the file. Vaultwarden needs it, and it has to be
  the address of their account there:

  ```toml
  [people.ana]
  role = "member"
  display = "Ana"
  accounts = ["ana@example.org"]
  ```

## 1. Declare the app in paapeOS

Make a secret for each app, and keep it in a file only paapeOS reads:

```sh
openssl rand -hex 32 > /etc/paapeos/secrets/openid-models
```

Then, in the configuration file:

```toml
[[apps]]
name = "Models"
url = "https://models.home.example.org"

[openid_provider.clients.models]          # "models" is the client id
name = "Models"
secret_file = "/etc/paapeos/secrets/openid-models"
redirect_uris = ["https://models.home.example.org/auth/oidc/paapeos/callback"]
link = "models"                           # its rule of [access] says who enters
ask_again_hours = 12                      # a code again after so long
```

Run `paaped --config <file> --check`, then restart. Every key is in the
[reference](../reference/configuration.md#openid_provider).

**Who enters** is the rule of the link, service or app that the entry names
([`[access]`](../reference/configuration.md#access)): whoever is granted `open`
or more. With no rule, administrators and viewers enter and members do not. To
let the members in:

```toml
[access.links.models]
household = "open"
```

**What is asked.** With `second_factor = true`, which is the default, a code of
the authenticator app, and again after `ask_again_hours`: `12` when it is not
written, `0` for every entry. The code typed to sign in to paapeOS counts. With
`second_factor = false` whoever is signed in enters, and `ask_again_hours` has
them sign in again.

Check that it answers:

```sh
curl https://paapeos.home.example.org/.well-known/openid-configuration
```

## 2. Tell the app

Every app is given three things: the **issuer**, which is `public_url` with no
`/` at the end, the **client id** and the **secret**.

### Hangar 1.4.2

The entry of paapeOS above is the one of a Hangar at
`https://models.home.example.org`: the address it is sent back to is
`<its public address>/auth/oidc/<id>/callback`, and the `id` below is `paapeos`.
In Hangar's environment:

```sh
HANGAR_SERVER_PUBLIC_URL=https://models.home.example.org
HANGAR_OIDC_PROVIDERS='[{"id":"paapeos","name":"paapeOS","issuer":"https://paapeos.home.example.org","client_id":"models","client_secret":"<the secret>","scopes":["openid","profile","email","groups"],"claims":{"username":"preferred_username","email":"email","name":"name","groups":"groups"},"admin_groups":["operator"],"auto_create_users":true}]'
```

- The variable holds the secret: keep it where your other secrets are.
- `groups` has one word, the role of the person: `operator`, `viewer` or
  `member`. With `admin_groups`, an administrator of paapeOS is one of Hangar.
- **Somebody who has an account in Hangar already** signs in there with their
  password first and links paapeOS in **Settings**, **Profile**, **Sign-in
  providers**. When their address is verified in Hangar, the first sign-in with
  paapeOS is refused until they do.
- Later, `HANGAR_SECURITY_LOCAL_LOGIN=false` hides the form of the password. The
  first administrator still signs in with theirs at `/auth/login?local=1`.

### Forgejo 17

The address it is sent back to has the name of the source, `paapeos`:

```toml
[openid_provider.clients.forgejo]
name = "Forgejo"
secret_file = "/etc/paapeos/secrets/openid-forgejo"
redirect_uris = ["https://code.home.example.org/user/oauth2/paapeos/callback"]
link = "forgejo"
```

On the server of Forgejo, as its own user:

```sh
forgejo admin auth add-oauth \
  --name paapeos \
  --provider openidConnect \
  --key forgejo \
  --secret "<the secret>" \
  --auto-discover-url https://paapeos.home.example.org/.well-known/openid-configuration \
  --scopes profile --scopes email
```

The same is in **Site administration**, **Identity & access**, **Authentication
sources**. The command takes the secret as an argument, which other users of that
machine can see while it runs: use the page when there are any.

- **Somebody who has an account already** presses **Sign in with paapeos** and is
  asked once for their password in Forgejo, which links the two
  (`ACCOUNT_LINKING = login`, the default). Do not set it to `auto` unless every
  address in Forgejo is known to be its owner's.
- New people register on the way in only with
  `ENABLE_AUTO_REGISTRATION = true` in `[oauth2_client]`.
- Leave `ENABLE_INTERNAL_SIGNIN` and `ENABLE_BASIC_AUTHENTICATION` as they are
  (`true`): the first is the way in while paapeOS is stopped, the second lets
  `git` and the API take a name and a password.
- A code typed in paapeOS is enough with `--skip-local-2fa`. Without it, who
  turned on two-factor authentication in Forgejo is asked there too.
- `--group-claim-name groups --admin-group operator`, with `--scopes groups`,
  makes the administrators of paapeOS those of Forgejo **and takes it from
  everybody else who signs in this way**. Leave it out at first.

### Vaultwarden 1.38

```toml
[openid_provider.clients.vault]
name = "Vault"
secret_file = "/etc/paapeos/secrets/openid-vault"
redirect_uris = ["https://vault.home.example.org/identity/connect/oidc-signin"]
link = "vault"
```

In Vaultwarden's environment:

```sh
SSO_ENABLED=true
SSO_ONLY=false
SSO_AUTHORITY=https://paapeos.home.example.org
SSO_CLIENT_ID=vault
SSO_CLIENT_SECRET_FILE=/run/secrets/openid-vault
SSO_SCOPES="email profile"
SSO_PKCE=true
SSO_AUTH_ONLY_NOT_SESSION=true
SSO_SIGNUPS_ALLOWED=false
SSO_SIGNUPS_MATCH_EMAIL=true
```

- **Keep `SSO_ONLY=false`, always.** With `true` nobody opens the vault with its
  own password, and a paapeOS that is stopped locks everybody out of the
  passwords they need to repair it.
- **Keep `SSO_AUTH_ONLY_NOT_SESSION=true`.** Without it the session of every app
  of the vault ends with the token of paapeOS, an hour later, and each asks again.
- The first sign-in finds the account by the address: the first one of the
  person's `accounts` in paapeOS has to be the one of their account in the vault.
  Later ones go by the person.
- **The master password is still asked**: it is what opens the vault, and no
  server has it. Signing in with paapeOS comes before it, not in its place.
- Since the vault's own password still signs in alone, turn on the vault's own
  two-step login as well, for each account.

## What goes on as before

| App | Never comes by paapeOS |
|---|---|
| Hangar | Tokens (`hgr_…`) in `Authorization: Bearer` (`hf`, `HF_TOKEN`, Ollama and every agent), a token as the password of `git` and `git-lfs`, and who may read without signing in. |
| Forgejo | `git` over SSH, `git` over HTTPS with a token or a password, access tokens and the API, deploy keys, its runners, the container and package registries, webhooks. |
| Vaultwarden | The apps and the browser extension, signed in with the address and the master password; `bw login --apikey` and the API keys of organisations; the access of its administration page. |

None of the settings above touches these. Two that would, and are not used here:
`ENABLE_BASIC_AUTHENTICATION=false` in Forgejo stops `git` with a password, and
`SSO_ONLY=true` in Vaultwarden stops the sign-in with the master password.

Do not put the check of the reverse proxy
([forward authentication](put-apps-behind-the-same-provider.md#way-2-forward-authentication-at-the-reverse-proxy))
in front of these three: it would answer their programs before they do.

## When paapeOS is stopped

Whoever is in stays in: each app has a session of its own. Nobody new comes in
with paapeOS, and this is what is left. **Try each once, now**:

| App | The way in without paapeOS |
|---|---|
| Vaultwarden | The address and the master password, as always. An app of the vault that is signed in opens it with no server at all. |
| Forgejo | The name and the password, on the same page. An account made by paapeOS has none until its owner, or `forgejo admin user change-password`, gives it one. |
| Hangar | The name and the password; with `HANGAR_SECURITY_LOCAL_LOGIN=false`, the first administrator at `/auth/login?local=1`. |

Keep what repairs paapeOS where it can be read without it: the passwords of the
machine it runs on and of the reverse proxy belong in the vault, and the vault
opens by itself. Keep a copy of the vault's own recovery code on paper.

## Taking somebody out, and changing a secret

- **Revoke** a session, a rule of `[access]`, or taking a person out stops what
  comes next: no new entry, and the tokens given before answer nothing. **An app
  that is open stays open** until its own session ends: sign the person out there
  as well. None of the three can be told by paapeOS.
- To change a secret, write a new one in the file, restart paapeOS, and give it to
  the app. In between nobody signs in to that app with paapeOS.
- The keys that sign are replaced every thirty days, by themselves. The one before
  is published for a day more.

## When it does not work

| What is seen | What it is |
|---|---|
| "Unknown application" | The client id, or the address the app is sent back to, is not the one declared. They are compared letter by letter: look at `redirect_uri` in the address of that page. |
| "Two-step verification", with the name of the app | The person has none. **Turn on now** is on the page, and the app opens at the end. |
| "Access denied" | The rule of `[access]` of the link, service or app does not grant it. |
| The app says `invalid_client` | The secret is not the same on the two sides. |
| The app says that discovery failed | It does not reach `public_url`, or does not trust its certificate. |
| `400` with `https_required` | The app asks by `http`, or the reverse proxy does not send `X-Forwarded-Proto: https`. |

Every entry is in the audit log as `openid.enter`, with who, which app and from
where, and what was refused as `openid.refused`, with the reason.

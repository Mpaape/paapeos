# Sign in with an identity provider

In this tutorial you connect paapeOS to the OpenID Connect provider you
already run for your other apps, sign in with it from a browser, and approve
`paapeos login` on a laptop from that browser. Any provider that follows
OpenID Connect works; nothing here depends on which one.

You need:

- paapeOS 0.10 or later, reached over HTTPS at an address such as
  `https://paapeos.example.com` (browsers only keep the session cookie over
  HTTPS);
- `[state] path` set, so sessions survive a restart;
- an OpenID Connect provider at an address such as
  `https://id.example.com/realms/lab`, where you may register a client, and
  whose users are in groups. For one without groups, list each person's
  account instead ([below](#a-provider-without-groups)); for Google, follow
  [its own guide](../how-to/sign-in-with-google.md);
- an API token of role operator, so you can still get in while you set this
  up ([turn on token sign-in](../how-to/enable-token-login.md)).

The addresses below are examples: use yours.

## 1. Register paapeOS at the provider

In your provider's administration, create a new client (sometimes called an
application or a relying party) with:

| Setting | Value |
|---|---|
| Client type | Confidential (with a secret). A public client also works: PKCE protects the code. |
| Grant type | Authorization code. Turn on PKCE with `S256` if the provider asks. |
| Redirect URI | `https://paapeos.example.com/login/sso/callback` |
| Post-logout redirect URI | `https://paapeos.example.com/login` |
| Back-channel logout URI | `https://paapeos.example.com/login/sso/logout` (optional; the provider must be able to reach it) |
| Scopes | `openid`, `profile`, `email`, and the one that puts groups in the ID token (often `groups`) |
| ID token signing | Any asymmetric algorithm: RS256, PS256, ES256, ES384 or EdDSA. Not HS256. |

Write down the **issuer** (the provider's metadata at
`<issuer>/.well-known/openid-configuration` shows it, in its `issuer` field),
the **client id** and the **client secret**.

Create two groups if you do not have them, for example `lab-admins` (people
who may act) and `family` (people who may look), and put people in them.

## 2. Give paapeOS the secret

The secret goes in a file only paapeOS's user can read, never in the
configuration file:

```sh
sudo install -m 600 -o paapeos /dev/null /etc/paapeos/oidc-client-secret
sudoedit /etc/paapeos/oidc-client-secret      # paste the secret, save
```

On Kubernetes, put it in a Secret and mount it; with Compose, use a secret
file.

## 3. Configure single sign-on

In the configuration file, change the mode and add `[auth.oidc]`:

```toml
[server]
public_url = "https://paapeos.example.com"

[auth]
mode = "oidc"

[[auth.tokens]]          # keep your token: it still works
name = "owner"
role = "operator"
sha256 = "<the hash you already have>"

[auth.oidc]
provider_name = "Example ID"
issuer = "https://id.example.com/realms/lab"
client_id = "paapeos"
client_secret_file = "/etc/paapeos/oidc-client-secret"
scopes = ["profile", "email", "groups"]
operator_groups = ["lab-admins"]
viewer_groups = ["family"]
```

### A provider without groups

A person of paapeOS may have accounts at the provider. Whoever signs in there
with one, once the provider verified the address, is that person, with the
role given here:

```toml
[people.ana]
role = "operator"
accounts = ["ana@example.com"]
```

Both ways work at the same time: an account listed for a person wins, and the
groups decide for everybody else. Accounts are also set from
[Settings → People](../how-to/manage-people.md#let-them-sign-in-with-the-identity-provider).

Check it:

```sh
paaped --config /etc/paapeos/config.toml --check
```

It says `configuration is valid`, or names the key that is wrong. It reads
the secret file but does not contact the provider yet.

Restart paapeOS.

## 4. Sign in

Open `https://paapeos.example.com/login`. The first button is now
**Sign in with Example ID**. Press it.

Your browser goes to the provider; sign in there as you always do. It comes
back to paapeOS, which shows "Signed in" for a moment and opens the page
you started from. The header shows your name at the provider, and **Devices**
lists this browser.

If something goes wrong, the sign-in page says so in a sentence, and the
audit log (`paapeos audit`, or `GET /api/v1/audit`) records each refused sign-in,
action `sso.sign_in`, with the reason and the address it came from (up to 10 a
minute from one address, so nobody can fill the log). The common ones:

| The page says | What to look at |
|---|---|
| The identity provider cannot be reached… | The issuer, the provider's address from the server, `[http] extra_ca_files` for an internal certificate authority. The server's log has the reason. |
| This account is not registered on this server | The person is in none of the lists, or the groups are not in the ID token: add the `groups` scope, set `role_claim`, or set `userinfo = true`. Or list their address in `[people.<name>] accounts`. |
| Example ID has not verified this account's address | The address is a person's account here, and the token's `email_verified` is not `true`. Verify it at the provider. |
| This address is linked to another account at Example ID | Another account signed in by this address first. Unlink it on the person's page in Settings, if it was replaced. |
| The identity provider's answer was refused | The issuer must match the metadata exactly (a final `/` counts), the token must be signed with an asymmetric algorithm, and the server's clock must be right. |
| This sign-in could not be completed | It took more than ten minutes, was used already, or the server restarted meanwhile. Start again. |

## 5. Sign in on the command line from your browser

`paapeos login` does not need the provider: you approve it from the browser
you just signed in with.

```sh
paapeos --url https://paapeos.example.com login
```

It shows a code. In the browser, open **Devices**, then **Approve a device**,
type the code to see what asks, and type it again to approve it, as viewer
unless you choose **Change**.

Some things ask for more than your being signed in: giving somebody an account
in Settings, or a program a credential that may change things. There, **Sign in again with Example
ID** has Example ID ask for your password again, even though you are signed in
there, and counts for five minutes. Signing out and back in is not
enough: while your session at the provider is open, it lets you straight
through, and that does not prove that you are the one at the keyboard.

A provider that never says when somebody signed in cannot give that proof.
The page then says so and asks for a token; or, with `confirm = "session"`,
offers **Confirm with Example ID**, a weaker proof
([`confirm`](../reference/configuration.md#authoidc)).

## 6. Sign out

**Sign out** in the header signs you out of paapeOS. A remembered browser stays
known, and one button brings you back. **Sign out and forget this device**, on
**Devices**, ends the session, and then a link offers to sign out at Example ID
too; so does **Sign out** where the browser is not remembered. Follow it only if
you want to leave every app that uses the provider in this browser.

When the owner removes someone at the provider, that person can no longer
sign in. Their open sessions, and the devices those approved, end at once if
the provider sends a back-channel logout (most do when the person's session
at the provider ends, not when a group changes); otherwise they end at most
`reauthenticate_after_hours` (a week by default) after the sign-in. To end
them at once, revoke them on **Devices**. If the owner instead changes
`operator_groups`, `viewer_groups`, `role_claim` or `name_claim` in the
configuration, every session opened with the provider ends at its next
request, and people sign in again with the role the new mapping gives.

A person who signed in by one of their `accounts` is not affected by the groups
nor by that time: their sessions end when the address, the person or their role
is changed here, or with a back-channel logout.

## What next

- Put the apps paapeOS lists behind the same provider:
  [how-to](../how-to/put-apps-behind-the-same-provider.md).
- Every key: [configuration reference](../reference/configuration.md#authoidc).
- Why it works this way, and what it protects against: [ADR 17](../adr/0017-single-sign-on.md).

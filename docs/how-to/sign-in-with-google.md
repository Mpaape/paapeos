# How to sign in with Google

People sign in to paapeOS with the Google account they already have. You
list the address of each person; everybody else is refused
([ADR 84](../adr/0084-provider-accounts-belong-to-people.md)).

You need paapeOS reached over HTTPS at a name Google accepts, such as
`https://paapeos.example.org` (Google takes no plain `http` address, and no IP
address, but this computer's), `[state] path` set, and an operator's token, so
that you can still get in while you set this up.

## 1. Create a client at Google

In the [Google Cloud console](https://console.cloud.google.com/), with a
project of your own:

1. Under **Google Auth Platform**, fill in the consent screen: a name, your
   address, and the audience **External**. Only an organization of Google
   Workspace can choose **Internal**.
2. Under **Data access**, choose `openid`, `email` and `profile`, and nothing
   else: these need no review by Google.
3. While the application is in testing, only the accounts you list as test
   users can sign in. Publish it when you want others to.
4. Under **Clients**, create a client of type **Web application**, with this
   authorized redirect URI, exactly:

   ```text
   https://paapeos.example.org/login/sso/callback
   ```

5. Copy the client id and the client secret. The secret is shown once.

## 2. Configure paapeOS

Put the secret in a file only paapeOS reads (a Secret on Kubernetes), and in
the configuration file:

```toml
[server]
public_url = "https://paapeos.example.org"

[auth]
mode = "oidc"

[[auth.tokens]]          # keep your token: it still works
name = "ana"
role = "operator"
sha256 = "<the hash you already have>"

[auth.oidc]
provider_name = "Google"
issuer = "https://accounts.google.com"
client_id = "<the client id>"
client_secret_file = "/run/secrets/paapeos/client-secret"

[people.ana]
accounts = ["ana@example.org"]
```

No group is needed. A person with no token takes a role too:

```toml
[people.bo]
role = "member"
accounts = ["bo@example.org"]
```

Check it with `paaped --config <file> --check` and restart paapeOS. From then
on people and their accounts are set in **Settings → People** as well
([manage people](manage-people.md#let-them-sign-in-with-the-identity-provider)).

## 3. Sign in

Open `https://paapeos.example.org/login` and press **Sign in with Google**. You
are the person of the list, with their role, their preferences and their
things, the same as with their token or a device invited for them.

The first sign-in links that Google account to the person. Their page in
Settings then says **Linked on** and the date.

| The page says | What to do |
|---|---|
| This account is not registered on this server | Its address is on nobody's list. Add it to the person, or press **Use another account**. |
| Google has not verified this account's address | Google does not vouch for it. Verify it at Google, or list another one. |
| This address is linked to another account at Google | The account was replaced at Google. If it is the same person, press **Unlink** on their page in Settings, and let them sign in again. |

A refused address is in the audit log, action `sso.sign_in`.

## Which addresses to list

List an address Google is the authority for: `@gmail.com`, or one of a Google
Workspace domain. A Google account can also be opened with an address of
another provider. Google verified it on the day it was opened, and whoever gets
that mailbox later can open another. An account already linked is not affected:
paapeOS holds the person to the account, not to the address.

## Confirm that it is you

Giving somebody an account in Settings, a program a credential that may
change things, or letting a program in as an administrator, asks for a new
proof that it is you. Any other device that waits to be approved asks for its
verification code alone ([how](sign-in-on-a-new-device.md)). Google
does not say when somebody typed their password, so it cannot give that proof.
There are four ways, each good for five minutes but the token, which is typed
where it is asked:

- **Type your password** of paapeOS. One that you chose after signing in with
  Google alone does not count yet: set it on the server with
  `paaped password --user NAME`, or choose it again at `/password` right after
  one of the other ways.
- **Type a token** of yours that is in the configuration file.
- **Approve from the server.** Run the line the page shows
  ([how](sign-in-for-the-first-time.md#when-no-administrator-is-signed-in-any-more)):
  it needs no token.
- **Confirm with Google.** With `confirm = "session"` in `[auth.oidc]`, the page
  offers **Confirm with Google**: you choose your account again and come back.
  It proves that this browser holds your Google session, which a stolen paapeOS
  cookie does not. It does not prove that you typed a password: whoever sits at
  your unlocked browser can do the same.

## What Google does not do

- **It does not sign people out of paapeOS.** Google sends no back-channel
  logout. To take somebody out, remove their address or the person here: their
  sessions end at the next request.
- **It has no sign-out address.** Signing out of paapeOS leaves the Google
  session of the browser open.
- **It does not decide who gets in.** Any Google account completes the sign-in
  at Google; paapeOS refuses those that are on no list.

## See also

- [Sign in with an identity provider](../tutorials/sign-in-with-an-identity-provider.md):
  a provider of your own, with groups.
- [`[auth.oidc]`](../reference/configuration.md#authoidc) and
  [`[people]`](../reference/configuration.md#people).

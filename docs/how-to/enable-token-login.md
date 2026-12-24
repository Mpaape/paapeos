# How to turn on token sign-in

A new installation asks people to sign in, and needs no token for it
([sign in for the first time](sign-in-for-the-first-time.md)). This page is for
a server that is still open, and for the tokens of programs.

When the configuration does not set it (`[auth] mode = "open"`) anyone who reaches paapeOS reads every
page, the JSON API, the inventory, the context for agents and every MCP read
tool. Token mode puts all of that behind an API token or a browser session.

1. Create a token for each person, device or agent:

   ```sh
   paaped token new --name phone --role operator
   paaped token new --name agent --role viewer
   ```

   Each command prints the token once, and the `[[auth.tokens]]` entry for the
   configuration file, which holds only its SHA-256 hash. `viewer` reads;
   `operator` reads and may carry out actions. The name is what the audit log
   records. On Kubernetes, run it in the pod:
   `kubectl -n paapeos exec deploy/paapeos -- paaped token new --name phone`.

2. Give the token to its holder through a channel you trust (a password
   manager), and paste the entry into the configuration:

   ```toml
   [auth]
   mode = "token"
   session_hours = 12

   [[auth.tokens]]
   name = "phone"
   role = "operator"
   sha256 = "<the hash printed by paaped token new>"
   ```

   To keep the token itself in a Kubernetes Secret instead, mount the Secret
   as a file and use `token_file = "/run/secrets/paapeos/agent-token"` in
   place of `sha256`. An entry takes exactly one of the two.

   To hash a token you already have:

   ```sh
   printf '%s' "$TOKEN" | paaped token hash
   ```

3. Check and restart:

   ```sh
   paaped --config config.toml --check
   ```

4. Verify. Without a token, a read is refused; with one, it answers:

   ```sh
   curl -si https://paapeos.homelab.example/api/v1/overview | head -1   # 401
   curl -s -H "Authorization: Bearer $TOKEN" https://paapeos.homelab.example/api/v1/whoami
   ```

   ```json
   { "mode": "token", "signed_in": true, "name": "phone", "role": "operator", "via": "token" }
   ```

5. In a browser, open any page: it redirects to `/login`. Under **Sign in
   with a token**, the token is exchanged for a session cookie (`HttpOnly`, `Secure`,
   `SameSite=Strict`, with the `__Host-` prefix, so no other host of the same
   domain can set it). Whoever has no token signs in with another device,
   which the page offers first.
   Because the cookie is `Secure`, signing in from a browser needs HTTPS
   (or `localhost`): put paapeOS behind a reverse proxy that terminates TLS.

What stays public in token mode: `/healthz`, the interface's files
(`/assets/*`, `/manifest.webmanifest`, `/sw.js`, `/offline`), the theme,
language and refresh switches, `/api/v1/version` and the sign-in page. The
full list is the `public` rows of [the API reference](../reference/api.md#routes).

To stay signed in on a phone across restarts, and to sign in on a new
device without typing a token, see [stay signed in on your
devices](stay-signed-in.md) and [sign in on a new
device](sign-in-on-a-new-device.md).

## Revoking a token

Remove its entry and restart. Every session opened with the token ends with
it, and so do the devices it approved and the credentials of programs it issued.
Giving the entry a new hash instead ends the sessions and devices, **not** those
credentials: after a leak, revoke them under **Programs** too.
Refused tokens are in the audit log as `session.open`, with the address they
came from and never what was sent, at most ten a minute from one address. To sign out a single browser or
device instead, revoke it under **Devices** or with `paapeos sessions
revoke`.

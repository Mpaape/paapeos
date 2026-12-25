# Put the apps paapeOS lists behind the same provider

paapeOS lists your apps (`[[apps]]`, and the services with a `category`).
Once paapeOS signs people in with your OpenID Connect provider ([the
tutorial](../tutorials/sign-in-with-an-identity-provider.md)), those apps
should use the same provider too, so a person signs in once in the browser
and every app knows them.

paapeOS is not an identity provider itself
([ADR 17](../adr/0017-single-sign-on.md) says why): it keeps no passwords and
no app signs in *with* it. There are two ways; pick per app. In the second,
paapeOS can be what the reverse proxy asks, with or without a provider
([ADR 85](../adr/0085-forward-authentication.md)).

Single sign-on keeps identities separate: each person enters each app as
themselves. Hiding an app from somebody in paapeOS does not do that; the app
still decides who gets in at its own address. The column "Accounts" of [the
adapters reference](../reference/adapters.md#summary) says which products have
accounts of their own. One that has a single login, or none, can only be
closed to a person by the reverse proxy (way 2 below).

## Choose a way

| The app… | Use |
|---|---|
| supports OpenID Connect (often called "SSO", "OAuth" or "OIDC login" in its settings) | **The app's own OpenID Connect.** It knows who the person is and can map their groups to its own roles. |
| has no login, or only a login of its own, and sits behind your reverse proxy | **Forward authentication at the reverse proxy.** The proxy asks paapeOS, or another service, whether the person may pass before it passes a request on. |
| is a program's API (a token for agents, a webhook) | Leave it out of single sign-on: programs use tokens, as paapeOS's own API does. |

Never give an app a login of its own next to the provider when it can use
the provider: that is one more password, and one more place to remove a
person who leaves.

## Way 1: the app's own OpenID Connect

For each app, at the provider:

1. Register a client for the app, one per app (never share paapeOS's
   client id or secret): authorization code flow, PKCE `S256` if the app
   supports it, and the redirect URI the app's documentation names, such as
   `https://media.example.com/oauth/callback`.
2. Give it the scopes it needs (`openid`, `profile`, `email`, `groups`) and
   restrict which groups may use it if the provider can.

In the app, enter the issuer (the same one paapeOS uses,
`https://id.example.com/realms/lab`), its own client id, and its secret,
from a file or a secret store if the app allows. Map groups to the app's
roles the same way you did for paapeOS (`lab-admins` to its administrators,
`family` to its users), and turn off the app's local accounts once an
administrator has signed in with the provider.

Check: sign in to paapeOS with the provider, then open the app from the
Apps page. It signs you in without asking for a password (the provider may
show a consent screen once).

## Way 2: forward authentication at the reverse proxy

The reverse proxy asks an authentication service about every request before it
passes the request on. Many reverse proxies support this under the name
"forward auth", "auth request" or "external authorization". paapeOS is such a
service: whoever is signed in to paapeOS, in any way it offers, opens each
application they are granted with nothing more to press. Whoever is not sees
the sign-in page with "Continue to Wiki", and arrives at the page they asked
for.

### What to keep out from the first day

Some hosts must never depend on paapeOS being up, or are what you repair it
with:

- your password vault;
- name resolution, and its administration;
- the reverse proxy's own administration;
- paapeOS itself ([below](#keep-paapeos-itself-out-of-the-proxys-authentication)).

A telephone application of a product cannot follow a sign-in page. Skip the
paths it uses (`skip`), when the product checks them itself, or leave the host
out.

### 1. Name the applications in paapeOS

```toml
[server]
public_url = "https://paapeos.home.example.org"
trusted_proxies = ["192.0.2.10"]     # the reverse proxy, and nothing else

[[apps]]
name = "Wiki"
url = "https://wiki.home.example.org"

[[apps]]
name = "Notes"
url = "https://notes.home.example.org"

[forward_auth.apps.wiki]
host = "wiki.home.example.org"
name = "Wiki"
link = "wiki"                        # the rule of [access.links.wiki] decides
skip = ["/api/"]                     # the wiki checks its own API
identity_headers = true              # the wiki is told who asks

[forward_auth.apps.notes]
host = "notes.home.example.org"
link = "notes"
```

Restart paapeOS. Every key is in the
[reference](../reference/configuration.md#forward_auth). A host that no entry
names is refused, also for an operator.

Who gets in is the rule of the link, service or app the entry names
([`[access]`](../reference/configuration.md#access)): whoever is granted `open`
or more. With no rule, operators and viewers get in and members do not.

### 2. Tell the proxy to ask

For Traefik, with its file provider. `http://paapeos.internal:18090` is where
the proxy reaches paapeOS. This is the configuration a
[test](../../.github/live/reach/forward-auth-traefik.sh) runs against a real
Traefik:

```toml
# paapeOS itself: never behind its own sign-in.
[http.routers.paapeos]
rule = "Host(`paapeos.home.example.org`)"
service = "paapeos"
[http.services.paapeos.loadBalancer]
servers = [{ url = "http://paapeos.internal:18090" }]

# One router for each application, with the same middleware.
[http.routers.wiki]
rule = "Host(`wiki.home.example.org`)"
service = "wiki"
middlewares = ["paapeos-sign-in"]
[http.services.wiki.loadBalancer]
servers = [{ url = "http://192.0.2.21:80" }]

[http.routers.notes]
rule = "Host(`notes.home.example.org`)"
service = "notes"
middlewares = ["paapeos-sign-in"]
[http.services.notes.loadBalancer]
servers = [{ url = "http://192.0.2.22:80" }]

[http.middlewares.paapeos-sign-in.chain]
middlewares = ["no-names", "paapeos-asks"]

# Nobody outside says who they are. Some applications read "_" and "." in
# the name of a header as "-".
[http.middlewares.no-names.headers.customRequestHeaders]
"Remote-User" = ""
"Remote-Name" = ""
"Remote-Groups" = ""
"Remote-Email" = ""
"Remote_User" = ""
"Remote_Name" = ""
"Remote_Groups" = ""
"Remote_Email" = ""
"Remote.User" = ""
"Remote.Name" = ""
"Remote.Groups" = ""
"Remote.Email" = ""

[http.middlewares.paapeos-asks.forwardAuth]
address = "http://paapeos.internal:18090/forward-auth"
trustForwardHeader = false
authRequestHeaders = ["Cookie", "Accept", "Sec-Fetch-Mode", "Sec-Fetch-Dest", "Sec-WebSocket-Key"]
authResponseHeaders = ["Remote-User", "Remote-Name", "Remote-Groups", "Remote-Email"]
```

Use the same middleware on the routers of both entry points, `http` and
`https`. Never set `trustForwardHeader = true`: a browser could then say which
application it is asking about.

Another proxy works too when it does all of this:

- sends `X-Forwarded-Method`, `X-Forwarded-Proto`, `X-Forwarded-Host`,
  `X-Forwarded-Uri` and `X-Forwarded-For`, written by itself, over whatever the
  browser sent;
- lets a request through only at a `2xx`, and refuses it when paapeOS does not
  answer;
- gives any other answer to the browser whole: status, `Location`, `Set-Cookie`
  and body;
- removes `Remote-User`, `Remote-Name`, `Remote-Groups` and `Remote-Email` from
  what the browser sent, `_` and `.` in the place of `-` included.

One that can only answer `401` or `403` by itself, and not a redirect, cannot
send people to sign in.

### 3. Close the other ways in

Make each application reachable **only** through the proxy: bind it to
`127.0.0.1`, or to a network the proxy alone reaches. An application may be told
to trust `Remote-User` only then; otherwise anyone who reaches it directly is
whoever they say.

Check: open the application in a private window. You are sent to paapeOS, and
after signing in, to the page you asked for. Open it at its internal address
from another machine: it must not answer.

### What to expect

- An application with accounts of its own still asks for them, until you set it
  to trust the `Remote-User` header (often "proxy" or "header" authentication).
- Signing out of paapeOS, **Revoke** on Devices, removing a person, and a change
  of their role or of a rule close every application at its next request. They
  do not cut what is already open: a web socket, a film, a download.
- A pass to an application lasts `pass_hours` (12) and is renewed when a page is
  opened in its second half. A form sent after it ended is refused, and what was
  written in it is lost.
- A pass goes when the browser closes where the sign-in to paapeOS does: a
  browser that is not remembered, as one let in for **Today only**. On a
  remembered one it stays until `pass_hours` or the session is over; on a
  computer others use, choose **Sign out and forget this device** in paapeOS.
- While paapeOS restarts, every application behind it answers an error.
- The browser needs cookies, for the application's host and for paapeOS. The
  application sees its own, `__Host-paapeos_pass`, which opens nothing else.
- Another service can take paapeOS's place in step 2: register it at your
  provider as one client, with its redirect URI and the groups that may enter.

## Keep paapeOS itself out of the proxy's authentication

paapeOS checks the provider's answer itself. Do not also put it behind
forward authentication: its API, its MCP endpoint, the machine agents of the
pool and `paapeos login` use tokens, which a proxy that demands a browser
sign-in would refuse. The proxy only needs to pass paapeOS's traffic through,
with TLS.

## When someone leaves

Remove them, or their group, at the provider. Apps that use the provider
stop letting them in at the next sign-in; apps and paapeOS that receive
back-channel logouts end their sessions at once, and with paapeOS's session
everything behind forward authentication closes. On paapeOS, **Devices**
shows anything left, to revoke.

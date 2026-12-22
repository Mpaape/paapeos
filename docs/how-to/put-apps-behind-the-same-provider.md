# Put the apps paapeOS lists behind the same provider

paapeOS lists your apps (`[[apps]]`, and the services with a `category`).
Once paapeOS signs people in with your OpenID Connect provider ([the
tutorial](../tutorials/sign-in-with-an-identity-provider.md)), those apps
should use the same provider too, so a person signs in once in the browser
and every app knows them.

paapeOS does not do this for them, and it is not an identity provider
itself ([ADR 17](../adr/0017-single-sign-on.md) says why): each app trusts
the provider directly. There are two ways; pick per app.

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
| has no login, or only a login of its own, and sits behind your reverse proxy | **Forward authentication at the reverse proxy.** The proxy asks the provider before passing a request on. |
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

For an app without OpenID Connect, the reverse proxy in front of it checks
every request with an authentication service that is itself an OpenID
Connect client of your provider. Many reverse proxies support this pattern
under the name "forward auth", "auth request" or "external authorization",
and several small authentication services implement the other side.

1. Run the authentication service next to the proxy, and register it at
   the provider as one client, with its redirect URI (for example
   `https://auth.example.com/callback`) and a cookie domain that covers the
   apps (`example.com`).
2. Tell the proxy, for each app that needs it, to ask the authentication
   service first: requests it approves go on to the app, with the user and
   groups in headers; the others are sent to sign in.
3. Allow only the groups that should reach that app.
4. Make the app reachable **only** through the proxy (bind it to
   `127.0.0.1`, or to a network the proxy alone reaches, such as
   `192.0.2.0/24` in this example). If the app reads the user from a header,
   the proxy must remove that header from incoming requests, or anyone who
   reaches the app directly can claim to be anyone.

Check: open the app in a private window. You are sent to the provider, and
after signing in, to the app. Open it directly at its internal address from
another machine: it must not answer.

## Keep paapeOS itself out of the proxy's authentication

paapeOS checks the provider's answer itself. Do not also put it behind
forward authentication: its API, its MCP endpoint, the machine agents of the
pool and `paapeos login` use tokens, which a proxy that demands a browser
sign-in would refuse. The proxy only needs to pass paapeOS's traffic through,
with TLS.

## When someone leaves

Remove them, or their group, at the provider. Apps that use the provider
stop letting them in at the next sign-in; apps and paapeOS that receive
back-channel logouts end their sessions at once. On paapeOS, **Devices**
shows anything left, to revoke.

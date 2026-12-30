# Put the apps paapeOS lists behind the same provider

paapeOS lists your apps (`[[apps]]`, and the services with a `category`).
Once paapeOS signs people in with your OpenID Connect provider ([the
tutorial](../tutorials/sign-in-with-an-identity-provider.md)), those apps
should use the same provider too, so a person signs in once in the browser
and every app knows them.

This page is for who has such a provider, or an app with no sign-in of its own.
Without one, an app that supports OpenID Connect can [sign people in with paapeOS
itself](sign-in-to-apps-with-paapeos.md). There are two ways here; pick per app.
In the second, paapeOS can be what the reverse proxy asks, with or without a
provider ([ADR 85](../adr/0085-forward-authentication.md)).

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

Say where the proxy reaches paapeOS when that is not its public address. The
lines on the settings page are filled with it, and paapeOS counts a route as
its own only when the route asks one of these addresses, or the public one:

```toml
[forward_auth]
asked_at = ["http://paapeos.internal:18090/forward-auth"]
```

Who gets in is the rule of the link, service or app the entry names
([`[access]`](../reference/configuration.md#access)): whoever is granted `open`
or more. With no rule, operators and viewers get in and members do not.

### 2. Tell the proxy to ask

**Settings**, **Sign-in for applications** shows these lines filled with the
addresses of your server, each with a button that copies it. Below they ask
`http://paapeos.internal:18090`, where the proxy of the example reaches
paapeOS. The lines and the sites around them are what a test runs against a
real Traefik, Caddy and nginx.

Put the check on each route of each application, never on a whole entry point,
listener or server that also serves public sites or programs with tokens of
their own.

#### Traefik, file provider

The middlewares:

```toml
# Nobody outside says who they are. Some applications read "_" and "." in
# the name of a header as "-".
[http.middlewares.paapeos-no-names.headers.customRequestHeaders]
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

# Never set trustForwardHeader to true: a browser could then say which
# application it is asking about.
[http.middlewares.paapeos-asks.forwardAuth]
address = "http://paapeos.internal:18090/forward-auth"
trustForwardHeader = false
authRequestHeaders = ["Cookie", "Accept", "Sec-Fetch-Mode", "Sec-Fetch-Dest", "Sec-WebSocket-Key"]
authResponseHeaders = ["Remote-User", "Remote-Name", "Remote-Groups", "Remote-Email"]

# On every router of each application, the http one too:
#   middlewares = ["paapeos-sign-in"]
[http.middlewares.paapeos-sign-in.chain]
middlewares = ["paapeos-no-names", "paapeos-asks"]
```

The routers, in the same directory:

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
```

Use the middleware on the routers of both entry points, `http` and `https`. Never set
`trustForwardHeader = true`: a browser could then say which application it is
asking about.

#### Traefik, Kubernetes

The same middlewares as objects of the cluster. They carry the keys of the file
above and no test runs them against a cluster:

```yaml
# Nobody outside says who they are.
apiVersion: traefik.io/v1alpha1
kind: Middleware
metadata:
  name: paapeos-no-names
spec:
  headers:
    customRequestHeaders:
      Remote-User: ""
      Remote-Name: ""
      Remote-Groups: ""
      Remote-Email: ""
      Remote_User: ""
      Remote_Name: ""
      Remote_Groups: ""
      Remote_Email: ""
      Remote.User: ""
      Remote.Name: ""
      Remote.Groups: ""
      Remote.Email: ""
---
# Never set trustForwardHeader to true: a browser could then say which
# application it is asking about.
apiVersion: traefik.io/v1alpha1
kind: Middleware
metadata:
  name: paapeos-asks
spec:
  forwardAuth:
    address: "http://paapeos.internal:18090/forward-auth"
    trustForwardHeader: false
    authRequestHeaders:
      - Cookie
      - Accept
      - Sec-Fetch-Mode
      - Sec-Fetch-Dest
      - Sec-WebSocket-Key
    authResponseHeaders:
      - Remote-User
      - Remote-Name
      - Remote-Groups
      - Remote-Email
---
apiVersion: traefik.io/v1alpha1
kind: Middleware
metadata:
  name: paapeos-sign-in
spec:
  chain:
    middlewares:
      - name: paapeos-no-names
      - name: paapeos-asks
# On the Ingress of each application, where NAMESPACE is that of the three:
#   metadata:
#     annotations:
#       traefik.ingress.kubernetes.io/router.middlewares: NAMESPACE-paapeos-sign-in@kubernetescrd
```

#### Caddy

The snippet, at the top of the Caddyfile:

```caddyfile
# Once, at the top of the Caddyfile. Each application is then a site with
# one line, "import paapeos_sign_in" and where it listens:
#   wiki.home.example.org {
#   	import paapeos_sign_in 192.0.2.21:80
#   }
# Add no other handler to that site: it would not be asked about.
(paapeos_sign_in) {
	route {
		# Nobody outside says who they are. Some applications read "_" and
		# "." in the name of a header as "-".
		request_header -Remote-User
		request_header -Remote-Name
		request_header -Remote-Groups
		request_header -Remote-Email
		request_header -Remote_User
		request_header -Remote_Name
		request_header -Remote_Groups
		request_header -Remote_Email
		request_header -Remote.User
		request_header -Remote.Name
		request_header -Remote.Groups
		request_header -Remote.Email
		forward_auth http://paapeos.internal:18090 {
			uri /forward-auth
			header_up Host {upstream_hostport}
			copy_headers Remote-User Remote-Name Remote-Groups Remote-Email
		}
		reverse_proxy {args[0]}
	}
}
```

The sites:

```caddyfile
# paapeOS itself: never behind its own sign-in.
https://paapeos.home.example.org {
	tls /etc/caddy/certificate.pem /etc/caddy/key.pem
	reverse_proxy paapeos.internal:18090
}

# Each application, by https and by http.
https://wiki.home.example.org {
	tls /etc/caddy/certificate.pem /etc/caddy/key.pem
	import paapeos_sign_in 192.0.2.21:80
}
http://wiki.home.example.org {
	import paapeos_sign_in 192.0.2.21:80
}

https://notes.home.example.org {
	tls /etc/caddy/certificate.pem /etc/caddy/key.pem
	import paapeos_sign_in 192.0.2.22:80
}
http://notes.home.example.org {
	import paapeos_sign_in 192.0.2.22:80
}
```

A site of an application has that one line and no other handler: a path handled
outside the snippet is not asked about.

#### nginx

nginx needs `ngx_http_auth_request_module`, which its official images and most
packages carry. In the server block of each application, in a file it includes:

```nginx
# In the server block of each application, the one of port 80 too. In each
# location that passes requests to the application, add the lines of the
# names as well.

# Asked about every request. nginx reads no redirect of the answer, so
# "style=status" says it with 401 and X-Forward-Auth-Location.
location = /.paapeos/ask {
    internal;
    proxy_pass http://paapeos.internal:18090/forward-auth?style=status;
    proxy_pass_request_body off;
    proxy_set_header Content-Length "";
    proxy_set_header X-Forwarded-Method $request_method;
    proxy_set_header X-Forwarded-Proto $scheme;
    proxy_set_header X-Forwarded-Host $host;
    proxy_set_header X-Forwarded-Uri $request_uri;
    proxy_set_header X-Forwarded-For $remote_addr;
}

# The paths of this server on the application's host. They never reach the
# application.
location /.paapeos/ {
    auth_request off;
    # The "?" leaves the browser's query behind.
    rewrite ^ /forward-auth? break;
    proxy_pass http://paapeos.internal:18090;
    proxy_pass_request_body off;
    proxy_set_header Content-Length "";
    proxy_set_header X-Forwarded-Method $request_method;
    proxy_set_header X-Forwarded-Proto $scheme;
    proxy_set_header X-Forwarded-Host $host;
    proxy_set_header X-Forwarded-Uri $request_uri;
    proxy_set_header X-Forwarded-For $remote_addr;
}

auth_request /.paapeos/ask;
auth_request_set $paapeos_location $upstream_http_x_forward_auth_location;
auth_request_set $paapeos_cookie $upstream_http_set_cookie;
auth_request_set $paapeos_user $upstream_http_remote_user;
auth_request_set $paapeos_name $upstream_http_remote_name;
auth_request_set $paapeos_groups $upstream_http_remote_groups;
auth_request_set $paapeos_email $upstream_http_remote_email;
error_page 401 = @paapeos_sign_in;

location @paapeos_sign_in {
    auth_request off;
    add_header Set-Cookie $paapeos_cookie always;
    # A script is told to sign in, and never sent after a page.
    default_type application/json;
    if ($paapeos_location = "") {
        return 401 '{"error":"sign_in_required"}';
    }
    return 302 $paapeos_location;
}
```

In each location that passes requests to the application:

```nginx
# In each location that passes requests to the application. It is told who
# asks only by this server: what a browser sends under these names is
# dropped.
proxy_set_header Remote-User $paapeos_user;
proxy_set_header Remote-Name $paapeos_name;
proxy_set_header Remote-Groups $paapeos_groups;
proxy_set_header Remote-Email $paapeos_email;
proxy_set_header Remote_User "";
proxy_set_header Remote_Name "";
proxy_set_header Remote_Groups "";
proxy_set_header Remote_Email "";
```

The servers:

```nginx
# For web sockets.
map $http_upgrade $connection_upgrade {
    default upgrade;
    "" close;
}

ssl_certificate /etc/nginx/paapeos/certificate.pem;
ssl_certificate_key /etc/nginx/paapeos/key.pem;

# paapeOS itself: never behind its own sign-in.
server {
    listen 443 ssl;
    server_name paapeos.home.example.org;
    location / {
        proxy_set_header Host $host;
        proxy_set_header X-Forwarded-For $remote_addr;
        proxy_set_header X-Forwarded-Proto $scheme;
        proxy_set_header X-Forwarded-Host $host;
        proxy_pass http://paapeos.internal:18090;
    }
}

# Each application: the lines of the server, and those of the names in each
# location that passes requests to it.
server {
    listen 80;
    listen 443 ssl;
    server_name wiki.home.example.org;
    include /etc/nginx/paapeos/server.conf;
    client_max_body_size 4m;
    location / {
        include /etc/nginx/paapeos/location.conf;
        proxy_set_header Host $host;
        proxy_http_version 1.1;
        proxy_set_header Upgrade $http_upgrade;
        proxy_set_header Connection $connection_upgrade;
        proxy_pass http://192.0.2.21:80;
    }
}

server {
    listen 80;
    listen 443 ssl;
    server_name notes.home.example.org;
    include /etc/nginx/paapeos/server.conf;
    location / {
        include /etc/nginx/paapeos/location.conf;
        proxy_set_header Host $host;
        proxy_pass http://192.0.2.22:80;
    }
}
```

A `proxy_set_header` in a location drops the ones of the server block, so the
location of an application sets its own `Host` besides the lines of the names.
A location with its own `auth_request off` is not asked about.

nginx stops sending a request once the application has begun to answer it, with
this check or without. An application that answers while it still reads a large
upload gets it cut; one that reads the whole request first does not. Traefik and
Caddy pass both ways at once.

#### Another proxy

Another proxy works too when it does all of this:

- sends `X-Forwarded-Method`, `X-Forwarded-Proto`, `X-Forwarded-Host`,
  `X-Forwarded-Uri` and `X-Forwarded-For`, written by itself, over whatever the
  browser sent;
- lets a request through only at a `2xx`, and refuses it when paapeOS does not
  answer;
- gives any other answer to the browser whole: status, `Location`, `Set-Cookie`
  and body; or reads `?style=status`, as the nginx lines do;
- removes `Remote-User`, `Remote-Name`, `Remote-Groups` and `Remote-Email` from
  what the browser sent, `_` and `.` in the place of `-` included.

paapeOS cannot read what such a proxy asks, so its applications show **Not
verified**.

### 3. Close the other ways in

Make each application reachable **only** through the proxy: bind it to
`127.0.0.1`, or to a network the proxy alone reaches. An application may be told
to trust `Remote-User` only then; otherwise anyone who reaches it directly is
whoever they say.

The proof that a name sent by the browser does not reach the application passed
with Traefik 3.8.3, Caddy 2.11.9 and nginx 1.30.9. Do not tell an application
to trust `Remote-User` behind an older release without trying it there.

Check: open the application in a private window. You are sent to paapeOS, and
after signing in, to the page you asked for. Open it at its internal address
from another machine: it must not answer.

### 4. Read how each one stands

The Apps page and **Settings**, **Sign-in for applications** say of each entry:

- **Sign-in required**: every route of the host asks this server, and the
  application's own address did not answer, or asked for a sign-in.
- **Open on the network**: a route of the host asks nobody, or the address
  shown answers without paapeOS's sign-in. With `identity_headers`, any answer
  of that address counts. It is also a finding in **Security**. An address that
  only a cluster reaches (`*.svc`, `*.svc.cluster.local`, the address it gives a
  service) is not on the network: Security lists it apart, under **Only inside
  the cluster**. paapeOS says so only when the
  [cluster is one of its services](../reference/adapters.md) and gives that
  program no other address, such as a load balancer's.
- **Not verified**: paapeOS did not see it, or could not tell whether the network
  reaches an address of a cluster. It needs the
  [adapter of your proxy](../reference/adapters.md) to read its routes. A
  cluster `Ingress` and a tunnel do not say where their sign-in is asked, so an
  application published by one stays here, also on Kubernetes with the objects
  above.

"Required" speaks of the routes paapeOS read and of the address a link, a
service or an app gives. It does not probe the other ports of the machine.

### When paapeOS does not come back

While paapeOS is down the proxy refuses every application behind this check. To
open one without it, take the check off that route alone, and put it back
afterwards. The application is then open to whoever reaches the proxy.

| Proxy | On the route of the application |
|---|---|
| Traefik, file provider | remove `middlewares = ["paapeos-sign-in"]` |
| Traefik, Kubernetes | remove the `router.middlewares` annotation of its `Ingress` |
| Caddy | replace `import paapeos_sign_in 192.0.2.21:80` with `reverse_proxy 192.0.2.21:80` |
| nginx | remove the two `include` lines of paapeOS from its server, and reload |

An application told to trust `Remote-User` must lose that setting first, or
anyone is whoever they say.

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

## Applications that only speak OpenID Connect

Some applications cannot sit behind this check, or need an account of the
person in them and speak only OpenID Connect, and some people have no account
at a provider. paapeOS is not a provider. A provider of your own serves both:
the application signs in with it (way 1), and paapeOS does too, under
[`[auth.oidc]`](../reference/configuration.md#authoidc). Any OpenID Connect
provider works; one that is open source, written in Rust under Apache-2.0, is
[Rauthy](https://github.com/sebadob/rauthy).

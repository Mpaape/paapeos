# Send your first message

In this tutorial you turn on the communications layer, send yourself a
message into your own notification centre, then send one to a small webhook
receiver on your own machine and check its signature. It takes about ten
minutes and needs no mail server and no account anywhere.

You need a paapeOS server you can configure, signed in by token
([turn on token sign-in](../how-to/enable-token-login.md)), with a
`[state] path`, and the `paapeos` command with an operator's token. Below,
the operator's token is named `owner`.

## 1. Turn it on, with the notification centre

Add to the configuration file:

```toml
[comms]
enabled = true

[comms.channels.inbox]
adapter = "centre"

[[comms.routes]]
kinds = ["alert", "notice"]
channels = ["inbox"]
```

Check it, then restart the server:

```sh
paaped --config /etc/paapeos/config.toml --check
```

`paapeos comms` now lists one channel:

```text
Channels
Name   Adapter  Target                    Delivered  Deferred  Failed  Last outcome
inbox  centre   the notification centre   0          0         0
```

## 2. Send yourself a message

```sh
paapeos comms send --to owner --kind notice --subject "Hello from paapeOS" --text "It works."
```

It asks before it sends; answer `y`. Within a few seconds:

```sh
paapeos notifications
```

shows the message, and `paapeos comms outbox` shows its delivery as
`delivered`. Send the same command again with `--dedup-key hello` twice:
the second says it was not sent again.

## 3. Add a webhook and check what arrives

On the same machine, start a receiver that prints what it gets. Any HTTP
server will do; with Python's standard library:

```sh
python3 -c 'import http.server as h
class R(h.BaseHTTPRequestHandler):
    def do_POST(s):
        b = s.rfile.read(int(s.headers["Content-Length"]))
        print(s.headers["X-Paapeos-Timestamp"], s.headers["X-Paapeos-Signature"], b.decode())
        s.send_response(204); s.end_headers()
h.HTTPServer(("127.0.0.1", 9099), R).serve_forever()'
```

Make a secret and add the channel. A webhook on your own machine is a
private address, which paapeOS refuses unless you say so:

```sh
head -c 24 /dev/urandom | base64 > /etc/paapeos/webhook-secret
chmod 600 /etc/paapeos/webhook-secret
```

```toml
[comms.channels.hook]
adapter = "webhook"
url = "http://127.0.0.1:9099/paapeos"
secret_file = "/etc/paapeos/webhook-secret"
allow_private = true
allow_http = true
```

Restart the server, then send a test through that one channel:

```sh
paapeos comms test hook
```

The receiver prints a timestamp, a signature `v1=...` and the JSON body.
The signature is the hex HMAC-SHA256 of `<timestamp>.<body>` keyed with the
secret: compute it yourself and compare, and you have checked that the
message came from your paapeOS.

## 4. See what happened

```sh
paapeos comms              # each channel: delivered, deferred, failed
paapeos comms outbox       # each delivery, newest first
paapeos audit              # comms.test, requested then succeeded
```

Stop the receiver and send another test: the delivery is `pending` with a
`deferred (unreachable)` outcome, and is tried again with a growing wait.
Start the receiver and it arrives.

## Where next

- [Set up e-mail, push and webhooks](../how-to/set-up-communications.md),
  with routes, quiet hours and digests.
- [Communications reference](../reference/comms.md): states, reasons and
  what each channel sends.
- [ADR 18](../adr/0018-communications.md): why it works this way, and its
  threat model.

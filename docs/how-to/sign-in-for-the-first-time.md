# How to sign in for the first time

A new server has no administrator and no password. The first one is let in by
a command on the server itself: only who controls the server can run it. You
type no token.

You need:

- `[auth] mode = "token"` and `[state] path` in the configuration, as
  `paaped install` and the Kubernetes example write them. With Compose, add
  the first to `config.toml`;
- an address with HTTPS, or a browser on the server's own computer
  (`http://localhost:8080`): browsers keep a sign-in nowhere else.

## The first administrator

1. Open the server's address on the device you will use. The page **Initial
   setup** shows a verification code of two digits (six when you come from
   outside the local network) and one line to run.
2. Run the line where it says. **Send the command** hands it to another
   device. It is written for how the server is installed:

   | Installed as | Line |
   |---|---|
   | Kubernetes | `kubectl exec -it -n paapeos deploy/paapeos -- paaped approve` |
   | Container | `docker exec -it paapeos paaped approve` |
   | System service | `sudo paaped approve` (on Windows, in an elevated PowerShell, with the whole path of `paaped`) |

   The server's log has the same line at each start until an administrator signed in.
3. The command shows which device asks, from where and since when. If that is
   your device, type the code it shows.
4. The page goes on to **Create the administrator**. Type your name.

You are signed in, and stay so on that device. Add a second device soon
([how](sign-in-on-a-new-device.md)): with one only, losing it means running
the command again.

There is one try: a wrong code ends the request, and the page offers to ask
again.

## When no administrator is signed in any more

On a local network the sign-in page says **No signed-in device to approve**.
Choose **Approve from the server** and run the line it shows. The command
also asks which user the device belongs to, by number; from a script, give the
code and the user:

```sh
paaped approve 47 --user ana
```

It gives nobody another role. Every administrator is told, and the audit log
has it as `device.approve_local`. To undo it: **Settings**, **Devices**.

## When it does not work

| It says | Why, and what to do |
|---|---|
| Set [state] path in the configuration file. | The server has nowhere to keep a user. Add the two lines and restart it. |
| The browser did not keep the request. Open the server over HTTPS. | A browser keeps the cookie only over HTTPS or on the server's own computer. |
| No server is running on this computer | The command is run on another machine or in another container, or the configuration it reads is not the server's: give `--config`. |
| No permission to read `local.key` | Run it as the server's account, or as root. |
| Too many requests | A refused request makes its address wait a minute, three in ten minutes an hour. |

Why it is safe: [ADR 86](../adr/0086-signing-in-without-a-token.md).

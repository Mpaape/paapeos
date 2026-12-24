# How to enrol a machine in the pool

Any machine that can reach the server can join the pool and run its tasks:
a Linux server, a Mac, a Windows desktop with a GPU, a single-board
computer. It runs one program, `paapeos-agent`, which only ever connects
out to the server, so the machine needs no open port and may sit behind
NAT. The first time through, follow the
[tutorial](../tutorials/add-a-machine-to-the-pool.md) instead.

## Before you start

- The pool is on (`[pool] enabled = true` with `[auth] mode = "token"`; see
  [configuration](../reference/configuration.md#pool)), and you have an
  operator's token for the `paapeos` command.
- The machine reaches the server's address. Use `https`: over plain `http`
  whoever controls the network can read the machine's credential and send it
  work (the agent warns).

## The quickest way: one line

On the server's web interface, **Pool → Enrol a machine** (`/pool/enrol`)
creates the token and shows, under it, a line for Linux, one for macOS and
one for Windows, already filled in. Paste the one for the machine's system
in a terminal there (on Windows, a PowerShell opened as administrator). It
downloads the install script from the server, checks the script's checksum,
then the agent's against the release the server proved signed, and does
steps 2 and 3 below. What each line installs, and the line that removes it
all: [installing on each system](../reference/install.md). The rest of this
page is the same, by hand.

## 1. Create an enrolment token

On any computer with the `paapeos` command, signed in as an operator:

```sh
paapeos pool enroll --note "attic workstation"
```

It prints a token, valid for 15 minutes and for one machine, and a line that
joins and runs the agent in the foreground (handy for a try); step 3
installs it as a service instead:

```text
PAAPEOS_ENROLMENT_TOKEN=paapeos_enrol_... paapeos-agent join --url https://paapeos.example.org && paapeos-agent run
```

`--ttl 15m` makes it shorter (at least one minute, at most seven days);
`--server http://192.0.2.10:8080` uses another address when the machine
reaches the server at one different from yours. A server whose `[server]
public_url` is `https` refuses plain `http` from other machines
([`https_required`](../reference/errors.md#https_required)): give the agent an
`https` address then. The web interface does the
same on `/pool/enrol`, with the one-line installers below the token. The
token is shown once; treat it like a password until it is used.

## 2. Get the agent

Each release has the agent ready to run, from 0.10.0 on:
`paapeos-agent-<version>-<target>.tar.gz` for Linux
(`x86_64`/`aarch64-unknown-linux-musl`, static) and macOS
(`x86_64`/`aarch64-apple-darwin`), and
`paapeos-agent-<version>-x86_64-pc-windows-msvc.zip` for Windows. For a phone
see [An Android phone](#variations) below. Check it
against `SHA256SUMS` ([verify a release](verify-a-release.md)) and unpack
it. Or build it with Rust (1.90 or newer):

```sh
cargo install --locked --path crates/paapeos-agent   # from a clone of this repository
```

## 3. Install it as a service, join and start it

One command, as root or administrator, the same on every system. It
copies the agent to the system's place, creates an account with no login
and no password for it, makes its directory readable only by that account,
joins the pool as that account and starts it at boot with the system's
service manager. The token goes through the environment only: never into a
unit, an argument or a file.

```sh
export PAAPEOS_ENROLMENT_TOKEN='paapeos_enrol_...'
sudo --preserve-env=PAAPEOS_ENROLMENT_TOKEN \
  ./paapeos-agent install --url https://paapeos.example.org --label zone=attic
```

On Windows, in an elevated PowerShell:

```powershell
$env:PAAPEOS_ENROLMENT_TOKEN = 'paapeos_enrol_...'
.\paapeos-agent.exe install --url https://paapeos.example.org
```

`install` takes the same options as `join`. `--dry-run` prints what it
would do and changes nothing; it always prints the plan before doing it,
and if a step fails it undoes what it did and says what was left.

| System | Service | Account | Directory |
|---|---|---|---|
| Linux, systemd | `paapeos-agent.service` | `paapeos-agent` | `/var/lib/paapeos-agent` |
| Linux, OpenRC | `/etc/init.d/paapeos-agent` | `paapeos-agent` | `/var/lib/paapeos-agent` |
| macOS | `/Library/LaunchDaemons/paapeos-agent.plist` | `_paapeos-agent` (hidden) | `/Library/Application Support/paapeos-agent` |
| Windows | the service `paapeos-agent` | `NT SERVICE\paapeos-agent` | `C:\ProgramData\paapeos-agent` |

The binary goes to `/usr/local/bin` (Linux, macOS) or
`C:\Program Files\paapeOS`. On Linux without systemd or OpenRC it refuses,
changes nothing and says what to run at boot by hand. With [the Debian
package](install-on-debian.md#a-machine-of-the-pool) the service is already
there: `install` says so and leaves it; join and enable it as that page
says.

To **upgrade**, run `install` again with the new binary; no token is needed
once the machine joined. The service restarts, giving what runs its grace
period. On Linux with systemd the agent can also upgrade itself when the
server asks for it: add `--upgrades patch` (or `minor`, or `any`) to
`install` ([Upgrades](../reference/agent.md#upgrades)).

The units come from [`deploy/agent`](../../deploy/agent/README.md). The
systemd unit lets tasks write only in the agent's directory and their own
`/tmp`; loosen it if they must write elsewhere. For container tasks,
install rootless Podman for the agent's account (it needs entries in
`/etc/subuid` and `/etc/subgid`); the `docker` group would work too, but it
is equivalent to root. launchd and OpenRC restart the agent even after
exit code 3 (the machine was removed), until it joins again or is
uninstalled. GPUs are not detected on macOS and Windows: declare them with
`--gpu`.

## 4. Check it

```sh
paapeos pool machines
paapeos pool show 3        # its id, as the list shows it
```

The machine shows `online` once its first heartbeat arrives, with its
architecture, system, processors, memory, GPUs, the runners it offers and
the limits each enforces. On the machine,
`sudo paapeos-agent --dir /var/lib/paapeos-agent status` (the directory of
the table above) says whether it works and what it holds.

## 5. Give it the labels a profile trusts

What the machine said of itself (`--label zone=attic` is `self.zone`) is
never trusted by a policy. When a profile requires a label (say, only
machines labelled `trust=builds` run builds), an operator gives it:

```sh
paapeos pool label 3 trust=builds
```

## Variations

- **An Android phone**, without root ([the whole way, with a QR
  code](use-a-phone-as-a-machine.md)): in Termux, with its add-ons
  Termux:Boot and Termux:API and the package `termux-api`, unpack
  `paapeos-agent-<version>-aarch64-linux-android.tar.gz` and run
  `./paapeos-agent install --url https://paapeos.example.org` with the token
  in `PAAPEOS_ENROLMENT_TOKEN`, as above but without `sudo`. It takes tasks
  only of profiles that allow phones, while it is plugged in
  ([what differs](../reference/agent.md#android)).
- **More than one agent per host**, or a test: give each its own `--dir`.
- **Cloned virtual machines** often share the system's id: give each
  `--identity <any unique text>` on `join`, or the second is refused as
  a machine already in the pool.
- **A server with an internal certificate authority**: download it from
  `https://<your server>/trust/house.crt`, compare its SHA-256 fingerprint with
  the one a device already in the house shows (Settings, Certificates), and
  `join --ca paapeos-ca.crt`.
- **Machines that share their scratch storage** (an NFS export, say):
  give them the same `--storage-group`, so its free space counts once.
- **Fewer attempts at once**: `join --max-tasks 2`.
- **Join again** with a new token from the same directory: the credential
  it holds proves the machine, which keeps its id and its drain; its
  operator labels must be given again. If the directory, and so the
  credential, was lost, make the token for the machine
  (`paapeos pool enroll --machine <id>`), or remove the machine first: a
  plain token never takes over a machine already in the pool.
- **GPUs the agent cannot detect** (on Windows and macOS, or not NVIDIA's
  on Linux): declare them, `join --gpu id=0,name="Example GPU",vendor=amd,memory=16GiB`.
  Only NVIDIA GPUs on Linux are found by themselves.

## Take a machine out

```sh
paapeos pool drain 3     # finishes what it runs, takes nothing new
paapeos pool remove 3    # revokes its credential
```

Then, on the machine, `sudo paapeos-agent uninstall --purge` removes the
service, its binary, its directory (with the credential) and its account;
without `--purge` the directory and the account stay, for a later
`install`. What a removed machine was running becomes
uncertain and follows its lease; see
[the pool and its scheduler](../explanation/pool-and-scheduler.md#when-things-fail).

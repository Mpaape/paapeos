# Installing paapeOS on each system

Every way of installing paapeOS, one table per program: what to run, what it
installs, how to remove it. They all install the same binaries from the same
release; none has a feature the others lack. Why these forms, and what the
one line checks: [ADR 43](../adr/0043-installers.md).

## The agent: a machine joins the pool

The usual way is **the line of the enrolment page**: an operator creates an
enrolment token on `/pool/enrol` (or `paapeos pool enroll`), and the page
shows, under the token, the line for Linux, macOS and Windows, already
filled in with the server's address, the token and the checksum of the
script. Paste it on the machine. The token is valid once, for one machine,
15 minutes by default; it goes in the environment, never in an argument.

| System | What to run | What it installs | How to remove it |
|---|---|---|---|
| Linux, any distribution with systemd or OpenRC (`x86_64`, `aarch64`) | the Linux line of the enrolment page, in a terminal, as a user who may use `sudo` | `/usr/local/bin/paapeos-agent`; the account `paapeos-agent`; `/var/lib/paapeos-agent` (mode 700); `paapeos-agent.service` or `/etc/init.d/paapeos-agent`, enabled and started; the machine joined | the same line with `--uninstall` in place of the token and `--url` (below) |
| macOS (Intel, Apple silicon) | the macOS line of the enrolment page, in Terminal, as an administrator | `/usr/local/bin/paapeos-agent`; the hidden account `_paapeos-agent`; `/Library/Application Support/paapeos-agent`; `/Library/LaunchDaemons/paapeos-agent.plist`, loaded; the machine joined | the same line with `--uninstall` |
| Windows (`x64`; on Arm the `x64` agent runs through emulation) | the Windows line of the enrolment page, in a PowerShell opened **as administrator** | `C:\Program Files\paapeOS\paapeos-agent.exe`; the service `paapeos-agent`, run as `NT SERVICE\paapeos-agent`; `C:\ProgramData\paapeos-agent`; the machine joined | the same line with `-Uninstall` |
| Android 7 and later (`aarch64`), in Termux, without root ([how-to](../how-to/use-a-phone-as-a-machine.md)) | the line of the page the phone's QR code opens (`paapeos pool enroll --phone`), in Termux | `$PREFIX/bin/paapeos-agent`; `~/.termux/boot/paapeos-agent`; the agent's directory; the machine joined, the agent not started | the same line with `--uninstall` |
| Windows, with the MSI | `msiexec /i paapeos-agent-<version>-x86_64.msi`, then, as administrator, `paapeos-agent install --url <server>` with `PAAPEOS_ENROLMENT_TOKEN` set | `paapeos-agent.exe` and `paapeos.exe` in `C:\Program Files\paapeOS`, on the system's `PATH`; the service once `install` ran | *Apps and features*, or `msiexec /x paapeos-agent-<version>-x86_64.msi`: it runs `paapeos-agent uninstall --purge` first |
| Windows, with winget | the release's `paapeOS.Agent*.yaml`, once submitted to winget-pkgs: `winget install paapeOS.Agent`; then `paapeos-agent install` as with the MSI | the MSI | `winget uninstall paapeOS.Agent` |
| Debian, Ubuntu | `apt install ./paapeos-agent_<version>_<arch>.deb` ([how-to](../how-to/install-on-debian.md#a-machine-of-the-pool)) | `/usr/bin/paapeos-agent`, the account, its directory, `paapeos-agent.service` (not started until the machine joined) | `apt purge paapeos-agent` |
| Fedora, RHEL and their families (Rocky, Alma) | `dnf install ./paapeos-agent-<version>-1.<arch>.rpm`, then join as for Debian | as for Debian | `dnf remove paapeos-agent` (the directory goes too; the account stays) |
| Debian, Ubuntu, Fedora, RHEL families, from the package repository (published from the first release signed with the project's key) | [add the repository](../how-to/install-on-debian.md#from-the-package-repository), then `apt install paapeos-agent` or `dnf install paapeos-agent` | as the package above; upgrades come with the system's own | `apt purge paapeos-agent` or `dnf remove paapeos-agent` |
| macOS or Linux, with Homebrew | `brew tap mpaape/paapeos https://github.com/Mpaape/paapeos`, `brew trust mpaape/paapeos`, then `brew install mpaape/paapeos/paapeos-agent`, then `sudo paapeos-agent install --url <server>` | the agent in Homebrew's prefix; the service once `install` ran | `sudo paapeos-agent uninstall --purge`, then `brew uninstall paapeos-agent` |
| Any, by hand | the archive of the release, checked ([verify a release](../how-to/verify-a-release.md)), then `paapeos-agent install` ([enrol a machine](../how-to/enroll-a-machine.md)) | as the lines | `paapeos-agent uninstall --purge` |
| Linux with systemd: an agent that upgrades itself (releases after 0.13.0) | `sudo paapeos-agent install --upgrades patch` (or `minor`, `any`), where the machine's owner allows it ([Upgrades](agent.md#upgrades)) | `paapeos-agent-upgrade.path` and `.service`, which take only a newer release signed by the project | `sudo paapeos-agent install --upgrades off` |

### The lines

As the enrolment page writes them, for a server at
`https://paapeos.example.org`; `<sha256>` is the checksum of the script the
server serves, `<token>` the enrolment token.

Linux (macOS: `shasum -a 256 -c` in place of `sha256sum -c`):

```sh
 f=$(mktemp) && curl --proto '=https' -fsSL -o "$f" 'https://paapeos.example.org/install' && echo '<sha256>  '"$f" | sha256sum -c && PAAPEOS_ENROLMENT_TOKEN='<token>' sh "$f" --url 'https://paapeos.example.org'; rm -f "$f"
```

Android (Termux): the Linux line. The page `/pool/phone` gives it, with the
token its own script takes from the address.

The Linux and macOS lines begin with one space and contain the enrolment
token. bash omits such lines from its history when
`HISTCONTROL=ignorespace` is set; zsh does so with
`setopt HIST_IGNORE_SPACE`. If a line has already been saved, remove its
entry with `history -d <number>` in bash or remove it from `$HISTFILE` in
zsh. `history -c` (bash) or `fc -p` (zsh) clears the current history instead.

Windows PowerShell, as administrator:

```powershell
& { $ErrorActionPreference = 'Stop'; [Net.ServicePointManager]::SecurityProtocol = [Net.ServicePointManager]::SecurityProtocol -bor 3072; $d = Join-Path $env:ProgramFiles ('paapeOS-install-' + [guid]::NewGuid()); New-Item -ItemType Directory $d | Out-Null; try { $f = Join-Path $d 'install.ps1'; Invoke-WebRequest -UseBasicParsing -Uri 'https://paapeos.example.org/install.ps1' -OutFile $f; if ((Get-FileHash -Algorithm SHA256 $f).Hash -ne '<sha256>') { throw 'paapeos-install: the script does not match its checksum' }; $env:PAAPEOS_ENROLMENT_TOKEN = '<token>'; powershell -NoProfile -ExecutionPolicy Bypass -File $f -Url 'https://paapeos.example.org' } finally { Remove-Item Env:\PAAPEOS_ENROLMENT_TOKEN -ErrorAction SilentlyContinue; Remove-Item -Recurse -Force $d -ErrorAction SilentlyContinue } }
```

The Windows line saves, checks and runs the script in a directory of its
own under `C:\Program Files`, where only administrators and the system may
write, and removes it and the token from the session whatever happens; the
script unpacks the agent in such a directory too, closed to all but
Administrators and SYSTEM. A program of the signed-in user, which can write
in `%TEMP%` even when PowerShell is elevated, cannot change either between
the check and the run.

To **remove** the agent, run the same line without the token: on Linux and
macOS end it with `sh "$f" --uninstall; rm -f "$f"`, on Windows put
`powershell -NoProfile -ExecutionPolicy Bypass -File $f -Uninstall` in place
of the token and the `powershell` call that follows it.
It takes away the service, the binary, the agent's directory (with its
credential and its log) and its account. The machine stays in the pool's
list until an operator removes it (`paapeos pool remove <id>`).

### What the scripts take

| Script | Arguments | Environment |
|---|---|---|
| `/install` (`sh`) | `--url <server>`; `--uninstall`; `--dry-run` (prints the plan, changes nothing, needs no root); anything else goes to `paapeos-agent install` (`--label zone=attic`, `--name`, `--gpu`, ...) | `PAAPEOS_ENROLMENT_TOKEN`, kept through `sudo`; on Android no `sudo`, and `uname -o` says which it is |
| `/install.ps1` (PowerShell) | `-Url <server>`; `-Uninstall`; `-DryRun`; anything else goes to `paapeos-agent install` | `PAAPEOS_ENROLMENT_TOKEN` |

Each refuses, changing nothing, when it does not know the system or the
processor, when it cannot become root or is not administrator, when the
archive is not the one the release signed, or when the copy names no release
(a script is only valid as a server serves it). Exit codes are those of
`paapeos-agent`; `1` is the script's own refusal.

### What the server needs

The pool on (`[pool] enabled = true`) and `[pool.install]` left on (the
default); see [configuration](configuration.md#poolinstall). The first time a
script is asked for, the server reads the release's `SHA256SUMS` and
`SHA256SUMS.sigstore.json` and checks the signature; until that works,
`/install` answers `503` with the reason and the enrolment page says why
there is no line. Without internet access, point `releases` at a mirror of
the release files (`<releases>/v<version>/...`).

The lines use `[server] public_url` when it is configured. Otherwise the
page uses the request's `Host` and `X-Forwarded-Proto`, falling back to
`http` when the proxy does not send that header. A line whose address starts
with `http://` is marked on the page as **plain HTTP without TLS**: the
network can read its token. Set `public_url` to the HTTPS address machines
use whenever there is one.

## The server and the command

| System | What to run | What it installs | How to remove it |
|---|---|---|---|
| Debian, Ubuntu | `apt install ./paapeos-server_<version>_<arch>.deb ./paapeos_<version>_<arch>.deb` | `paaped` as `paapeos.service`, `/etc/paapeos/config.toml`; the `paapeos` command, its manual pages and completions | `apt purge paapeos-server paapeos` |
| Fedora, RHEL and their families | `dnf install ./paapeos-server-<version>-1.<arch>.rpm ./paapeos-<version>-1.<arch>.rpm` | as for Debian | `dnf remove paapeos-server paapeos` (an edited configuration is kept as `config.toml.rpmsave`) |
| Any Linux, macOS, Windows | the static binary (`paaped-<arch>`, or the archive of `paapeos`), then `sudo paaped install` | `paaped` as a service of the system ([run with systemd](../how-to/run-with-systemd.md)) | `sudo paaped uninstall --purge` |
| A container | `ghcr.io/<owner>/paapeos:<version>` ([Compose](../tutorials/first-deploy-compose.md), [Kubernetes](../tutorials/first-deploy-kubernetes.md)) | the image | remove the deployment |
| Debian, Ubuntu, Fedora, RHEL families, from the package repository (published from the first release signed with the project's key) | [add the repository](../how-to/install-on-debian.md#from-the-package-repository), then `apt install paapeos paapeos-server` or `dnf install paapeos paapeos-server` | as the packages above; upgrades come with the system's own | `apt purge` or `dnf remove` as above |
| macOS or Linux, with Homebrew | `brew tap mpaape/paapeos https://github.com/Mpaape/paapeos`, `brew trust mpaape/paapeos`, then `brew install mpaape/paapeos/paapeos` | the command, its manual pages and completions | `brew uninstall paapeos` |

The Debian and RPM `paapeos-server` packages start with token sign-in, not
open authentication. On the first install each creates
`/etc/paapeos/operator.token` if it is missing: 64 random hexadecimal
characters, mode `0600`, owned by root. Reinstalling never replaces it. Read
it as root to sign in, for example with
`paapeos --url http://127.0.0.1:8080 --token-file /etc/paapeos/operator.token status`.
systemd gives the service its own credential copy; the root-only file is not
readable by other local users.

The repository is its own Homebrew tap: the formulas are in `Formula/`, and
`brew upgrade` brings the release they name. Homebrew asks you to trust a tap
that is not its own before it installs from it.

## The desktop client

The files are in the releases after 0.13.0, and none is signed by Microsoft or
Apple ([how-to](../how-to/run-the-desktop-client.md#download-and-install-it)).

| System | What to run | What it installs | How to remove it |
|---|---|---|---|
| Windows 10 and 11 (`x86_64`) | the installer `paapeos-desktop-<version>-x86_64.msi` | the program in `C:\Program Files\paapeOS Desktop` and **paapeOS** in the Start menu | *Apps and features*, or `msiexec /x paapeos-desktop-<version>-x86_64.msi`, after signing the device out |
| Windows, with winget | the release's `paapeOS.Desktop*.yaml`, once submitted to winget-pkgs: `winget install paapeOS.Desktop` | the MSI | `winget uninstall paapeOS.Desktop` |
| Windows, macOS, or Linux on x86-64 with glibc 2.35 and WebKitGTK 4.1, by hand | the archive `paapeos-desktop-<version>-<target>.zip` or `.tar.gz`, checked, then `paapeos-desktop install` | the program where you put it, and a menu entry for you alone | `paapeos-desktop uninstall`, then delete the program |
| macOS, with Homebrew (once a release's `paapeos-desktop.rb` is in `Formula/`) | `brew tap mpaape/paapeos https://github.com/Mpaape/paapeos`, `brew trust mpaape/paapeos`, then `brew install mpaape/paapeos/paapeos-desktop`, then `paapeos-desktop install` | the program in Homebrew's prefix, and `~/Applications/paapeOS.app` | `paapeos-desktop uninstall`, then `brew uninstall paapeos-desktop` |

## The Android client

| System | What to run | What it installs | How to remove it |
|---|---|---|---|
| Android 9 or later, 64 bits | open the release's `paapeos-android-<version>-arm64-v8a.apk` on the phone (`-x86_64.apk` for Intel and AMD) ([how-to](../how-to/install-android-client.md)) | the application paapeOS | as any application; its sign-in goes too |

## The television

| System | What to run | What it installs | How to remove it |
|---|---|---|---|
| Android TV 8 or later | `adb install` with the release's `paapeos-android-tv-<version>.apk` ([how-to](../how-to/try-the-tv-prototype.md#on-a-television-with-android-tv)) | the application paapeOS, which asks for the server's address | as any application; its sign-in goes too |
| Samsung (Tizen 6 or later) | `paapeos tv pack --server <address>`, which takes the release's `paapeos-tv-module-<version>.zip`, then sign and install with your own certificate ([how-to](../how-to/try-the-tv-prototype.md#on-a-samsung-television)) | the application paapeOS, for the television the certificate names | as any application; its sign-in goes too |

## Not yet

Planned separately (ADR 43), and not done by this release:

- a signed macOS package (`.pkg`): it needs a paid Apple developer account,
  which the project's owner would have to buy;
- paapeOS in winget's own catalogue: submitting the release's manifests to
  winget-pkgs is a pull request from a person's account, which a maintainer
  opens;
- code-signing certificates for the Windows and macOS programs: the project's
  owner would have to buy them; until then the systems warn, and the signed
  `SHA256SUMS` is what proves the files;
- an agent that upgrades itself on macOS, Windows or OpenRC: it has to be
  written ([ADR 53](../adr/0053-agent-upgrades.md)); with systemd it does.

# 51. Phones as machines: the agent built for Android, under a terminal app

Date: 2026-12-22. Status: proposed.

## Context

An old phone has processors, memory and a battery of its own, and lies in a
drawer ([issue 70](https://github.com/Mpaape/paapeos/issues/70)). The pool
already knows what a phone is and when it must rest (`[pool.power]`, the
`phones` of a profile). What is missing is an agent that runs on one.

Android is Linux underneath, but not the Linux the released agent expects.
There is no `/etc/resolv.conf`, so the static musl program finds no name.
An app may not read `/proc/stat`, other apps' processes or most of `/sys`.
There is no service manager a person can use without root, and no id of the
installation an app may read. A terminal app, Termux, gives an app's sandbox
a shell, packages, a program that reads the battery (Termux:API) and scripts
that run when the phone starts (Termux:Boot).

## Decision

**The agent is built for Android itself** (`aarch64-linux-android`, with the
NDK), and released next to the others. It is linked to the system's own C
library, so names resolve as they do for every app. TLS roots are compiled
in, as everywhere.

**It runs under Termux, without root, and runs plain programs only.** No
container engine is looked for.

**`android` is a system of its own** in the pool, not a kind of `linux`: a
Linux program does not run there. A machine on Android is a phone, whatever
its agent says, so only tasks of a profile that allows phones go there, also
when a task names no system.

**What the system hides is said, not guessed.** Processors are counted by
what the agent may use. When the load of the machine cannot be read, free
processor time is all of it less what the agent's own tasks use, and the
reference says so. The battery comes from `termux-battery-status`; without
it the phone says nothing of its power, and `[pool.power]` gives it no work.

**`paapeos-agent install` writes one file**, `~/.termux/boot/paapeos-agent`,
which holds a wake lock and runs the agent in the foreground, and joins.
`uninstall` removes it. The identity is made once and kept in `state.toml`.

## Consequences

- A phone joins with the same command and token as any machine, and comes
  back after a restart as the same machine.
- Deleting Termux's data deletes the identity: the phone then joins as
  another machine, and an operator removes the old one.
- Android 12 and later may end the processes an app starts, wake lock or
  not. The attempt is then lost like that of any machine that goes away, and
  its task runs again as its retry rule says.
- The server must know the system `android`: an older one refuses the
  registration.
- CI needs the NDK to build one more program. Nothing of the agent is tried
  on a telephone by CI; its parsers and files are tested on every system.

## Alternatives

- **The static Linux program with a resolver of its own** (`hickory-resolver`).
  One build less, but a second way to resolve names in every agent, which
  ignores the phone's private DNS and VPN. It stays the way out if the
  system's resolver ever fails there.
- **An Android application that holds the agent.** It could use a foreground
  service, but Android does not let an application of a current target run
  programs it did not ship, which is all the agent does.
- **A Linux on the phone, in a container or instead of Android.** The agent
  for Linux works there as it is; it needs root or an unlocked phone.

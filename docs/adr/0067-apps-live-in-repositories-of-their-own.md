# 67. Apps live in repositories of their own

Date: 2026-12-23. Status: proposed.

## Context

An app is a program of its own that speaks the app protocol (ADR 14), and
the public contract (ADR 21) is what it may build against. Nothing said where
its source lives, how it is released or what it may ask of paapeOS. The
first app started from `paapeos app new` outside this repository had to add
by hand the licence, the toolchain, the rules of the repository, the
changelog, the lints and a workflow of checks before it could be worked on,
and had nothing to release it with.

## Decision

1. An app is developed, versioned and released in its own repository, and
   joins paapeOS only through the public contract of ADR 21.
2. The kit of an app is the SDK, `paapeos-app-sdk`, taken by the tag of a
   release of paapeOS. Publishing it to a registry of crates is a later
   decision of the project's owner.
3. `paapeos app new` gives a repository everything it needs to check and
   release itself without a paapeOS server: the program and its manifest,
   the licence, the toolchain, the rules, the changelog, the checks, the
   release with the app's index, a container file and an example of running
   it. `--bare` gives the program alone.
4. An app publishes its own index (`paapeos app index`), and a house adds
   it as one more source (ADR 59).
5. When an app needs what the contract lacks, the contract gets a neutral
   addition that any app may use, never a special case for one app. The
   core never names an app.
6. Nothing of a house goes into an app's repository either: where the app
   runs and its secret are given at install.

## Consequences

- An app is written and released at its own pace; paapeOS is released
  without it, and reviews nothing of it.
- The kit moves with the releases of paapeOS: an app takes a new version by
  changing the tag, and what it can use is what that release has. What a
  generated repository downloads is the command of that same release.
- A test of this repository (`app_sdk_end_to_end.rs`) runs the `run:` steps
  of `ci.yml` and of the release job, as the generated files have them, with a
  local directory in the place of GitHub. What needs GitHub or the network (the
  actions, the downloads, the cross compiled programs, the container image) is
  proven only by a repository made from them.
- A repository made earlier keeps the files it was given; nothing rewrites
  them.
- A house trusts whoever serves an app's index (ADR 59): nobody signs it.
- An index in a private repository cannot be read: paapeOS sends no
  credential.

## Alternatives

- **Apps inside this repository.** Rejected: every app would be released
  with paapeOS, its failures would fail the project's checks, and an app of
  one house would be in a public repository.
- **A registry of apps run by the project.** Rejected: something to host,
  moderate and keep up, when a static file beside each app's releases says
  the same (ADR 59).
- **Git submodules.** Rejected: this repository would name every app and
  follow its history, the tie that the public contract is there to avoid.

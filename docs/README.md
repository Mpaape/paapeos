# paapeOS documentation

The documentation follows [Diátaxis](https://diataxis.fr): tutorials to
learn, how-to guides to get something done, reference to look things up,
and explanation to understand. The API of each crate is in its rustdoc
(`cargo doc --workspace --no-deps --open`); each crate's README is also its
crate documentation.

**New here?** Read [the core in one page](explanation/the-core-in-one-page.md) ([português](explanation/the-core-in-one-page.pt-BR.md)) before building a feature, and [build a client app](how-to/build-a-client-app.md) ([português](how-to/build-a-client-app.pt-BR.md)) before building a phone or desktop front end.

## Tutorials: learn by doing

- [Your first paapeOS with Docker Compose](tutorials/first-deploy-compose.md)
- [Your first paapeOS on Kubernetes](tutorials/first-deploy-kubernetes.md)
- [Your first adapter](tutorials/first-adapter.md)
- [Add a machine to the pool and run your first task](tutorials/add-a-machine-to-the-pool.md)
- [Install your first app](tutorials/install-an-app.md)
- [Send your first message](tutorials/send-your-first-message.md)
- [Sign in with an identity provider](tutorials/sign-in-with-an-identity-provider.md) (OpenID Connect single sign-on)

## How-to guides: get something done

- [Add a service](how-to/add-a-service.md)
- [Change settings from paapeOS](how-to/change-settings-from-paapeos.md): services, DNS and the interface, over a read-only file
- [Sign in with Google](how-to/sign-in-with-google.md): people sign in with the account they have, each listed by its address
- [Manage people](how-to/manage-people.md): add people, let their devices in, choose what they see, link their accounts, from Settings
- [Turn on token sign-in](how-to/enable-token-login.md)
- [Stay signed in on your devices](how-to/stay-signed-in.md), and see or revoke them
- [Sign in for the first time](how-to/sign-in-for-the-first-time.md) on a new server, with a command on the server and no token
- [Sign in on a new device](how-to/sign-in-on-a-new-device.md) by approving it from one already signed in
- [Give a program its own credential](how-to/give-a-program-its-own-credential.md): a name in the audit log, revoked at once
- [Sign in to your apps with paapeOS](how-to/sign-in-to-apps-with-paapeos.md): Hangar, Forgejo and Vaultwarden, with a code of an authenticator app, and what to do when paapeOS is stopped
- [Put the apps paapeOS lists behind the same provider](how-to/put-apps-behind-the-same-provider.md): their own OpenID Connect, or forward authentication
- [Allow the restart action](how-to/allow-restart.md)
- [See and run the lab's network services](how-to/see-and-run-network-services.md): DNS filters, ways in from outside, firewalls
- [Let the network measure itself](how-to/measure-the-network.md): where each device is joined, with nothing declared; how to read it and turn it off
- [Trust the server's certificate](how-to/trust-the-house.md): certificates without warnings, an authority limited to the local names, trusting it on each device
- [Keep services in the house](how-to/keep-services-in-the-house.md): what reaches each service, opening one on purpose, applying a reach
- [Enrol a machine in the pool](how-to/enroll-a-machine.md) on Linux, macOS and Windows
- [Use a phone as a machine](how-to/use-a-phone-as-a-machine.md): an Android phone, enrolled from a QR code, and how to look after it
- [Run a task on the pool](how-to/run-a-task.md)
- [Build Rust code with the pool](how-to/build-with-the-pool.md), with a shared compiler cache
- [Use Kubernetes nodes as machines of the pool](how-to/use-kubernetes-nodes-as-machines.md)
- [Connect an agent over MCP](how-to/connect-an-agent-mcp.md)
- [Build an app served over HTTP](how-to/build-an-http-app.md)
- [Write an app from zero](how-to/write-an-app-from-zero.md): in Rust, on the app SDK, outside this repository
- [Publish an app from your own repository](how-to/publish-an-app-from-your-own-repository.md): tag, release, the app's index and installing from it
- [Follow events and notifications](how-to/follow-events-and-notifications.md)
- [Install or build the native Android client](how-to/install-android-client.md)
- [Open videos in an application](how-to/open-videos-in-an-application.md) on the person's own device
- [Watch on another device](how-to/watch-on-another-device.md): send a title from the phone or the computer to the television
- [Build a client app](how-to/build-a-client-app.md) for Android, desktop, Windows or Linux ([português](how-to/build-a-client-app.pt-BR.md))
- [Run paapeOS as a desktop application](how-to/run-the-desktop-client.md) on Linux, Windows and macOS: the shell in its own window, signed in by approval, services in windows of their own
- [Put paapeOS on a television](how-to/try-the-tv-prototype.md): Android TV or Samsung, from a release, or built and packed by you
- [Set up personal sections](how-to/set-up-personal-sections.md): finance, health, library and news, with who may see them
- [Give users access](how-to/open-the-household-to-its-people.md): each member's own messages, photos and decks, the smart home and the games, with buttons
- [Read the failures people report](how-to/read-reports.md): what a report holds, where operators read it, solving one and opening an issue
- [Play games](how-to/play-games.md): a RomM library with each person's saves, gaming computers woken and streamed with Sunshine and Moonlight, and what is still to be proved
- [Set up e-mail, push and webhooks](how-to/set-up-communications.md): routes, quiet hours, digests, dead and uncertain deliveries
- [Set up files](how-to/set-up-files.md): each person's folders and the shared ones, from a folder of the machine or an SMB 3 share, read only
- [Follow your projects](how-to/follow-your-projects.md): roadmaps, tasks, pull requests and releases read from GitHub, Forgejo or Gitea, with what waits for you on top
- [Keep the lab patched](how-to/keep-the-lab-patched.md): newer versions and vulnerabilities, fixed at night or once a month, put back when worse
- [Install apps from an index](how-to/install-apps-from-an-index.md): add one, see what it offers, install and update from it, publish your own
- [Offer programs to your devices](how-to/offer-programs-to-devices.md): the Android client kept by your server, updated when you say
- [Set up the Studio](how-to/set-up-the-studio.md): each person's photos, image generation, video jobs and game builds on the machine pool
- [Build a native widget](how-to/build-a-native-widget.md) ([português](how-to/build-a-native-widget.pt-BR.md))
- [Use the command line and terminal interface](how-to/use-the-cli.md) on Linux, macOS and Windows
- [Make the terminal yours](how-to/make-the-terminal-yours.md): themes, prompt, keys and short names for bash and zsh
- [Install paapeOS on a phone as an app](how-to/install-as-app.md)
- [Install on Debian and Ubuntu](how-to/install-on-debian.md) with packages: the command, the server, the agent; [every other system](reference/install.md)
- [Run as a service](how-to/run-with-systemd.md): systemd, OpenRC, launchd or a Windows service, with `paaped install`
- [Install without a registry](how-to/install-offline.md)
- [Update paapeOS](how-to/update.md)
- [Verify a release](how-to/verify-a-release.md): checksums, signatures, SBOM and provenance
- [Publish a release](how-to/publish-a-release.md) (maintainers)

## Reference: look it up

- [Configuration](reference/configuration.md): every key, its type and default
- [Installing on each system](reference/install.md): the one line of the enrolment page, the packages and archives; what each installs and how to remove it
- [HTTP API](reference/api.md): every route, generated from the route catalog and checked by a test
- [MCP](reference/mcp.md): every tool for AI agents
- [Command line](reference/cli.md): every command, option, variable and exit code
- [Command line and terminal parity](reference/cli-tui-parity.md): which command reaches each route
- [Machine pool API](reference/pool-api.md): the pool's routes, bodies, states and the agent's protocol, checked by a test
- [The machine agent](reference/agent.md): `paapeos-agent`, its commands, files and runners
- [Terminal themes](reference/terminal-theme.md): the file, the built-in ones, terminals with few colours
- [Adapters](reference/adapters.md): every kind of service, what it reads, its options
- [Screen blocks](reference/blocks.md): everything a widget can draw
- [Communications](reference/comms.md): messages, deliveries and their states, what each channel sends
- [Projects](reference/projects.md): what is read from a code host, the rules that judge it, limits, caching and rate limits
- [Updates](reference/updates.md): items, version rules, coverage, decisions, runs and what a restart does with them
- [App manifest and app protocol](reference/app-manifest.md): the contract of an installed app, and what an app served over HTTP serves
- [Compatibility](reference/compatibility.md): the public contract, what a release may change, versions and features, the schema

## Explanation: understand

- [The core in one page](explanation/the-core-in-one-page.md) ([português](explanation/the-core-in-one-page.pt-BR.md)): start here; the six things to know and the recipe for an independent feature
- [Architecture](explanation/architecture.md): the hexagon, a request end to end, where a change belongs
- [Widgets and apps](explanation/widgets-and-apps.md): layers and integration levels
- [Services and adapters](explanation/services-and-adapters.md): how paapeOS grows without changing the kernel
- [The modules](explanation/modules.md): the question each answers, its API today and the open programs that can stand behind it
- [UI in blocks](explanation/ui-blocks.md): one screen contract for every front end
- [Security model](explanation/security.md): threat model, tokens, single sign-on, actions and audit
- [How paapeOS keeps the lab patched](explanation/updates.md): three ports, one pure decision, runs that can always be finished
- [Certificates and reach](explanation/certificates-and-reach.md): why warnings matter, two ways to issue, the chicken and the egg, reach declared and observed
- [The pool and its scheduler](explanation/pool-and-scheduler.md): machines, tasks and attempts, how a machine is chosen, what happens when something fails
- [Terminal interface design](explanation/tui-design.md)
- [Use cases](explanation/use-cases.md): the question each module answers
- [Why Rust](explanation/why-rust.md)
- [Architecture decision records](adr/README.md)

## Project

- [Roadmap](roadmap.md)
- [Changelog](../CHANGELOG.md)
- [Contributing](../CONTRIBUTING.md) · [Code of conduct](../CODE_OF_CONDUCT.md) · [Security policy](../SECURITY.md)

The documentation is written in English. The top-level README is also in
[Spanish](../README.es.md) and [Portuguese](../README.pt-BR.md), and the
interface itself speaks all three.

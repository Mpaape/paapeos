# 92. One place each: the shell shows the places of the system

Date: 2026-12-30. Status: proposed; amended by [ADR 94](0094-the-network-measures-itself.md) (a cable may also be
measured), and on 2026-12-31 by [the menu in groups](#the-menu-in-groups-that-a-person-arranges) below, which replaces
the two shelves of rule 1 in what is drawn. Amends [ADR 27](0027-visual-shell.md) (what the home and "All apps" hold) and
[ADR 88](0088-one-figure-a-screen.md) (one more kind of figure). Builds on [ADR 7](0007-service-registry.md),
[ADR 19](0019-screens-are-the-front-end-contract.md) and [ADR 87](0087-the-screen-language-of-an-app.md).

## Context

The shell drew everything the server knows as an icon of the same size: each section, each service of the registry,
each link, each address a cluster has, each shared folder, and each page of the devices. On a server with a common set
of programs that is sixty icons in alphabetical order, where the money of a person stands between two copies of a
monitoring program. Nobody opens most of them: they work behind something else that is on the same list.

The network was told in five places. Infrastructure, the topology, Network, Networking and Monitoring each had a window,
and to learn why a machine did not answer a person went from one to the next. The topology in the shell was two
tables, with the volumes and the DNS names of the whole server in one list.

## Decision

**An icon is a place of the system. Everything else is inside a place, and the search finds all of it.**

1. **Three shelves, by kind.** What is used every day: media, code, each declared section and each installed app.
   The system: the network, storage, security, the vault, agents, models, tasks, updates, settings. The tools: every
   service of the registry and every link, in one folder, behind one entry. The rule is in
   `paapeos_core::shell::launcher` and asks what a thing is. It names no product, and no list of names is kept.
2. **An operator may say otherwise.** `place` on a service or a link is `everyday`, `system`, `tools` or `hidden`. It
   is in the file, in Settings, in the command line and in the catalog of actions, as every option of a service is.
3. **One thing, one icon.** A section that would only name its one app is that app, under the name of the section. A
   section that shows something of its own holds its one app. A link with the address or the name of a service, or of
   an installed app, is that service or app, and the search finds it by the name of the link too. The address counts
   with its path: behind one name a proxy may keep many programs. Two addresses that a cluster gives of one name are one
   link. Two services with one name say which they are, by their machine or their id.
   When an installed app has a site of its own behind the server's sign-in (an entry of `[forward_auth.apps]` names it
   with `app`, [ADR 85](0085-forward-authentication.md)), a link or a service with a `place` at that entry's host is the
   app too, and the operator's word wins over the manifest: the app stands where `place` says, also out of a section that
   would hold it, `hidden` included, and its icon opens the site. The icon keeps the figure and the first number of the
   app's own screen. A link at that host without a `place` changes nothing: an address that is known says where a thing
   answers, not where a person wants it. Of several pages at that host the app is the one with the shortest path, and the
   others are links of their own. A name is less than an address: a link called as the app is, and put with a `place` at
   another host than the app's, is another program, and says its host beside its name. Who is told of the site is who the
   rule of the app lets in, whatever a rule of the link says, because the sign-in asks the app's. The site opens as any other does: in a new tab of a browser, in a window of
   its own in the applications for a computer and a phone. It is not put in a frame of the shell. That would need the
   shell to let other hosts in, and each application to let itself be framed, which ends their protection against
   a page drawn over them.
4. **What is a part stands in its whole.** A source of files is a folder inside the files, a section that the server adds
   by itself when a source is configured and nobody declared it: no folder is an icon. The devices and the approval
   of one are in the settings. Films and series, and the requests, are in the media, which leads to them.
5. **The network is one place with five tabs**: the map, the machines, the addresses, the connection and the alerts.
   Each shows one screen that was already there, so each fact is told once, and the API, the terminal and the agents
   read the same screens as before. What two programs report of one thing (a machine that both measure, an alert that a
   pair keeps) is told once too, by the first of the configuration. An address from before is the address of its tab: `/infra/topology`, `/infra`,
   `/network`, `/networking`, `/monitoring`. In the shell the module opens its tab, in the one window.
6. **The map is a figure** (`map`): the things, what each is joined to, how, and what runs on it. It is filled from what
   is known: the inventory, the pool, the monitoring, the clusters, the leases, and the services with `runs_on` or at an
   address a machine holds. A cable is one that was declared or that a neighbour reported by LLDP. A machine whose
   cable nobody told hangs from the router by a dashed line, and the list says how many there are. Nothing is guessed.

   **What runs where is found, not written** (added on 2026-12-30). The address of each service and link is followed to
   the machine: a name or an address of a cluster to its service and the pods behind it, a host to the ingress or the
   route of a proxy that is read, an address of a machine to who holds it in the inventory, the pool or the cluster. It
   is read again every few seconds, from the lists the topology reads already, so a pod that moved is on its new machine
   and two replicas are on two. The rules are in `paapeos_core::whereabouts`, which names no product. A proxy that
   answers for a host is not the machine of what is behind it: when nobody tells where it leads, the machine is not
   known, and that is what is said. What an operator wrote in `runs_on` stays a word. When it names another machine than
   the one found, what was found is shown, and Settings > Services says the difference, there alone. Where a cluster's
   service without a selector sends is in a list that the shipped role does not grant: it is asked for only when the
   operator grants it and says so (`options.endpoints`).

   **An icon opens the front door** (added on 2026-12-30). The address in the configuration is the one this server asks,
   and may be one that only a cluster reaches. What opens is, in this order: the host of the entry of
   `[forward_auth.apps]` that names it, the host of an ingress or of a proxy's route that leads to the same program, its
   own address when a browser reaches it, and else its page in paapeOS. A host that leads to several programs by the
   path, where the proxy does not tell which, is the door of none. Neither is a route of some paths alone.

   **What contradicts itself is not known** (added on 2026-12-30). Two programs may share a pod, or the address of a
   machine: they are told apart by the port, and by the container that declares it. An ingress may stay behind when its
   program moves: when the name servers send its host to another machine that is known, or another proxy sends the same
   host there, the ingress is not believed. A name that shares its address with others, or that is resolved while a
   proxy does not answer, may lead to a proxy that nobody reads, so the machine at that address is not said to run it.
   While a cluster does not answer, a name that another one has too may be its own, unless this server runs in the
   other. The answer is then that it is not known: a wrong machine costs more than none.

   **The machines are told to whom they are shown** (added on 2026-12-30). A member whom a rule lets open a service is
   given its address, and no machine, unless a rule lets them read the machines or the cluster.
7. **What is missing is said with the way to it.** Without a machine there is no drawing: the screen says which sources
   fill it, and leads to enrolling a machine and to the services. With some, the list ends with what the map lacks: a
   router, the machine of a service, a cable.
8. **What a person arranged by hand stays.** An app in the dock, moved to a group or put in an order is where they put
   it, whatever its shelf. A group of a part of the network that they renamed or filled stays a group. Of the others,
   the network takes the first place that one of its parts had on their pages.

## The menu in groups that a person arranges

Added on 2026-12-31. Two shelves told a person what a thing is to the system: of every day, or a part of it. A person
looks for a thing by what they came to do, and the long shelf of the system held the network between the models and
the vault. Nothing could be taken out of the menu, only off the home, and the order was nobody's to change.

1. **Few groups, by what a person comes to do, each place once.** Media, Files, Personal, Work, Network and security,
   System, in this order. The rule is `paapeos_core::shell::launcher::Area` and asks what a thing is: its module, what
   its section shows, which of the sections the system knows by their id it is (the updates, the projects, the files,
   the games, the devices of a home). It names no product. A section or an app
   that says no more of itself is a person's own. `place` (rule 2) still says whether a program is a place at all, and
   which dock it is of; the group follows from what it is.
2. **The media are what plays and what obtains.** The program that plays the libraries and the ones that follow what is
   missing stand beside the media, each with the word of what it does, and are not in the folder of the tools as well.
   Which they are is read from what a service is for (`media`; `wanted`), where a browser reaches it. What only serves
   them (a download client, an indexer, subtitles) stays a tool. paapeOS has no request application and no player of
   its own in the menu.
3. **A module is turned off, and on.** Off, it is out of the menu, of the search and of the home (the dock, the home of
   a phone, the glasses), with what is a part of it: the tabs of the network with the network, the tools with their
   folder. On, it is back where it was. It is each person's own choice, kept with their arrangement
   (`arrangement.menu`), and changes nothing for anybody else: what nobody may see is still decided by the roles and by
   `[interface]`. The settings are never off, since the way back is there.
4. **The order is the person's, by touch.** The groups and the places in a group go up and down by a button each, and a
   place goes to another group by a list of the system: no gesture is needed, so a finger, a keyboard and a reader of
   the screen do the same. What they did not move stays in the order of the system, after what they moved.
5. **One place to arrange it, in the menu.** *Organize*, in the menu itself, shows every group with every place and a
   switch each. Settings leads there and keeps no second list. *Restore* gives the order of the system again.
6. **One order everywhere, and the same at each opening.** The rule and what a person kept are in the core
   (`paapeos_core::shell::menu`), and the server serves the result for the caller (`GET /api/v1/menu`): the
   groups, their names, the places and which are off. No front end has an order of its own. The visual shell draws it,
   and the applications for a computer and for a phone open that same shell. The dock and the home of a phone have the
   places of every day in the order of the menu. The terminal interface puts its tabs in that order, says the group of
   each in its list, and leaves out those turned off; `paapeos sections` lists the menu. Nothing in the order depends
   on what answers, on what is stopped or on the order a registry lists its services in: a place does not move between
   two openings.
7. **A television shows what is done on a television.** Its bar is the part of the menu that is watched and played:
   it reads `GET /api/v1/menu` at its start and shows its own places that are on, in the order the person gave them.
   A server from before the menu keeps the bar as it was.

What a person had arranged before is as it was: the dock, the groups of their own on the home, what they took off the
home. A document without `menu` arranged nothing of it, and is kept without it.

Consequences of this amendment:

- The launcher has no entries that lead to each shelf, and no shelf: `Shelf` is what an operator's `place` says.
- `Arrangement` has `menu`; the API has `GET /api/v1/menu`; the client has `menu()`.
- The television's bar is read from `GET /api/v1/menu` at its start: its own places that the answer has on, in the
  order of the answer, with this television at the end. A server from before the menu keeps the fixed bar.

A member, who is not shown the lab, has no folder of the tools: the services that a rule grants them are what they use,
and stand among the things of every day.

What fails behind a place marks its group, although the program is not an icon there, and the ring of the home still
counts each thing it watches.

## Consequences

- The launcher of a server with sixty things has about twenty icons in two shelves, and one entry for the rest.
- A program that a person opens every day by its own page needs one line from the operator, or one choice in its menu: the dock,
  or a group.
- `App`, `ServiceInfo`, `ServiceEntry` and `AppEntry` have a member `place`, `Target` has `network`, and `Figure` has
  `map`. A client that does not know them reads the rest: a figure of an unknown kind is not drawn, and the list under
  it is the same content.
- Two modules changed their names, to say what a person does with them: Tasks was Machine pool, and Models was Machine
  learning. Their addresses and their slugs are the same.
- The terminal still lists the modules of the network apart. It reads their screens, not the place.
- A module that is added says its shelf in one `match`, and a test fails when it does not.

## Alternatives

- **A list of the products that are tools.** It would be out of date with each new adapter, and paapeOS would know
  names that only an adapter may know.
- **To let each person hide what they do not want.** They already may, sixty times. The first day is what people see.
- **A summary as the first tab of the network.** It would tell again the counts and the alerts of the other tabs. The
  map says them beside the drawing.
- **To take the machine from `runs_on` alone.** It is out of date with the first pod that moves, and most services had
  none that names a machine.
- **To grant the shipped role the endpoints of every service.** Few clusters have a service without a selector, and the
  role says what paapeOS may read of everybody's.
- **To redirect the old addresses to new ones.** Nothing would be gained: each address already names one tab.
- **To draw the whole topology.** The graph of a small server has more than a hundred things, most of them volumes and
  names. It is still on the page of the map, one layer at a time, and in the API.

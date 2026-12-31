# 92. One place each: the shell shows the places of the system

Date: 2026-12-30. Status: proposed; amended by [ADR 94](0094-the-network-measures-itself.md) (a cable may also be
measured). Amends [ADR 27](0027-visual-shell.md) (what the home and "All apps" hold) and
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

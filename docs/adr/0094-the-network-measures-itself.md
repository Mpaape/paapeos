# 94. The network measures itself: where each device is joined, with nothing declared

Date: 2026-12-30. Status: proposed. Amends [ADR 92](0092-one-place-each.md), point 6 (what a cable on the map is), and
[ADR 39](0039-topology.md) (one more source of relations). Builds on [ADR 9](0009-machine-pool-and-scheduler.md) and
[ADR 10](0010-agent-protocol.md).

## Context

The map drew a cable when somebody declared it or when a switch reported its neighbours by LLDP. In a home the switches
are plain ones that report nothing, and things move: a computer goes to another room, a printer is replaced. What was
declared is then wrong, and most of it was never declared. Everything else hung from the router by a dashed line.

A plain switch leaves a trace. It stores a frame before it passes it on, so it adds the time the frame takes on the next
cable, which grows with the size of the frame. The growth of the round-trip time with the size is what sending costs one
machine, plus what answering costs the other, plus the switches between them. The first two are free unknowns, one pair a
machine: only sums in which they cancel say where anything is, and those sums are what the distances of a tree obey.

The method was tried on a real network of two switches and a router, twice on one day, the second time with measurements
made to refute the first. The separation held. Several sentences that a map would have built on it did not: "the same
switch", a number of switches, "with a cable". What follows is what was left standing.

## Decision

1. **The machines of the pool measure, the server gives the turns, the core decides.** An agent reports where it stands
   (its interface, its gateway) and whom it has met, from the system's own tables. The server names one machine at a time
   and the devices to time. `paapeos_core::detect` reads the times as data, with no clock and no network, and is tested
   with recorded and invented measurements, wrong and missing ones too. The server measures as well when it stands on
   the network itself.
2. **A relation is reported, declared, measured or not known.** What a machine says of its own interface, and what
   equipment reports, wins over timing. A declared cable stays on the drawing, with a note that the measurement agrees. When
   the measurement contradicts it, over three pooled rounds, the drawing follows the measurement and the list says since
   when. Nothing has to be declared.
3. **The words say no more than was measured.**
   - Two devices are *joined at the same point*, or are not. Never "on the same switch".
   - Beside that sentence stands always what is not seen: a switch that serves one device alone or only devices that do
     not measure, and a cable faster than 1 Gb/s between two switches.
   - No number of cables or of switches is given, nor "at least".
   - A point where branches meet has no invented name. It is a *switch detected* only when something that stores and
     forwards surely parts it from the router; otherwise it is a *meeting point*: a switch, or the router's own ports.
   - The router is a device on a branch of a point, never the point.
   - From outside, "has a cable" and "has none" are only *likely*. What a machine says of its own interface is sure.
   - A device that is gone "has not answered since", and is not said to be absent for good.
4. **Nothing is said before three rounds are pooled**, nor when the times do not agree with a tree, nor of two devices
   that a missing measurement could hide something between. The reason is said in its place. An edge of the tree carries
   4 µs of error that more rounds do not take away: that much was seen on a real network.
5. **A change needs three new rounds.** A round that asks for another tree is not averaged with the others. Three new ones
   are pooled; when they still ask for it, they take the place of the old. What moved is told once, as the event
   `device_moved`: what becomes sure of that device in the days after is written into the same move. What only a computer that is off now could see is still known for a week.
6. **It is light, on the server's own network, and can be turned off.** Under 100 packets a second, one machine at a time. A
   round every ten minutes while the network is new or something moved, then every six hours; between them three small
   echoes to each device every ten minutes, to know who is there. The server's own network is the one where the server
   answers at an address of that network. Another is measured only when `[network] measure_networks` names it. `[network]
   measure = false`, also in Settings, sends nothing and forgets what was measured.
7. **No privilege.** An unprivileged ICMP socket on Linux, the system's own echo function on Windows, the system's table
   of neighbours. No raw socket, no captured traffic, no address swept: only devices the machines have met are timed.
8. **What is kept of a device** is its addresses, the name it announces, the kinds of its services and when it last
   answered. There is no history of when it was there, and nothing of it leaves the server.
9. **Whoever is on the network changes what is said of their own device, and of no other.** A device may answer late on
   purpose and so stand where it likes, announce any name, and fill the tables of the machines with addresses nobody
   answers at. So:
   - A device that answers each machine in a way of its own, by a fault or on purpose, agrees with no tree. When the
     others agree with one without it, it alone is left out, with that as its reason. The switches that were found stay.
     While it is left out, the others are said to be apart where that is sure and never together: it might have told two
     of them apart.
   - A device that answers as if it stood half way along an edge cuts it in two, neither half sure. Two edges in a row
     that are sure together are read as one, and what stands between them is not placed.
   - A name that a device announces is never taken for a machine of the pool.
   - An address in a table is timed after every device that ever answered, and asks for no round until it answers.
   - At most 256 devices of a network are kept. One that never answered makes room first, then one that is gone.
   - An address is of the device that was met there last.

   Whoever answers in the place of another device, by taking its address, has the network itself: no map tells that.

A machine does not measure from inside a virtual machine or a container with a network of its own, on Wi-Fi, on its battery,
or when it is a phone.

## Consequences

- Two enrolled machines with a cable on one network are enough for a map with places; more make it surer. With one, the map
  says who is there and not where.
- A side of the network with no measuring machine is not told apart: its devices fall on the nearest point the others
  see, also when a switch serves them. The sentence about what is not seen says so. On the network the method was tried
  on, with the one machine of the router's side left out, the router and a television were read at the point of the
  four machines of the other switch.
- Two switches joined at 10 Gb/s are read as one point. No timing repairs that. A switch that reports LLDP, or a declared
  cable, does.
- A device that only pretends to be elsewhere is drawn there, and is told once as moved: its place is its own word.
- At most 16 devices with a cable are placed on one network: each one more doubles the work of the fit. The machines
  that measure come first, and the list says which were left out.
- A heartbeat may carry up to some hundred kilobytes, once a round.
- `Join` has `measured` and `What` has `point`, `printer`, `media`, `console` and `phone`. A client that does not know them
  draws a cable and a machine.

## Alternatives

- **SNMP and LLDP alone.** They tell the exact port, and a plain switch speaks neither. They still win where they are.
- **Frames with forged source addresses**, as Microsoft's LLTD does. It finds plain switches exactly. It needs raw
  sockets and a privilege on every machine, and writes into the tables of the switches.
- **To group by address, by maker or by round-trip time.** An address says nothing of a cable, and a busy machine three
  switches nearer answers later than an idle one far away.
- **To say "same switch" and be right most of the time.** With a fast cable between two switches it is wrong nearly every
  time, and nobody reading the map could tell.
- **To ask the person.** They may still declare any cable. A map that waits for it is empty.

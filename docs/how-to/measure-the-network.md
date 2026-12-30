# Let the network measure itself

The map of the network shows where each device is joined without anything being
declared: the machines of the pool time small echoes to the devices around them,
and the server works out which of them share a meeting point. This page says what it
needs, how to read it, and how to turn it off. Why it works, and what it cannot see:
[ADR 94](../adr/0094-the-network-measures-itself.md).

## What it needs

- [The machine pool](../reference/configuration.md#pool) on, and **two or more machines** that
  [joined it](enroll-a-machine.md), run Linux or Windows, and are on the server's network
  **by cable**. A third makes the map surer, above all one on another switch than the first two.
- On Linux, the agent's account allowed to send echoes: its group inside
  `net.ipv4.ping_group_range`. Most systems allow everybody. To see and to allow it:

  ```sh
  sysctl net.ipv4.ping_group_range      # "0 2147483647" allows every group; "1 0" none
  echo 'net.ipv4.ping_group_range = 0 2147483647' | sudo tee /etc/sysctl.d/60-ping.conf
  sudo sysctl --system
  ```

Nothing else: no root, no open port, nothing to install on the other devices.

A machine is asked nothing when it is a virtual machine, runs in a container without the
host's network, is on Wi-Fi, is a phone, or is on its battery. The server itself
measures too when it runs on a machine of the network, and not in a container.

A machine is on the server's network when it reaches the server at an address that answers
on that network. The nodes of a cluster that reach the server at the cluster's own
load-balancer address do not see that address answer there. They are asked once a machine
outside the cluster, on the same network, has been; or at once when
[`measure_networks`](#measure-another-network) names their network.

## What you see, and when

| After | The map shows |
|---|---|
| About ten minutes | Who is on the network, by name when the device announces one |
| About half an hour (three rounds) | Where each device with a cable is joined, when it is sure |
| An hour (six rounds) | Most of what was not sure yet |

Then it measures every six hours, or sooner when a device appears, comes back or seems to
have moved. Who answers is asked every ten minutes.

On the drawing a whole thin line is **measured** and a dashed one is **not known**. A
**switch detected** is something that stores and forwards between its devices and the
router. A **meeting point** may be a switch or the ports of the router: from the
outside they look the same. The router hangs on a branch of a point for the same reason.

The table **Found on the network** says it in words, device by device: **measured**, **not known**
or **does not answer**. Open a row to read what it is joined with, or the reason when its place is
not known:

| It says | What to do |
|---|---|
| Not known yet: 2 of 3 rounds measured | Wait: a round comes every ten minutes |
| Not known: no measuring point on its side | Enrol a machine that is joined near it |
| Not known: the device does not answer the measurement | Its firewall drops echoes, as Windows does by default. It is still listed |
| Not known: it has no cable to measure, or answers too slowly | Nothing: a device on Wi-Fi has no place to measure |
| Not known: the measurements do not agree with each other | That device answers each machine in a way of its own: it is very busy or loses packets. The switches that were found stay, by dashed lines, until it answers as the others do. When every device says so, look at the measuring machines |
| Declared; the measurement disagrees since … | Look at the cable, then correct or remove it in `[[topology.links]]` |

Three things are never seen: a switch that serves one device alone, a switch that serves only
devices that do not measure (enrol a machine on it, and it is seen), and two switches joined
faster than 1 Gb/s, which look like one point. To show them,
[declare the cable](../reference/configuration.md#topologylinks): it stays on the map beside
what was measured.

A device without a program stands where its answers put it, under the name it announces: both
are its own word. The names of the enrolled machines are the server's.

## Be told when something moves

Something that is joined elsewhere is told once, as an event of the topic `attention`:
[subscribe to it](follow-events-and-notifications.md) in the notification centre, or
[send it on](set-up-communications.md).

## Measure another network

Only the network the server is on is measured. For the network of machines you enrolled
elsewhere, name it:

```toml
[network]
measure_networks = ["198.51.100.0/24"]
```

## Turn it off

In **Settings, Network and DNS**, or:

```sh
paapeos settings network --measure off
```

or in the configuration file:

```toml
[network]
measure = false
```

Nothing is sent from then on, and what was measured is erased.

# paapeos-probe

What the map of the network is measured with (ADR 94), for the machine agent
and for the server when it stands on the network itself.

- `look` says where the machine stands (the interface of its default route,
  its gateway) and whom it has met, from the system's own tables. It sends
  nothing.
- `measure` carries out one turn the server gave: echoes of eight sizes to one
  device at a time, each after a small one that wakes both ends, under a
  hundred packets a second.

It measures from Linux and Windows. It asks for no privilege: no raw socket,
no capability, no captured traffic. On Linux the account's group must be in
`net.ipv4.ping_group_range`, as it is on most systems; otherwise the turn says
that it is not.

What the times mean is not decided here: `paapeos_core::detect` does, from
measurements given as data.

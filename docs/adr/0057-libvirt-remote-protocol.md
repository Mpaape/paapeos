# 57. Virtual machines of libvirt, read with a small client of our own

Date: 2026-12-22. Status: proposed.

## Context

A machine that runs virtual machines under libvirt has one interface that
says which exist and what each is doing: the remote protocol of libvirt's
own daemon. There is no HTTP API to read. libvirt's command line and its C
library speak that protocol, over a Unix socket on the same machine or over
TLS from another one.

What is ready-made does not fit:

- `virt` 0.5.0 binds the C library. It is LGPL-2.1, which `deny.toml`
  refuses, and paapeOS ships static binaries that carry no C library.
- `libvirt-rpc` 0.1.12 speaks the protocol, and is LGPL-2.1 too.
- `libvirt-pure` 0.1.1 has a licence that fits (MIT or Apache-2.0), but it
  compiles only on Unix, prints to the standard error output, waits for ever
  for the answer to a request that could not be sent, and opens the
  connection for writing.

What paapeOS needs is small: the host's name, version and memory, the list
of virtual machines and the state of each. That is nine procedures of more
than four hundred.

## Decision

The adapter `libvirt` carries its own client of the remote protocol, for
those nine procedures and no other.

- **Messages.** The framing (a length, six words of header, a body) is ours.
  The body is XDR, encoded by `libvirt-xdr` 0.1.1 (MIT or Apache-2.0, no
  `unsafe`). It was checked for the three shapes that are easy to get wrong:
  `char[32]`, where each character takes four bytes; a UUID, sixteen bytes
  with no length; and an optional string. The tests compare whole messages
  byte for byte, so a new version of the crate that changes one is found.
- **Read-only, twice.** The connection is opened with the read-only flag, and
  the local socket is the read-only one. The client has no procedure that
  changes anything, so no option can turn one on.
- **Two transports.** The local socket, on Unix. From anywhere, TLS with a
  client certificate: after the handshake the server sends one byte that says
  it accepts the certificate, and nothing is asked before it arrives. TCP
  without TLS, which libvirt can also listen on, is refused.
- **Signing in.** None, or polkit, which the daemon settles by itself with
  the identity of the process at the other end of the socket. SASL is
  answered with a sentence that says it is not supported.
- **Bounded.** One time limit covers a whole reading, from the connection to
  the last answer. A message above 4 MiB is refused before memory is set
  aside for it.
- **One connection per reading.** It is closed when the reading ends: no
  state is kept, and a daemon that restarted needs no recovery.

## Consequences

The adapter builds and is tested on every system, and from Windows or macOS
it reads another machine over TLS. No C library and no refused licence come
in.

The numbers and shapes of nine procedures are ours to keep. libvirt promises
that the ones published do not change, so the cost is in the first version,
not in following theirs. `libvirt-xdr` has one author and few users; if it is
abandoned, the shapes used here are about eighty lines to write.

Host names in certificates are checked as browsers do, against the subject
alternative names. A server certificate that carries its name only in the
common name, as old guides make them, is refused.

A SASL-only server cannot be read. Starting or stopping a virtual machine
would need another decision, and a connection that can write.

## Alternatives

- **Run `virsh` and read its output.** It needs libvirt's client installed
  beside paapeOS, and its text is made for people.
- **Use `libvirt-pure` and repair it upstream.** Every one of the four
  problems is in the part we would use; what is left is the framing, which is
  short.
- **Read the Prometheus exporter only.** It already feeds the topology map,
  but it needs one more program on each host and does not list a machine it
  does not export.
- **Reach the socket over SSH**, as libvirt's own client can. It would need a
  shell account on the host, which is more than reading asks for.

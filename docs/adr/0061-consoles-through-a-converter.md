# 61. Consoles through a video converter

Date: 2026-12-23. Status: proposed.

## Context

Older consoles reach a television through a video converter that keeps one
profile a console. The converters people build and buy most run an open
firmware with a small web page: choosing a console means opening that page,
choosing its slot, loading it, and then finding the right input with the
television's remote ([issue 120](https://github.com/Mpaape/paapeos/issues/120)).

The device is a microcontroller. Its web server has **no sign-in and no
TLS**: whoever reaches the address controls it. It keeps one command at a
time, answers before it carries the command out, toggles most options instead
of setting them, and says what it is doing only over a web socket, about once
a second.

## Decision

**A port, and what it may not do.** `VideoConverter` reads the state (slot,
resolution, scan lines, filters), makes one change, and puts a state back.
The adapter does only what the firmware's source shows, and its head comment
says where. It never saves to a slot, resets, restarts, or touches the
device's network.

**Only a private address.** An address that is not loopback, RFC 1918,
link-local or unique local is refused when the service is built. A host name
is accepted only while every address it resolves to is private. It is resolved
at the start and again for each use, and the connection goes to the address
that was checked, so a name that later points elsewhere is not followed. A
name that does not resolve at the start does not stop the server: it is judged
when it is used. Redirects are never followed and the environment's proxy is
not used. This keeps paapeOS from being the way an open device is controlled
across the internet; it does not protect the device from its own network, and
the reference says so.

**Nothing unchecked is sent.** A slot comes from the configuration, a
resolution and a filter from the adapter's own list. An option is toggled only
after reading that it is not already as asked, and every command is waited for
in the state before the next one.

**What is put back.** The state is read before a change and kept. When the
change fails, even half-way, the slot, the resolution, the scan lines and the
filters are made again as they were, and the failure says what went wrong and
whether that worked. What the state does not show cannot be put back: with no
picture, which resolution had been chosen for later is not known, so changing
the resolution is refused then. A change runs to its end when whoever asked
has gone, and one converter has one change at a time; another is refused.

**Who.** Reading is for whoever is shown the section `games`. The three
actions (`consoles_select`, `consoles_set`, `consoles_restore`) are an
operator's, limited and audited as the smart home's are.

**Where.** A console is chosen beside the other games, on the television too,
with the same action and the same rights. The settings are on a page of the
converter, `/games/converters/{id}`: it offers only what the converter would do
now, says why when that is not the case, and asks before each change, since the
picture changes for whoever is watching.

**The television's input is named, not switched.** The owner writes which
input the converter is on, and the answer of choosing a console says it.

## Consequences

A console is chosen where the other games are, and the change is audited,
which the converter's own page never is. The person still presses one key on
the television's remote.

Each action takes a few seconds, since the device confirms once a second.
Whoever changes the converter on its own page during those seconds may see it
put back. A slot saved without a profile for the console's signal loads the
firmware's default, and nothing tells paapeOS so.

A converter reached only through a public address cannot be used.

## Alternatives

- **Accept any address with a warning.** A warning does not close an open
  device, and paapeOS would send commands to a stranger's address after a
  mistake in the configuration or in a DNS record.
- **Accept only addresses, no names.** Simpler, but the firmware announces
  itself by a name and the house's DHCP may move it.
- **Embed the converter's page.** It would hand the whole device, its reset
  and its network settings included, to whoever sees the section, unaudited.
- **Switch the television's input from its application.** It depends on each
  television's own interface and was not tried on a real one here; it can be
  added without changing this port.

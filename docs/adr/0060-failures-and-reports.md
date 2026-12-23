# 60. One way to say what went wrong, and reports that stay in the house

Date: 2026-12-23. Status: proposed.

## Context

Each client said a failure in its own way: "Could not load this." in the
shell, an HTTP status or a library's sentence elsewhere. A person could not
tell a server that is off from a page they may not open, had nothing to do
about either, and had nothing to quote to whoever looks after the house. And
whoever looks after it never hears of a failure nobody mentions.

## Decision

**One model for every client**, in `paapeos_core::failure`. There are eight
kinds: the server does not answer (`unreachable`), it takes too long
(`slow`), the device must sign in again (`sign_in`), the person may not
(`refused`), it is not there (`missing`), a service behind paapeOS does not
answer (`service`), the answer makes no sense to the client (`unreadable`)
and paapeOS itself failed (`inside`). The core says which kind an HTTP status
is, what a person can do about each kind, which action comes first, and which
kinds may pass by themselves. The sentences are in the locales.

A client does not copy those rules: `GET /api/v1/failures` answers them in
the caller's language, public like the sign-in page, and a client keeps the
answer for when the server is what fails. A client that cannot rely on having
asked once carries the same sentences in its own code.

**A failure is drawn the same way everywhere**: what happened, one sentence
on what to do, the actions with the first in front, a code, and what the
machine said behind **Details**. A kind that may pass is asked again after 5
seconds, 10, then every 30, and the place comes back by itself. A place with
nothing in it, and one that is slow to come, are quiet lines: they are not
failures.

**The code** (`W-SVC-502`) is the client's letter, the kind's three letters
and the HTTP status, `000` when nothing answered. It is for quoting and for
telling whether two failures are the same one, not for a person to
understand. The letters are W (browser), D (desktop), P (phone), T
(television) and C (command line and terminal).

**A report** holds the client and its version, the system, the place of the
application (`home`, `requests`), the code, the time, the last ten places
visited and a note of up to 500 characters. It never holds a secret, an
address, a host name, a path or a title. `Report::cleaned` enforces it: a
field with a form of its own is kept only when it has that form, and the rest
goes through `scrub`, which removes whatever it is unsure of. A test puts
each of those things in every field.

A report goes **only to the person's own server**, when the person sends it,
after seeing exactly what it holds. Nothing is sent to the project by itself,
by a client or by the server.

**Storage and bounds.** The server cleans a report again, refuses one over the
bounds (ten steps, 500 characters of note, 200 bytes in any other field) and
throttles each person as their actions are. Reports live in the state store as
`reports/<key>/<id>`, where the key is the code and the place and the id sorts
by time, and `reports-solved/<key>` marks a failure solved. At most 500 are
kept, for 30 days, the oldest going first, pruned when one is stored. The first
report of a key tells the roster's operators once through the notification
centre. Operators alone read them, not even the sender their own, and no name
is kept beyond what the server's request log holds. The address of a new issue
is written by the server and opened only by the operator's browser; it holds no
note.

**The clients of a computer and a phone** share one mapping from an error of
the HTTP client to a kind, in `paapeos-client`. The desktop and the phone draw
the same page from it before the shell opens. There only the server itself is
asked, so a `502` or `503` comes from what stands in front of it and counts as
`unreachable`. The proxy that draws the shell in those two applications marks
the answer it makes when the server gave none, so that the shell says the same.
The terminal quotes a server that explains a refusal in its own words, and
otherwise says the same sentences, with its own on what to do, since a command
does not try again by itself.

**A program that ends by itself** leaves a report of its own, with
`ended`: the file and line of paapeOS's source, from the crate's folder on. A
panic hook writes it, with the version, the system, the time and the last ten
places, in a buffer of fixed size, and then lets the usual message through. The
panic's message is never kept: it may hold a title or an address. Its code is
the kind `inside` with no status (`D-APP-000`), which nothing else has. The
next start offers it; declining deletes it. A report the server did not answer
is kept and offered in the same way, one for each application. The terminal
keeps its last failure too, since a command has no page to report from, and
sends it only through `paapeos report`.

## Consequences

- A new kind, or a status that changes kind, is one change in the core.
- `scrub` also removes harmless words that look like an address or a secret.
  It cannot recognise a title a person types in a note without quotes; that
  is why the report is shown before it is sent.
- A browser that never reached the server has no sentences yet, and shows the
  shell's one line until it does.
- This decision comes with the model, the routes, the shell's report and the
  operators' page; the television's screen, the pages of the desktop and the
  phone, the terminal's messages and the reports of panics came after it.
- A crash that is not a panic of Rust (the system's web view, a signal, the
  system ending the application for memory) leaves nothing. Nor does a panic
  that stops a task in the background while the program goes on.
- Two applications that see the same failure have codes with different first
  letters, so they are two lines, one for each application.

## Alternatives

- **The rules in each client.** They would differ within a release or two,
  and the same failure would have several names.
- **The server's error text alone.** It is written for whoever runs the
  server, and there is none when the server is off.
- **A crash-reporting service.** It would send what happens in a house
  outside it.
- **`human-panic`** for programs that end by themselves: it writes the panic's
  message and a backtrace to the system's temporary folder, in place of the
  usual message, and offers nothing at the next start. Crates that write a dump
  of the memory (`minidumper`) keep far more than a report may hold.
- **Refusing a report that holds something private**, in place of cleaning
  it: the person would lose the report and not know why.

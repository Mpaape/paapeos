# Read the failures people report

When a window of the shell cannot open, it shows a code and, under it,
**Report**. The person sees everything that would be sent (the application,
its version, the system, the place, the code, the time and the names of the
last ten windows opened), may add a line of their own, and sends it to **your
server**. Nothing is sent to the project. The television has the same
**Report**, without a line of one's own.

## From the other applications

- **The desktop and the phone**, on the page that says the server could not be
  used: **Report**, when the server answers and accepts the device.
- **The television**, on its own screen of a failure.
- **The terminal**: a command that fails says what happened, what to do and a
  code such as `C-SVC-502`, and `--verbose` adds the cause. The last failure
  that is not a refusal is kept on that computer. `paapeos report` shows it,
  asks, and sends it; `--note TEXT` adds a line of yours, `--yes` does not ask
  and `--discard` throws it away. In `paapeos tui`, `Enter` on a module that
  could not be loaded shows the same.

**When an application ends by itself**, the desktop, the phone and
`paapeos tui` leave a small file on the device: the version, the system, the
time, the last ten places and the file and line of paapeOS's own source where
it stopped. Never the message, which may hold anything. The next start says so
and offers it as a report; declining deletes the file. A report your server did
not answer waits in the same way, one for each application. Nothing is ever
sent by itself.

They wait in the application's private folder on a phone, in `reports` of the
desktop client's data folder, and in `paapeos` of your state directory for the
terminal ([`--state-dir`](../reference/cli.md)).

## Read and solve them

Sign in as an operator and open **Settings, Reports**. Reports of the same
code in the same place are one line: how many, when the last one came, the
versions and systems, what people wrote, and:

- **Solved** puts the line aside. A later report of the same failure opens it
  again. It is audited as `reports.solve`.
- **Open an issue** is a link to a new issue of the project's repository, with
  the code, the application, the place, the versions, the systems, the count and
  where the application ended by itself already written. It opens in your own browser. Read it first: nothing is
  sent to the project until you press Submit there. What people wrote is not in
  it.

The first report of a code and place puts a notification in the centre of
every operator of the house (the bell). Operators known only to an identity
provider are not in the house's roster and are not notified.

From the command line, `paapeos settings open reports` shows the same list and
`paapeos actions run reports_solve key=W-SVC-502@media` marks one solved. The
routes are in [the API reference](../reference/api.md).

## What is kept

The server cleans every report again, whatever the application did: an
address, a host name, a path, a secret or a quoted title becomes `[removed]`,
and no name is kept. A title typed without quotes cannot be recognised, which
is why the person sees a report before sending it.

At most 500 reports are kept, for 30 days; the oldest go first. They are in
the server's state file, so a copy of that file holds them too.

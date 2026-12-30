# How to manage people, their devices and accounts

Add the people of the house, choose what each one sees, let their phone in,
link them to their own folders and inbox, and remove them, all from
**Settings → People**, without editing `config.toml` and without handing
anyone a token ([ADR 44](../adr/0044-people-in-settings.md)).

You need an operator's session or token, and `[state] path` set (devices are
remembered there). Only an operator person may read the roster here; a viewer
(or a viewer program credential) can read general settings but not the people,
their account links, who may use what, or the `people.*` and `access.*`
history keys. Every change below, but
letting a device in and signing
one out, is a change of settings: it can be tried first, it is in the audit
log, and **Settings → History** goes back over it.

## Add a person

1. Open **Settings → People** (`/settings/people`, or Settings in the
   shell). Each person is one line: name, role, devices, and where they
   come from (a token of the file, the file, or changed here).
2. Under **Add a person**, give their name (what everything records them as;
   it never changes), a display name if you like, and a role:
   - **member**: sees only what is shown to the household;
   - **viewer**: reads every module;
   - **operator**: reads and acts.
3. Keep **Then: Test, change nothing**, send it, then send it again with
   **Save and apply**.

```sh
paapeos people add ana --role member --display "Ana" --test
paapeos people add ana --role member --display "Ana"
```

The person holds no token. They sign in with their account at the identity
provider, or by a device you let in for them.

## Let them sign in with the identity provider

With [single sign-on](../reference/configuration.md#authoidc) on, the form has
**Accounts at** the provider: the addresses of this person's accounts there, one
per line. Signing in at the provider with one of them is signing in as this
person, with the role you gave them
([ADR 84](../adr/0084-provider-accounts-belong-to-people.md)).

```sh
paapeos people add bo --role member --account bo@example.org
paapeos people accounts ana ana@example.org        # exactly these
```

- Adding an address asks you to confirm that it is you, when you signed in more
  than five minutes ago. **Confirm that it is you** leads to the page that asks
  for your password, a proof at the provider or your token; with none of them,
  choose **Approve from the server** there and run the line it shows. Then send
  the form again.
  The command asks for nothing more.
- The provider must say that it verified the address. The first sign-in links
  the account; the person's page then says **Linked on** and the date, and
  until then **Not used yet**.
- From then on that account signs in by this address and no other does. When it
  was replaced at the provider, press **Unlink**: the address stays, and the
  next sign-in links the new account.

  ```sh
  paapeos people accounts ana --unlink ana@example.org
  ```

- Taking an address out, or unlinking it, ends the sessions opened with it and
  the devices they approved.

## Let their device in

### With an invitation

1. On the home, choose the person with a plus sign in the top bar and then
   **Invite user** (or search for "invite"). Give a name and a role, and press
   **Create invitation**. A name nobody has yet creates the user; somebody who
   exists keeps their role. From **Settings → People**, **Show a QR code for
   their device** (`/device/invite?for=<name>`) does the same for that person.
2. For a **member**, send the link, or show its QR code. It works once, for 24
   hours. For a **viewer** or an **administrator** there is only the QR code, on
   your screen, for ten minutes.
3. They open it, read their own name and press **Sign in**. The browser stays
   signed in across restarts. On Android the same page downloads the
   application, or opens it.

**Whoever opens it first signs in as that user.** Every administrator is told
when it is used, with **Undo** for a day. While it waits it is listed in the
notifications, with **Cancel invitation**. A restart of the server, or a change
of their role, voids it; so does, for a viewer or an administrator, the end of
the session that made it. It needs `[state] path`, and `[server] public_url` with
HTTPS unless you open it on the server itself.

```sh
paapeos people invite ana            # prints the link and its QR code
```

### With the code their device shows

1. On their phone or computer, open paapeOS, type their name and choose
   **Sign in with another device**. It shows a verification code.
2. On your device, open `/device`: it shows the request, for that person and
   with their role. Type the code their device shows. A name nobody has yet
   creates the person, as a member. Or, for a program that shows a code such as
   `BCDF-GHJK`, from the command line using your personal API token:

   ```sh
   paapeos people invite ana BCDF-GHJK
   ```

3. Their device signs in as them, with their role. A browser stays signed in
   across restarts unless you chose **Today only**.

A person who exists is let in only by an administrator who types the code.

A device that another device let in less than 24 hours ago invites and approves
members only, and changes no other user: use an older one, or wait.

The person receives a notice in their notification centre naming the device
and who admitted it. Their devices are listed on their page, each with **End**; ending one signs
that device out (`paapeos people sign-out <session>`).

## Choose what they see

Their role decides first. Among the sections that name their readers
(`[[sections]]` with `readers`, such as `games` or a finance section), their
page has **Give** and **Take away** for each:

```sh
paapeos people sees ana games files      # exactly these; none takes every one away
```

A section with no readers list follows its audience alone.

## Choose what they may use

Their page lists the services, the installed apps and the links of the
configuration under **What they may use**, with what they get of each and why:
their role, a rule about them, or the household's. **Give** and **Take away**
change one; the forms below choose how far they get: know it is there, open it,
read it, or read and act. A service's own page, in **Settings → Services**,
shows the same the other way round, **Who may use it**, and there you also
choose for the whole household and for agents, and, when the service has
several capabilities, which of them.

```sh
paapeos people access ana                                    # the list
paapeos people access ana --service films --may read --only media
paapeos people access ana --service films --may none         # takes it away
paapeos people access --household --service films --may read
```

To let somebody act on one service without making them an operator, give them
`operate` on it:

```sh
paapeos people access ana --service house --may operate             # switches the lights
paapeos people access ana --service films --may operate --only media  # starts a film on the television
```

They act on that service and on no other, and no other screen opens to them. On
the smart home they switch what `[home] allow` names, never a lock, an alarm or
a door, and a member also needs the home section
([give users access](open-the-household-to-its-people.md)). For an operator,
`read` takes the actions on that service away.

- A service you add in Settings is yours alone until you let others in.
- Something nobody wrote a rule for follows each person's role. The first
  change writes a rule that keeps what each person has at that moment; agents
  are left out until you let them in, and so are people who sign in with the
  identity provider and are not in the list.
- A rule holds for operators too. If you take yourself out, Settings still
  shows the service, and you can give it back to yourself.
- **Let the role decide**, on the service's page, forgets the rule.

paapeOS shows or hides an entry. The service itself decides who gets in at its
own address: somebody who knows the address still reaches it. What the rules
mean is in [the configuration reference](../reference/configuration.md#access).

## Give what the file gives by name

The configuration file may name a user you made in Settings: as a reader of a
folder, in `writers`, in a rule. That gives them nothing, since the name may
have been somebody else's when it was written. **Settings → People**, their
page and the service's list what the file says, with **Give it here** for each
and **Give all of it** on their page.

```sh
paapeos people show ana                     # lists it
paapeos people from-file ana                # gives all of it
```

To stop being told without giving it, take the name out of the file.

## Link their accounts

Their page lists the services that belong to someone or are shared: an
inbox, a photo library, a folder. **Make it theirs** sets the service's
`options.person`; **Share it with them** adds them to `options.readers`;
**Unlink** takes them out. A service
already shared offers only sharing.

```sh
paapeos people link ana photos-ana --as owner
paapeos people link ana family-folder --as reader
paapeos people link ana family-folder --as reader --unlink
```

A service is either one person's or shared, never both: the adapter refuses
the mix, and the screen says so.

## Change or remove someone

- **Rename** changes the display name only: `paapeos people rename ana "Ana Souza"`.
- **Role**: `paapeos people role ana viewer`. Their devices sign in again, and their program credentials and grants end.
- **Remove**: their devices end, a token of the file with their name is
  refused, and they leave every section, account and access rule (an account that named
  only them leaves with them). **Settings → History** brings them back, but
  not their devices, program credentials, or grants. A recycled roster name
  cannot inherit the former person's file token, shell preferences, study
  decks, notifications, subscriptions, or access to services.

From the terminal, pass the version shown by the screen or
`paapeos settings show` to refuse a change made meanwhile, for example
`paapeos people rename ana "Ana Souza" --version 7`; without `--version`, the
current version is read just before acting.

  ```sh
  paapeos people remove ana
  ```

The server is never left without an operator: removing, or taking the role
from, the last operator is refused, and so is removing yourself while no
other operator with a live device or file token exists. An operator who signed
in with an account at the identity provider, and an operator group there, also
give a way in.

## Programs

Agents and other programs have credentials of their own, listed under
**Programs** with their role and last use. Create one on the Programs page
(`/credentials`, linked from there) or:

```sh
paapeos people programs new hermes --kind agent --role viewer
paapeos people programs                  # list
paapeos people programs revoke <id>
```

Its token is shown once, when it is created, and never again.

## What stays in the file

The way people sign in (`[auth] mode`, the tokens themselves, single sign-on)
stays in the file. People who sign in with the identity provider and have no
account in the list get their role from its groups and are not added to it;
their sessions are shown. See [the configuration reference](../reference/configuration.md#people).

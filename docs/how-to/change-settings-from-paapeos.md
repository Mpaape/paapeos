# How to change settings from paapeOS

Change the services, the DNS servers and names, the people, and what the
interface starts from without touching `config.toml`, which may be read only. paapeOS
keeps the change in its own store, lays it over the file, and applies it at
once ([ADR 30](../adr/0030-settings.md)).

You need an operator's token or session. A viewer reads the settings; an
agent's credential reads them, and changes them only if `[settings] agents`
names it.

## Add a service

1. Open **Settings → Services** (`/settings/services`, or Settings in the
   shell). Every service is listed with its state and where it comes from:
   *file* or *changed here*.
2. Under **Add a service**, choose its adapter. The form asks only what
   that adapter reads.
3. Fill it in, keep **Then: Test, change nothing**, and send it. The notice
   says what would change and whether the service answered.
4. Send it again with **Save and apply**. It is served at once, and is
   still there after a restart.

From a terminal:

```sh
paapeos settings service wiki --adapter web --url https://wiki.example.org --test
paapeos settings service wiki --adapter web --url https://wiki.example.org
```

## Move a service that has a credential

A service whose `token_file` (or `ca_file`, or any `*_file` option) is set
keeps its credential only while its address stays. To move it, say again
which file goes with it, or `""` for none:

```sh
paapeos settings service films --url http://192.0.2.21:32400 \
  --token-file /etc/paapeos/plex.token
```

The file must be the one the configuration already gives that service, or
one inside `[settings] files_dir`, which you set in the file:

```toml
[settings]
files_dir = "/etc/paapeos/secrets"
```

paapeOS never takes, stores or shows the secret itself.

## Go back

- **Back to the file's value**, on any value changed here
  (`paapeos settings reset services.films`), forgets that change.
- **Settings → History** lists every version saved; **Go back to this**
  (`paapeos settings restore 3`) saves that version again as a new one.
- Two people saving at once: the second is refused (`conflict`); read the
  settings again and repeat.

## When a change no longer fits the file

If the file changes so that a setting changed here no longer fits (a service
it changes left the file), the server starts without that one and with every
other, logs why, and the settings screens say so. What it was about stays
closed ([what runs instead](../reference/configuration.md#a-change-that-does-not-fit-the-file)).
Change it there, or press **Back to the file's value**; the other settings can
be changed meanwhile. To know before the server starts again,
[check the new file](../reference/configuration.md#checking-a-new-file) with
the settings saved in the server:

```sh
docker exec -i paapeos paaped --check --config - < new.toml
```

If the saved settings cannot be read at all, or who the users are does not fit
the file, the server does not start. With the server stopped:

```sh
paaped --config /etc/paapeos/config.toml settings reset   # forget every change, keep the history
paaped --config /etc/paapeos/config.toml --ignore-settings # start with roster changes only
```

## People

People, their roles, what they see, their devices and their accounts are
changed from **Settings → People** too: see
[how to manage people](manage-people.md).

## What stays in the file

How people sign in (the mode, the tokens themselves, single sign-on), the listen address, the state path, `[http]`, the pool,
installed apps, communications (but which messages go to which channel: see
[how to set up communications](set-up-communications.md#change-the-routes-without-a-restart)), and everything listed in
[the configuration reference](../reference/configuration.md#settings-changed-here)
can only be changed in the file. To turn changes from paapeOS off entirely:

```toml
[settings]
enabled = false
```

# Install apps from an index

An index is one JSON file, on any static host, that lists apps and programs
with their versions and files ([the update index](../reference/update-index.md),
[ADR 59](../adr/0059-updates-of-apps-and-programs.md)). Add the address of
one, see what it offers, install an app from it, and paapeOS tells you when
that index has a newer version of it.

You need an operator's token and the `paapeos` command
([use the command line](use-the-cli.md)), or the updates screen: **Updates**
in the navigation (`/updates`).

## 1. Turn on apps and updates

```toml
[app_platform]
enabled = true

[updates]
enabled = true
apply = true            # to update an app with a button or a command
notify = ["ana"]        # who is told of a newer version, through [comms]
```

Check and restart (`paaped --check`). Without `apply` you can still add an
index, install from it and be told; only updating is off.

## 2. Add an index

```sh
paapeos updates index add https://downloads.example.org/index.json
```

On the updates screen it is the form **Add an index**. The server reads it
now and keeps it only if everything in it checks; otherwise it says what is
wrong and keeps nothing. Adding an index installs nothing.

The server refuses an index whose id is `paapeos` (the project's), and one
whose id another index here has, also when only the address changed: remove
the first one, then add the other.

An index can be named in the configuration file instead
([`[[updates.indexes]]`](../reference/configuration.md#updatesindexes)); it is
then taken out there and not with the command. The project's own index is
`[updates.sources] index = true`.

### What "not signed" means

The project's index is signed: it is believed only when a signed release
lists it. Nobody signs the others, and every screen says **Not signed**
beside them. paapeOS then checks that:

- the index comes from the address you added, over HTTPS;
- each file has the size and the SHA-256 the index gives.

So a file changed on the way, or on another host, is refused. Whoever can
change the index itself can change those sums too, and decides what your apps
become. Add an index only if you trust who serves it.

## 3. See what it offers

```sh
paapeos updates
```

Below the items are the indexes: who signed each, when it was looked at, why
the last look failed if it did, and every entry with its version and the
versions of paapeOS it works with. An entry that does not work with this
server is **held back**, says why, and cannot be installed.

## 4. Install an app

```sh
paapeos updates install home notes
```

`home` is the index's id and `notes` the entry's key. It asks first (`--yes`
does not). On the screen it is the button **Install**.

An app served over HTTP runs somewhere already, and paapeOS must be told
where; the host has to be in `[app_platform] allowed_hosts`. A native app may
need the service it talks to. Both are given with the command, or as
parameters of the action `updates_install`; the button on the screen asks for
neither:

```sh
paapeos updates install home expenses --endpoint http://192.0.2.40:8080
paapeos updates install home shelf --service books
```

The app at that address must answer as the same app; the manifest kept is the
index's. The command prints the app's secret once.

**Nothing is granted to it.** See what it asks for and grant it afterwards:

```sh
paapeos app show expenses
paapeos app update expenses --grant-read machines
```

## 5. Update it

The app is now an item of updates, `app:apps/<index>/<app>`. The server looks
at the index every twelve hours, and at once with `paapeos updates scan`. A
newer version is told once; then it is yours to decide:

```sh
paapeos updates show app:apps/home/notes
paapeos updates apply app:apps/home/notes
paapeos updates skip app:apps/home/notes        # not this version
paapeos updates postpone app:apps/home/notes --days 14
```

It waits for you unless a rule or `paapeos updates auto <item> on` says
otherwise. An update keeps the grants the new manifest still asks for and
gives no others. Of an HTTP app it replaces the manifest; updating the program
that runs at its address is up to you.

If the file is not the one the index lists, the update fails, the item's page
and `paapeos updates runs` give both sums, and the app stays exactly as it
was.

An app is not put back to an earlier version. To return to one, remove the
app and install the old manifest by hand (`paapeos app install --manifest`).

An app only follows the index it came from, at the address it came from. One
you installed by hand is never offered anything by an index, even one that
lists its id: to have it follow the index, remove it and install it from
there.

## Remove an index

```sh
paapeos updates index remove home
```

What was installed from it stays and works, and is offered nothing newer until
the same index is added again at the same address.

## Publish an index of your own

Any host that serves files over HTTPS will do. `paapeos app index` [makes the
index of your own app](../reference/update-index.md#making-the-index-of-your-own-app);
these are the same steps by hand.

1. Put the app's manifest ([app manifest](../reference/app-manifest.md))
   beside the index, with the version in its name: `app-notes-1.0.0.toml`.
2. Take its size and SHA-256:

   ```sh
   wc -c < app-notes-1.0.0.toml
   sha256sum app-notes-1.0.0.toml
   ```

3. Write `index.json`. The entry's `key` is the manifest's `app.id` and its
   `version` the manifest's `app.version`, or the app is refused:

   ```json
   {
     "format": 1,
     "id": "home",
     "name": "Home apps",
     "entries": [
       {
         "key": "notes",
         "kind": "app",
         "name": "Notes",
         "version": "1.0.0",
         "server": { "min": "0.14.0" },
         "files": [
           {
             "platform": "any",
             "url": "app-notes-1.0.0.toml",
             "size": 412,
             "sha256": "00112233445566778899aabbccddeeff00112233445566778899aabbccddeeff"
           }
         ]
       }
     ]
   }
   ```

4. For each new version, upload the new manifest first and the index after it.
   Never change a file under a version already published, nor lower one:
   servers that read the index before refuse the new one and keep what they
   had.

To try it before publishing, serve the directory on the server's own machine
(`python3 -m http.server --bind 127.0.0.1 8000`) and add
`http://127.0.0.1:8000/index.json`: plain HTTP is accepted only there.

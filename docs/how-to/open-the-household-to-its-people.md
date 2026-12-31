# How to give users access

Users sign in as **members** ([ADR 22](../adr/0022-credentials-and-audience.md)):
they see none of the lab, only what you show them. This guide gives each
of them their own messages, photos and study decks, and shows them the
smart home and the games, with buttons to act. The decision behind it is
[ADR 31](../adr/0031-household-people.md).

| Section | Whose | What a member needs |
|---|---|---|
| Messages, photos, study | each person's own | an account linked to them (study needs none) |
| Home, games | shared by all | the section declared for members |

Nobody, an operator included, reads another person's messages, photos or
decks; a person with nothing linked is told it is not set up for them.

## 1. Give each person a member's sign-in

With single sign-on, list their group in `[auth.oidc] member_groups`.
With tokens:

```toml
[[auth.tokens]]
name = "ana"
role = "member"
sha256 = "…"          # paaped token hash
```

`paapeos whoami`, run with their token, prints the name they sign in with.
That name is what the next step uses.

## 2. Link their own accounts

An inbox or a photo library belongs to the person its service names, and
to no one else. The account's key is that person's:

```toml
[[services]]
id = "ana-matrix"
adapter = "matrix"
url = "https://matrix.example.org"
token_file = "/run/secrets/paapeos/matrix-ana"
[services.options]
person = "ana"

[[services]]
id = "ana-photos"
adapter = "immich"
url = "https://photos.example.org"
token_file = "/run/secrets/paapeos/immich-ana"
[services.options]
person = "ana"
```

paapeOS never guesses: `@ana:example.org` or `ana@example.org` in the
product mean nothing to it. A person can have several accounts; an account
belongs to one person.

## 3. Declare the sections

```toml
[[sections]]
id = "messages"
icon = "chat"
order = 16
audience = "member"
names = { en = "Messages", es = "Mensajes", pt = "Mensagens" }

[[sections]]
id = "study"
icon = "study"
order = 18
audience = "member"
names = { en = "Study", es = "Estudio", pt = "Estudo" }

[[sections]]
id = "home"
icon = "home"
order = 14
audience = "member"
names = { en = "Home", es = "Casa", pt = "Casa" }

[[sections]]
id = "games"
icon = "games"
order = 15
audience = "member"
names = { en = "Games", es = "Juegos", pt = "Jogos" }

[sections.readers]
people = ["ana", "bo"]   # only they see the games; viewers named here too
```

Without `audience = "member"`, a section is no section to a member. On
`home` and `games`, `[sections.readers]` narrows who among them sees it.

## 4. Let people switch the lights

Acting on the smart home is an operator's. Name the people who may switch what
`[home] allow` allows:

```toml
[home]
allow = ["light.*", "switch.*", "scene.*", "lock.front_door"]
people = ["ana"]
```

`ana` gets a button on each light, switch and scene. A lock, an alarm or a
door stays an operator's, and its button always asks first.

## 5. Grant services, apps and films

A member sees no service, no link and no film until a rule of access names
them ([ADR 49](../adr/0049-access-to-services.md), [`[access]`](../reference/configuration.md#access)):

```toml
[access.services.films]                 # the media server's id
people = { ana = "read" }               # ana browses and plays it

[access.services.requests]              # the request service's id
people = { ana = "operate" }            # ana asks for titles

[access.services.wiki]
household = "open"                      # everyone signed in opens it

[access.links.family-photos]            # the [[apps]] entry "Family Photos"
household = "open"
```

`read` lists and plays a media server, and searches a request service;
`operate` on a request service also lets her ask for a title, and on a
subtitle manager for a subtitle. With `open`
she has a tile that leads to the product, which still decides by itself who
gets in; with `discover`, a tile with its name and state that opens nothing.
On the home screen a tile joins the member's section whose id or name is the
app's category, and otherwise is under "All apps", among the things of every day.

A television approved from her account has what she has: its menu is the
library, the title search and the diagnosis. Playing needs a device
approved this way, over HTTPS.

## 6. Check

A member who signs in, redeems an invitation or opens the address arrives at
their own first page: the shell when it is on, else the page of the first section
they may open, else their devices. A page of the lab says it is not theirs
and leads back there.

```sh
paaped --check
PAAPEOS_TOKEN=<ana's token> paapeos messages   # her inbox
PAAPEOS_TOKEN=<bo's token> paapeos messages    # "not set up for you"
```

In the browser or the shell (`/shell`), a member sees the sections you
declared for them, with buttons: a conversation opens with "mark read" and
a reply; a deck with "add a card", a review one card at a time, and
"remove", which asks first.

## Programs

An agent reads nobody's own things unless its credential was granted them
by that person: see [give a program its own credential](give-a-program-its-own-credential.md#let-it-read-your-own-messages-photos-or-decks).

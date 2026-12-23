# 48. Direct playback of media through a stream-specific credential

Date: 2026-12-20. Status: proposed, superseded by
[ADR 62](0062-the-house-around-the-players.md) in what it says of the
player's place: this one is now the fallback.

## Context

The media module already reads the names and sizes of libraries, current
playback and requests. It does not enumerate playable items. The television
prototype of [ADR 38](0038-television-client-on-tizen.md) has demonstrated
native HEVC playback, audio and subtitle track selection, HTTP ranges and a
cookie passed to the Samsung decoder on a real television. The decoder does
not need the device's credential or the upstream media service's token.

## Decision

Extend the neutral media read port with optional catalogue and direct-play
operations. A configured service has a stable catalogue source id. A library
and an item have opaque ids and their catalogue is paginated. A provider
resolves the selected item to a media object with a length, content type and
bounded range reader. The first adapter is Plex, using its original movie
and episode parts in supported containers. The upstream token stays in the
adapter, and the adapter accepts only a resolved media part belonging to
the selected library. Existing media providers may continue to offer their
metadata summaries without providing playback.

The use case requires a signed-in reader with the role that grants access
to the media module. An approved device exchanges its existing credential
for a playback authorization. The server generates a random stream id and
a separate random secret, stores the hash of the secret and binds it to the
resolved media and the live device session. The secret is returned in the
body as a stream-specific cookie. Its lifetime is at most four hours, so
one ordinary film can be watched without renewal. Starting another item on
the same device invalidates its preceding authorization. Playback tickets
are held in process memory, bounded in number, and do not survive a restart.

The stream accepts the media cookie independently of ordinary API auth.
It checks the original session on each request and while serving a long
response, and reads the source a bounded piece at a time. HTTP `Range` and
`Content-Range` follow the same rules as the files module (ADR 36), and the
response is private and non-cacheable. The TV checks the relative path it
receives and only sends the cookie to the server's own HTTPS stream endpoint.
With the [Tizen TLS worker](0047-tizen-https.md), the native decoder
receives a second cookie for the loopback listener. On the direct HTTPS
path it receives the stream cookie after opening the media URL. The
device bearer credential and upstream stream URL are never passed to it.

### The catalogue's shape

The flat catalogue (libraries and pages of playable items) is what a player
needs and stays as it is, for the clients that use it. A television draws
shelves of pictures, series with their seasons and what was left unfinished,
which the flat items cannot say. A second, richer reading sits beside it: a
title with its kind, its place in a series, what was watched and the ids of
public databases, and a home composed from the source's own "continue" and
"recently added" and one shelf for each library. It names no product: the
media read port has four more optional operations, and the adapter turns its
server's answers into them.

A picture is served by paapeOS, at one of a few widths, and never by an
address of the media server: such an address would need the server's token in
the client, or a server open to every device. The adapter takes the picture's
path from the item's own answer, holds it to the server's metadata, and asks
the server's resizer for it. Only JPEG, PNG and WebP of at most 2 MiB pass,
and the last 200 are kept in memory for an hour. A television cannot point an
image at a server it reaches with a credential and the house's own
certificate, so the same pictures are also answered in groups, as text.

## Consequences

The client can browse a library and play a file with the system decoder,
keeping the native audio and subtitle tracks. The server proxies its bytes,
so traffic passes through the paapeOS server and streaming depends on both
it and the upstream media server. The original stream is served directly;
the server does not transcode unsupported codecs or containers. The first
slice supports the Samsung player; other media adapters and the Android TV
player can implement the same contract incrementally. The configured transport must
reach the server and verify its HTTPS certificate.

## Alternatives

Returning a Plex URL and its token would make the source credentials visible
to the decoder and client. Passing a permanent paapeOS device credential
to the native player would grant it all the API capabilities of the device.
A separate, scoped playback cookie avoids both and accommodates decoders
that issue several ranges over the same stream.

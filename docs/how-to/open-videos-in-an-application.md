# Open videos in an application

paapeOS does not extract, play or download video. It can hand a video link to
an application the person installed on their device
([ADR 54](../adr/0054-video-links.md)), such as
[NewPipe](https://newpipe.net) on Android.

## Say that the house does it

Add the service to the configuration. It needs no address and no token, and
the server calls nothing:

```toml
[[services]]
id = "videos"
name = "NewPipe"
adapter = "newpipe"
```

Clients then find the capability `video-links` in `GET /api/v1/services`. A
member sees it only where a rule of [`[access]`](../reference/configuration.md#access)
grants the service.

## On a television

| Television | A video link |
|---|---|
| Android TV, with the service above | handed to NewPipe, when it is installed and takes that address; else opened as any other address, by the application the television has for it |
| Android TV, without it | opened by the application the television has for the address |
| Tizen | not available, and the television says so |

Which addresses are video links is what the application's own manifest says.
paapeOS cannot know whether the video played.

Not yet confirmed on a real Android television.

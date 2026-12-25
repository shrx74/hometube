<div align="center">

<img src="assets/hometube.svg" alt="" width="88">

# HomeTube

**A calm desktop app for YouTube.**<br>
No account, no ads, and your library stays on your computer.

[![Release](https://img.shields.io/github/v/release/shrx74/hometube?style=flat-square&label=release&color=ff0033)](https://github.com/shrx74/hometube/releases/latest)
[![Checks](https://img.shields.io/github/actions/workflow/status/shrx74/hometube/checks.yml?branch=main&style=flat-square&label=checks)](https://github.com/shrx74/hometube/actions/workflows/checks.yml)
[![License](https://img.shields.io/github/license/shrx74/hometube?style=flat-square&color=555)](LICENSE)

[Install](#install) · [Features](#features) · [Privacy](#privacy) · [Guide](docs/guide.md)

<br>

<picture>
  <source media="(prefers-color-scheme: light)" srcset="docs/images/home-light.webp">
  <img src="docs/images/home-dark.webp" alt="HomeTube's home page: rows of videos, with subscriptions and playlists at the side" width="100%">
</picture>

</div>

## About

HomeTube gives you YouTube in a window of its own, laid out the way you know it. You don't sign in
anywhere, and there is nothing to set up. Your subscriptions, history and playlists are kept on your
own disk.

Videos come from YouTube directly. If you'd rather have a server in between, HomeTube also works with
[Invidious](https://invidious.io), your own or one you trust.

It is a native app written in Rust, not a website in a window. Videos play through
[mpv](https://mpv.io).

## Features

- **Watch in peace.** SponsorBlock skips the ads inside videos. DeArrow replaces shouting titles.
  Shorts, comments and related videos can each be hidden.
- **Calm mode.** One switch hides everything that wants to keep you watching. HomeTube opens with
  the channels you chose, and can tell you about new videos once a day instead of all day.
- **Tabs and windows.** Open videos, channels and playlists side by side, as in a browser. They come
  back the next time.
- **Subscriptions.** Follow channels without an account, sort them into groups, and hear about new
  videos.
- **Bring your things.** Channels, playlists and watch history from YouTube, FreeTube and others
  [come along](docs/import.md).
- **From the browser.** A [small extension](docs/browser.md) opens YouTube links in HomeTube.
- **Downloads.** Keep videos, playlists, a part of a video or only the sound, in folders of your own.
- **Notes.** Save a video for later and write down why, down to the second.
- **Profiles.** Separate subscriptions, history and settings for everyone who shares the computer.
- **Password.** Keeps your whole library encrypted, and can lock by itself.
- **Your habits.** See what you watch, counted on your computer only. Set daily limits and break
  reminders.
- **Your look.** Light, dark and a dozen themes. Shortcuts can be changed.

<table>
  <tr>
    <td width="50%"><img src="docs/images/watch.webp" alt="A film playing, with more videos beside it"></td>
    <td width="50%"><img src="docs/images/subscriptions.webp" alt="The newest videos of the channels you follow"></td>
  </tr>
  <tr>
    <td width="50%"><img src="docs/images/channel.webp" alt="A channel with its newest videos"></td>
    <td width="50%"><img src="docs/images/themes.webp" alt="The themes to choose from"></td>
  </tr>
</table>

<sub>The videos and pictures shown belong to their makers. The film playing is
<a href="https://studio.blender.org/films/sprite-fright/">Sprite Fright</a> by Blender Studio.</sub>

## Install

### Linux

```bash
curl -fsSL https://raw.githubusercontent.com/shrx74/hometube/main/install.sh | bash
```

For Arch, Debian, Ubuntu, Fedora, openSUSE and their relatives. It installs HomeTube and what it
needs. Then open **HomeTube** from your app menu.

### Windows

Download **[HomeTube-Setup.exe](https://github.com/shrx74/hometube/releases/latest/download/HomeTube-Setup.exe)**
for Windows 10 or 11. It is new and has had little testing, so please
[say what goes wrong](https://github.com/shrx74/hometube/issues).

**[More about installing](docs/install.md)**: every step, options, updating, uninstalling, and how to
check that a download is genuine.

## Privacy

HomeTube has no account, no statistics service and no crash reports. Its makers learn nothing from it.

One thing to know: YouTube sees your internet address and which videos are fetched, but no account and
no browser. A proxy, a VPN or a server on another computer hides the address too.
[PRIVACY.md](PRIVACY.md) lists everyone who is contacted, when, what they learn, and how to turn it off.

## Build it yourself

You need Rust 1.96 or newer, a C compiler and libmpv. ffmpeg is optional, for downloads.

```bash
git clone https://github.com/shrx74/hometube.git
cd hometube
cargo run --release
```

## License

[MIT](LICENSE). The Windows installer includes mpv's video library, under the LGPL 2.1 or later. Roboto
and Material Symbols are by Google, under the Apache License 2.0.

HomeTube is not connected to YouTube, Google or Invidious.

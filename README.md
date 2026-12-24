# HomeTube

A desktop video app with a familiar YouTube-style layout. It gets its videos through your own
[Invidious](https://invidious.io) server, which runs on your computer.

Subscriptions, history, playlists and settings are kept on your computer. Downloads, SponsorBlock
and DeArrow are built in.

## Install (Linux)

Open a terminal and run this as your normal user:

```bash
curl -fsSL https://raw.githubusercontent.com/shrx74/hometube/main/install.sh | bash
```

It asks for your password through `sudo` when it needs it. Then open **HomeTube** from your app
menu, or run `hometube`.

It is written for Arch, Debian 13, Ubuntu 22.04 or newer, Fedora, openSUSE, and systems based on
them. The script downloads a ready-made Linux build when available (or builds from source if not),
shows a compact progress screen with a log file in `~/.cache/hometube-install.log`, and accepts
`--verbose` for full output and `--build` to compile from source.

<details>
<summary>What the script does</summary>

1. Installs the runtime packages HomeTube needs, such as the mpv video library and ffmpeg.
2. Downloads the ready-made HomeTube app (x86_64). If unavailable, installs build tools and builds
   HomeTube from source using a temporary copy of Rust if yours is older than 1.96.
3. Puts the app in `/usr/local/bin` and adds it to your app menu.
4. Installs Docker if it's missing, and turns it on at startup.
5. Adds you to the `docker` group, so the app can start and stop the server. Members of this group
   can effectively act as administrator on the computer.
6. Starts Invidious in Docker, reachable only from your own computer on port 28473.

You can [read the script](install.sh) before running it.

</details>

To install only the app, for example because you already have an Invidious server:

```bash
curl -fsSL https://raw.githubusercontent.com/shrx74/hometube/main/install.sh | bash -s -- --no-server
```

Then type your server's address in HomeTube, under **Server settings**.

## Install (Windows)

For 64-bit Windows 10 or 11:

1. Download and open
   **[HomeTube-Setup.exe](https://github.com/shrx74/hometube/releases/latest/download/HomeTube-Setup.exe)**.
   Keep **Install Docker Desktop** ticked: Docker runs the Invidious server. Windows asks for
   permission while it installs.
2. Open Docker Desktop once and accept its terms. If it asks you to restart the computer, do that.
3. Open HomeTube, go to **Server settings**, and start the server from there.

The Docker and ffmpeg options download them with `winget`, which comes with Windows. If that
doesn't work, install [Docker Desktop](https://docs.docker.com/desktop/setup/install/windows-install/)
yourself. It is free for personal use; larger companies need a paid plan.

The installer isn't signed, so Windows may warn about an unknown publisher. To continue, choose
**More info**, then **Run anyway**.

The Windows version is new and has had little testing on real computers. Please
[report problems](https://github.com/shrx74/hometube/issues).

## Can you trust the download?

- On Linux, the script compares the ready-made app with a checksum from the same release page. A match
  shows that the file arrived whole. It does **not** show who made it: whoever can replace the app
  there can replace the checksum too.
- The Windows installer comes without a checksum, and Windows doesn't know who made it.
- GitHub builds both from the code in this repository, and you can follow that under
  [Actions](https://github.com/shrx74/hometube/actions). Releases after 0.2.0 come with a signed proof of
  it, which can't be made by just replacing a file. To check it, get the file from the release page and
  use [GitHub's own tool](https://cli.github.com), which wants you to sign in to GitHub first:

  ```bash
  gh attestation verify hometube-linux-x86_64.tar.gz --repo shrx74/hometube
  gh attestation verify HomeTube-Setup.exe --repo shrx74/hometube
  ```

  It shows which code a file was built from, not that the code is good. The script doesn't check it.
- With `--build`, the script compiles the code on your own computer. You can read that code first,
  but it comes from the same GitHub account.

## Worth knowing

- **Tabs** work as in a browser: middle-click, Ctrl+click or "Open in new tab" opens a video,
  channel or playlist in the background. One video plays at a time, and it goes on while you look
  at other pages. `Ctrl+T`, `Ctrl+W`, `Ctrl+Shift+T`, `Ctrl+Tab` and `Ctrl+1` to `9` do what you
  expect. Right-click a tab to refresh or pin it. Your tabs come back the next time you open
  HomeTube, each profile with its own (Settings › General), and links open in the window that is
  already there.
- **Livestreams** play close to live. You can go back in a stream and return with the **Live** button.
- **Shorts**: turn on **Block Shorts** (Settings › General) to remove them from the whole app,
  subscriptions included.
- **Notifications** only tell about videos that came out after you subscribed. In the bell you can
  clear them and choose which channels tell you; the **Subscribed** button does the same.
- **Watch later** keeps notes, as many as you like per video. Write them in the **Save** menu, under
  the video, or press `B`. The time beside a note is the moment you are at; click it to make the
  note about the whole video instead. Click a saved time to jump there.
- **Stats** count watch time, channels, Shorts and scrolling, on your computer only. Turn them off,
  delete them, or set daily limits and break reminders in Settings › Focus.
- Hold `Space` to watch at double speed until you let go; a short press plays or pauses.
- **Shortcuts**, jump lengths and the entries of the side menu can be changed in Settings.
- **Password** (Settings › Privacy): HomeTube asks for it when it opens and keeps your library
  encrypted (XChaCha20-Poly1305, with a key made from your password by Argon2id). Nobody can open
  the library without it, so don't lose it. Downloaded videos, the list of downloads, and the names
  and pictures of profiles are not encrypted, and neither are backups you export.
- **Discord** (Settings › General, off by default): your profile shows what you watch, also through
  Vesktop: the title, and if you like the thumbnail, the channel, the time and a button that opens
  the video on Invidious.
- **Proxy** (Settings › Advanced): covers HomeTube itself, **not the Invidious server on your own
  computer**. That one runs in Docker and asks YouTube for everything from your own address, also
  when a proxy is set.
- **Privacy**: [PRIVACY.md](PRIVACY.md) lists who is contacted, when, what they learn, and how to turn
  it off.
- **Sharing** gives an Invidious or a YouTube link, also starting where you are. Invidious links go
  through `redirect.invidious.io`, where friends pick a public server, since yours is only at home.

## Update

On Linux, run the install command again. It updates both the app and the server. On Windows,
download and open the newest installer.

HomeTube tells you when a new version is out (Settings › General). To install the code from your own
copy of this repository instead of the newest release, run `./install.sh --no-server` inside it.

## Uninstall

On Windows, remove HomeTube in Settings, under Apps. On Linux, run:

```bash
curl -fsSL https://raw.githubusercontent.com/shrx74/hometube/main/install.sh | bash -s -- --uninstall
```

Both keep Docker and your library, which is in `~/.local/share/hometube` on Linux and
`%APPDATA%\HomeTube` on Windows.

## Build it yourself

You need Rust 1.96 or newer, a C compiler, and libmpv. ffmpeg is optional and used for downloads.

```bash
git clone https://github.com/shrx74/hometube.git
cd hometube
cargo run --release
```

If no server is running yet, HomeTube shows you how to set one up. `hometube --help` lists the
command line options.

## License and credits

HomeTube is under the [MIT License](LICENSE).

The Windows installer includes [mpv](https://mpv.io)'s video library, under the LGPL 2.1 or later.
Roboto and Material Symbols are by Google, under the Apache License 2.0. HomeTube is not connected
to YouTube, Google or Invidious.

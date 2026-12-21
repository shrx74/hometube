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
them. The app is built on your computer, so the first install takes a while and needs a few GB of
free space, most of which is given back at the end.

<details>
<summary>What the script does</summary>

1. Installs the packages HomeTube needs, such as the mpv video library and ffmpeg.
2. Downloads and builds HomeTube. If your Rust is older than 1.96, it uses a temporary copy.
3. Puts the app in `/usr/local/bin` and adds it to your app menu.
4. Installs Docker if it's missing, and turns it on at startup.
5. Adds you to the `docker` group, so the app can start and stop the server. Members of this group
   can effectively act as administrator on the computer.
6. Starts Invidious in Docker, reachable only from your own computer on port 3000.

You can [read the script](install.sh) before running it.

</details>

To install only the app, for example because you already have an Invidious server:

```bash
curl -fsSL https://raw.githubusercontent.com/shrx74/hometube/main/install.sh | bash -s -- --no-server
```

## Install (Windows)

For 64-bit Windows 10 or 11:

1. Install [Docker Desktop](https://docs.docker.com/desktop/setup/install/windows-install/) and
   open it. It runs the Invidious server.
2. Download and open
   **[HomeTube-Setup.exe](https://github.com/shrx74/hometube/releases/latest/download/HomeTube-Setup.exe)**.
3. Open HomeTube, go to **Server settings**, and start the server from there.

The installer isn't signed, so Windows may warn about an unknown publisher. To continue, choose
**More info**, then **Run anyway**.

The Windows version is new and has had little testing on real computers. Please
[report problems](https://github.com/shrx74/hometube/issues). For the best download quality, also
install ffmpeg by running `winget install Gyan.FFmpeg` in a terminal.

## Update

On Linux, run the install command again. It updates both the app and the server. On Windows,
download and open the newest installer.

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

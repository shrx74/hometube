# Installing HomeTube

[Linux](#linux) · [Windows](#windows) · [Update](#update) · [Uninstall](#uninstall) · [Can you trust the download?](#can-you-trust-the-download)

## Linux

Open a terminal and run this as your normal user. It asks for your password through `sudo` when it
needs it.

```bash
curl -fsSL https://raw.githubusercontent.com/shrx74/hometube/main/install.sh | bash
```

It is written for Arch, Debian 13, Ubuntu 22.04 or newer, Fedora, openSUSE, and systems based on
them. It shows a short list of steps, and keeps the full output in `~/.cache/hometube-install.log`.

What it does:

1. Installs the runtime packages HomeTube needs, such as the mpv video library and ffmpeg.
2. Downloads the ready-made HomeTube app (x86_64). If unavailable, installs build tools and builds
   HomeTube from source using a temporary copy of Rust if yours is older than 1.96.
3. Puts the app in `/usr/local/bin` and adds it to your app menu.
4. Installs Docker if it's missing, and turns it on at startup.
5. Adds you to the `docker` group, so the app can start and stop the server. Members of this group
   can effectively act as administrator on the computer.
6. Starts Invidious in Docker, reachable only from your own computer on port 28473.

You can [read the script](../install.sh) before running it.

### Options

Options go after `bash -s --`:

```bash
curl -fsSL https://raw.githubusercontent.com/shrx74/hometube/main/install.sh | bash -s -- --no-server
```

| Option | What it does |
|---|---|
| `--no-server` | Installs only the app, for example because you already have an Invidious server. Type its address in HomeTube, under **Server settings** |
| `--build` | Compiles HomeTube on your own computer instead of downloading it ready-made |
| `--verbose` | Shows everything the script does |
| `--uninstall` | Removes the app and stops its server. Your library stays |

## Windows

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

## Can you trust the download?

- On Linux, the script compares the ready-made app with a checksum from the same release page. A match
  shows that the file arrived whole. It does **not** show who made it: whoever can replace the app
  there can replace the checksum too.
- The Windows installer comes without a checksum, and Windows doesn't know who made it.
- GitHub builds both from the code in this repository, and you can follow that under
  [Actions](https://github.com/shrx74/hometube/actions). Since 0.3.0, releases come with a signed proof of
  it, which can't be made by just replacing a file. To check it, get the file from the release page and
  use [GitHub's own tool](https://cli.github.com), which wants you to sign in to GitHub first:

  ```bash
  gh attestation verify hometube-linux-x86_64.tar.gz --repo shrx74/hometube
  gh attestation verify HomeTube-Setup.exe --repo shrx74/hometube
  ```

  It shows which code a file was built from, not that the code is good. The script doesn't check it.
- With `--build`, the script compiles the code on your own computer. You can read that code first,
  but it comes from the same GitHub account.

# HomeTube

A desktop video app (Rust, egui) that gets its videos through the person's own Invidious server.
Privacy is the point of it: nothing about the person may leave the computer unasked.

## Rules

- **No new features for now.** Bugs, security, privacy, speed and tidy code only.
- If `HARDENING.md` is there, it is the plan: follow its phases and rules. It and `TODO.md` stay
  private. Never commit them or repeat what they say about open problems in public.
- Reproduce a bug before fixing it. The fix comes with a test that failed before.
- Never mix tidying up with a change in behaviour in one commit.
- Say something is faster only with a measurement from before and after.
- **Never run checks on the real library** (`~/.local/share/hometube`) or the real downloads. Give
  `--data-dir` *and* `--download-dir`; one alone isn't enough.
- A new connection to the internet goes through `net::Client`, or through `bridge.rs` when another
  program makes it, so that it respects the proxy, "Stream through your server" and "Never contact
  YouTube directly". It gets a check in `tools/leaks.py` and a line in `PRIVACY.md`.

## Commands

```bash
cargo test --locked
cargo clippy --locked --all-targets -- -D warnings
cargo fmt --check
cargo build --release --locked
```

GitHub runs these on every push (`.github/workflows/checks.yml`). Tests marked `ignored` need the
internet, libmpv or a desktop. Don't repeat the ones that ask YouTube: it blocks addresses.

The tools below need Python and ffmpeg, and use an invented server and library. With `gamescope`
installed no window shows.

```bash
python3 tools/pages.py shoot target/before        # a picture of every page
python3 tools/pages.py compare target/before target/after
python3 tools/bench.py                            # speed and memory; needs a quiet computer
python3 tools/leaks.py                            # does anything go around the proxy, or to YouTube?
python3 tools/install_test.py                     # install.sh, with nothing really installed
python3 tools/standin.py                          # only the server, to try things by hand
```

To show that a change leaves the looks alone, take both sets right after each other, as some pages
go by the time of day, and with nothing else running. Take the first one with the program from
before (`--app`).

## Where things are

| | |
|---|---|
| Start | `main.rs`, `options.rs` (reads the options), `lock.rs` (password page, then the app), `one.rs` (one window) |
| The app | `app/` (`state.rs` what it keeps in mind, `actions.rs`, bars, `dialogs/`), `tabs.rs`, `kept.rs` (tabs that come back), `wayland.rs` (reads what the desktop says and nobody else reads) |
| Shared | `util.rs` (times, numbers, links, private files), `locks.rs` (locks that survive a failure), `keys.rs` (shortcuts), `focus.rs` (what the keyboard has chosen), `bidi.rs` (Hebrew and Arabic) |
| Pages | `pages/`, `watch/`, `settings_ui/`, `downloads_ui/`, `stats_ui.rs` |
| Pieces of pages | `widgets/`, `rows.rs`, `theme.rs`, `motion.rs`, `scroll.rs`, `notes.rs`, `chat.rs`, `alerts.rs` |
| Playing | `mpv.rs` (the engine), `stream.rs` (feeds it), `live.rs`, `preview.rs`, `ahead.rs`, `subtitles.rs`, `substyle.rs`, `media.rs` |
| Every connection | `net.rs` (the one rule for all), `bridge.rs` (keeps mpv, ffmpeg and other players to it) |
| The internet | `api.rs` (Invidious), `rss.rs`, `images.rs`, `sponsor.rs`, `dearrow.rs`, `updates.rs`, `discord.rs` |
| Rough treatment | tests only: `app/robot.rs` (uses the whole app without a window, with the keyboard, the mouse and as a screen reader), `fuzz.rs` (random broken input; `FUZZ=5000 cargo test fuzz` tries harder), `killed.rs` (killed while saving; the command is in it) |
| Other programs | `downloads/` (yt-dlp, ffmpeg), `server.rs` (Docker) |
| Kept on disk | `store/` (what the app sees), `db/` (SQLite), `vault.rs` (encryption), `backups.rs` (copies it keeps by itself), `careful.rs` (reads what is damaged), `old/` (the layout of every released version, for tests), `import.rs`, `stats.rs`, `profile.rs`, `window.rs` |

- Drawing happens on one thread. Anything slow goes through `Fetch` or `Load` in `api.rs`.
- Pages don't change things themselves; they push an `Act`, which `carry_out` in `app/actions.rs` does.
- The library is written by a thread of its own that gets `DbOp`s. With a password there is no
  database file, only `library.vault`, encrypted as a whole.

## What clippy refuses

`Cargo.toml` has the list. Tests are free to do the first two.

- `unwrap()` and `expect()`. What comes from outside can always be missing or wrong.
- A failure passed over in silence. If it really does no harm, `.may_fail("why")` says so.
- `unsafe` without a `// SAFETY:` line, and an `expect` attribute without a reason.
- A function of more than 150 lines. What a page decides goes into a function without drawing, with
  a test; what it draws goes into one function for each part.

## Style

Plain, short, friendly words in the app and in comments, without jargon. A comment says why, not
what. Commit messages start with a verb and say what changes for the person.

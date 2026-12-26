# Good to know

Small things that are easy to miss.

## Finding your way

- **Tabs** work as in a browser: middle-click, Ctrl+click or "Open in new tab" opens a video,
  channel or playlist in the background. One video plays at a time, and it goes on while you look
  at other pages. `Ctrl+T`, `Ctrl+W`, `Ctrl+Shift+T`, `Ctrl+Tab` and `Ctrl+1` to `9` do what you
  expect. Right-click a tab to refresh or pin it. Your tabs come back the next time you open
  HomeTube, each profile with its own, and links open in the window that is already there. Whether a
  video or a link gets a new tab, and whether there are tabs at all, is up to you
  (Settings › General).
- **Windows**: Shift+click, "Open in new window" or `Ctrl+N` opens another one, and a right-click on a tab
  moves it to its own. Each has its own tabs; the library, downloads and settings are the same in all. One
  video plays at a time, whichever window it is in. The first window belongs to HomeTube itself: closing it
  closes all, and next time their tabs are there together.
- **Close to tray** (Settings › General, off by default, Linux): closing the window keeps HomeTube in
  the system tray. Videos stop and downloads go on. Click the icon to open it again; its menu has **Quit**.
- **Shortcuts** and jump lengths can be changed in Settings › Shortcuts.
- **Show what you want**: Settings › Distraction Free has a switch for each thing that can be hidden, such
  as Shorts, comments, view counts or an entry of the side menu. All are off at first.
- **Notifications** only tell about videos that came out after you subscribed. In the bell you can
  clear them and choose which channels tell you; the **Subscribed** button does the same.

## Watching

- **Livestreams** play close to live. You can go back in a stream and return with the **Live** button.
- Hold `Space` to watch at double speed until you let go; a short press plays or pauses.
- **Stats for nerds**: right-click the video, or press `Shift+I`, for its resolution, codecs, buffer and more.
- **Watch later** keeps notes, as many as you like per video. Write them in the **Save** menu, under
  the video, or press `B`. The time beside a note is the moment you are at; click it to make the
  note about the whole video instead. Click a saved time to jump there.
- **Stats** count watch time, channels, Shorts and scrolling, on your computer only. Turn them off,
  or delete them in Settings › Data. Settings › Distraction Free has daily limits and break reminders;
  **Strict limits** there makes a looser limit wait until tomorrow.
- **Sharing** gives an Invidious or a YouTube link, also starting where you are. Invidious links go
  through `redirect.invidious.io`, where friends pick a public server, since yours is only at home.

## Privacy and safety

- **Password** (Settings › Privacy): HomeTube asks for it when it opens and keeps your library
  encrypted (XChaCha20-Poly1305, with a key made from your password by Argon2id). Nobody can open
  the library without it, so don't lose it. Downloaded videos, the list of downloads, and the names
  and pictures of profiles are not encrypted, and neither are backups you export.
- **Get videos from** (Settings › Privacy): YouTube directly, or an Invidious server of your
  own. On another computer, a server keeps your internet address from YouTube.
- **Proxy** (Settings › Network): covers HomeTube itself, **not the Invidious server on your own
  computer**. That one runs in Docker and asks YouTube for everything from your own address, also
  when a proxy is set.
- **Discord** (Settings › General, off by default): your profile shows what you watch, also through
  Vesktop: the title, and if you like the thumbnail, the channel, the time and a button that opens
  the video on Invidious.
- **Privacy**: [PRIVACY.md](../PRIVACY.md) lists who is contacted, when, what they learn, and how to turn
  it off.

## Folders for downloads

**Downloads** shows playlists as folders. You can make your own with **New folder**, and move videos and
folders with the three dots, by dragging, or several at once with **Select**. They are real folders in
your download folder. Where you stopped in a video, playlists and notes stay with it when you move it in
HomeTube. In a file manager, move only what you don't need that for.

A playlist you downloaded can fetch videos that are missing: open its folder and press **Get what is
missing**. Playlists from before this version don't know what belongs to them until you download them
once more.

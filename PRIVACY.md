# Privacy

What HomeTube tells whom, when, and how to turn it off. HomeTube has no account, no statistics
service and no crash reports: its makers learn nothing from it.

"Your address" below means your internet (IP) address. Everyone you connect to sees one: yours, or
your proxy's if you use one.

## In short

- You choose where pages, searches, pictures and videos come from (Settings › Privacy › **Where
  videos come from**). New libraries start with YouTube. An update never changes the choice.
- **From YouTube directly:** YouTube sees your address and what you search and watch. It sees no
  account, and HomeTube sends no cookies and nothing else to know you by.
- **From your own server** (Invidious): YouTube sees the server, not the app.
- **A server on your own computer uses your own internet connection.** YouTube then sees your
  address and which videos are fetched from it, though no account and no browser. To hide the
  address too, use a VPN for the whole computer, or a server somewhere else.
- **Downloads come from YouTube itself**, not through your server.
- If your server can't give a video or livestream, HomeTube **asks you** before getting it from YouTube.

## Who is contacted

### YouTube, without a server

Only with **Where videos come from** set to YouTube. With your own server, the next two parts count
instead of this one.

| What | Who | When | They learn |
|---|---|---|---|
| Pages, searches, comments, chats, what a video is about, and missing titles in a playlist you brought along | `www.youtube.com` | While you use the app | Your address, what you look at |
| Letters you type in the search bar | `suggestqueries.google.com` | While typing | Your address, your searches. Off: Settings › Privacy › **Search suggestions** |
| Pictures | `i.ytimg.com`, `yt3.ggpht.com` and others of Google's | While a page shows them | Your address, what you look at |
| New videos of the channels you follow | `www.youtube.com` | While the app is open | Your address, your subscriptions |
| Videos, livestreams and subtitles | YouTube and `googlevideo.com`, through yt-dlp | While watching, and when you rest the pointer on a video | Your address, what you watch |

### Your server

| What | When | It learns |
|---|---|---|
| Pages, searches, video details, comments, pictures, and missing titles in a playlist you brought along | While you use the app | What you look at |
| Letters you type in the search bar | While typing | Your searches. Off: Settings › Privacy › **Search suggestions** |
| New videos of the channels you follow | While the app is open | Your subscriptions |
| Videos and livestreams | While watching, and when you rest the pointer on one | What you watch |

If you add backup servers (Settings › Advanced), they are asked when the first one doesn't answer,
and learn the same things. There are none unless you add them.

The server gets everything from YouTube and Google. If it runs on your computer, that happens from
your address, **also when a proxy is set in HomeTube**.

### YouTube and Google, beside your server

| What | When | They learn | How to turn it off |
|---|---|---|---|
| A video or livestream your server can't give | Only after you press **Get it from YouTube** | Your address, the video | Settings › Privacy › **Never contact YouTube directly** |
| All videos, straight from Google | Only if you turned **Stream through your server** off | Your address, the videos | Leave that switch on |
| Downloads, and the list of qualities as soon as the download window opens | When you download | Your address, the video. With **Browser sign-in** also your YouTube account, off unless you choose a browser | Don't download |
| Subtitles your server can't give | Only for a video you got from YouTube as above, or with **Stream through your server** off | Your address, the video | **Never contact YouTube directly** |
| A video opened in another player from its card | When you choose that | Your address, the video, and whatever that player sends | **Never contact YouTube directly**, or don't use it |

### Others

| Who | What for | When | They learn | How to turn it off |
|---|---|---|---|---|
| `sponsor.ajay.app` | SponsorBlock: which parts to skip | Each video. On by default | Your address and the first 4 characters of a scrambled video ID, which many videos share | Settings › SponsorBlock & DeArrow › **Skip marked segments** |
| `sponsor.ajay.app` | DeArrow: better titles | Off by default | The same | The **DeArrow** switch there |
| `dearrow-thumb.ajay.app` | DeArrow: better thumbnails | Off by default | Your address and the **full video ID** | **Clean thumbnails** there |
| `github.com` | Is there a new HomeTube? | Each time it starts. On by default | Your address, and that HomeTube runs | Settings › General › **Tell me about new versions** |
| `github.com` and GitHub's downloads | yt-dlp and its helper, used to play and download videos | At the first start without a server or the first download, then once a week | Your address, and that yt-dlp is fetched | Settings › Advanced › **Check for yt-dlp updates automatically**. The first time it is always needed |
| Discord, through its program on your computer | Shows what you watch on your profile | Off by default | The title, channel, thumbnail, time and a link with the video. Each can be turned off; without the title only that you watch something | Settings › General › **Discord** |

You can enter other servers for SponsorBlock and DeArrow in Settings › Advanced.

### The browser extension

- It asks nobody anything, collects nothing and keeps nothing. It hands the video, channel, playlist or
  search you choose to HomeTube on the same computer, without the rest of the address.
- It sees a page only when you press its button or choose it from the right-click menu. Only with **Open
  every YouTube video in HomeTube** on does it see YouTube's pages, and no others.
- Your browser still talks to YouTube when a YouTube page is opened there.
- **Download extension** in HomeTube saves a copy that is already inside the app, so it asks nobody.

### Installing and updating

The installer gets HomeTube from GitHub, missing programs from your system's own package servers,
and, only if you want a server, its three parts from `quay.io` and `docker.io`. They see your address and what is
fetched. If it has to compile HomeTube itself, it also asks `crates.io`, and `sh.rustup.rs` when there is
no Rust that is new enough. Updating the server, or starting it for the first time from the app, asks the last two again.
The proxy set in HomeTube doesn't cover this.

## With a proxy

Settings › Advanced › **Proxy** takes HTTP, SOCKS5 and Tor (`socks5h://127.0.0.1:9050`).

- **Covered:** everything the app itself and the programs it starts ask for: pages from a server
  elsewhere, videos, livestreams, downloads, SponsorBlock, DeArrow and GitHub. Names of other computers
  are looked up by the proxy, not on your network.
- **Never sent around it:** if the proxy doesn't work, can't be read, or something can't use it,
  that thing fails with a message.
- **Other players:** mpv and VLC are given the proxy. Any other player is refused while a proxy is
  set, because HomeTube can't make it use one. A player opened this way loses its connection when
  HomeTube closes.
- **Not covered:** your server on this computer and what it asks YouTube, installing, Discord's own
  program, and links that open in your browser.

- **`NO_PROXY`** and the like, set on your computer for other programs, change nothing in this.

These promises are checked on every change by `tools/leaks.py`, which runs the app against an
invented internet and fails if anything arrives that shouldn't.

## What stays on your computer

Subscriptions, history, playlists, notes, settings and stats are kept in HomeTube's own folder
(`~/.local/share/hometube` on Linux, `%APPDATA%\HomeTube` on Windows), readable by your user only.
Pictures and subtitles you have seen are kept in a cache.

HomeTube also keeps a few copies of the library in the `backups` folder there: from each of the last
five days it was used, and from before an update or a restore. What you delete from the history or
the stats goes from them too. A damaged library that was put aside there keeps what it knew
until you clear the whole history.

- **Save watch and search history** (Settings › Privacy) and **Stats** (Settings › Focus) can be
  turned off.
- With a **password** (Settings › Privacy) the library, its cache and its automatic copies are
  encrypted. Not encrypted: downloaded videos, the list of downloads, the names, pictures
  and descriptions of profiles, screenshots you save, and backups you export.
- While HomeTube is unlocked, the library is open in the computer's memory, and after locking for as long
  as your last changes can't be saved, for example because the disk is full. The page that asks for
  the password says so then.

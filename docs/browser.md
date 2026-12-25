# Open YouTube links in HomeTube

HomeTube opens links that begin with `hometube://`. The browser extension turns YouTube's links into
those. The first time, the browser asks whether HomeTube may open; there you can also say "always".

## The extension

- **Firefox:** in HomeTube, open **Settings › General** and press **Download extension**. It goes into your
  Downloads. In Firefox press Ctrl+O, choose `ht-redirect.xpi`, then press **Add**. Mozilla has signed it,
  so it stays. It doesn't update by itself: a newer HomeTube may bring a newer one.
- **Chrome, Brave, Edge, Vivaldi:** download HomeTube's source code and unpack it. Open
  `chrome://extensions`, turn on **Developer mode**, press **Load unpacked** and choose the folder
  `extension`.

Both are the same code, in [`extension`](../extension).

**What it does**

- **YouTube videos open in HomeTube by themselves**, wherever you click the link, and don't play in the
  browser. The first time, tick **Always allow**. The leftover tab goes when you come back to it. To turn
  this off, open the extension's settings and switch off **Redirect YouTube videos**.
- **The button** opens the page you are on. A video goes on in HomeTube where you were, and stops in the
  browser.
- **Right-click** a link to a video, channel, playlist or search, and choose **Open in HomeTube**.

Channels, playlists and searches stay in the browser until you choose otherwise. Coming from version
1.0, the extension opens its settings once: turn the switch on there and allow access to YouTube.

It sends nothing anywhere and keeps nothing about you.

## Without the extension

Make a bookmark and put this in as its address. Pressed on a video, it does the same as the button:

```
javascript:(()=>{const v=document.querySelector("video"),u=new URL(location.href);if(v){v.pause();if(v.currentTime>1)u.searchParams.set("t",Math.floor(v.currentTime))}location.href="hometube:"+u.href.slice(u.protocol.length)})()
```

## In HomeTube

- **Settings › General › Open links in** chooses between a new tab and the one you see.
- Any web page can send such a link. That's why one can only open a video, a channel, a playlist or a
  search, never settings, a server or a file.

## When nothing happens

- Links reach HomeTube once it was installed with this version or a newer one.
- Browsers from Flatpak or Snap may not find programs outside of their box, or ask once more. This
  hasn't been tried yet.

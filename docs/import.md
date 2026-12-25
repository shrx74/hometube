# Bring your things

HomeTube can take over your channels, groups, playlists, Watch later and watch history. Open
**Subscriptions** or Settings › Privacy › **Your data**, and choose **Import**. You see what was found
and pick what to add. Nothing you already have is replaced, and a copy of your library is kept from
before.

Everything goes into the profile that is open. For another one, switch to it first.

## From FreeTube

If FreeTube is on the same computer, choose **FreeTube on this computer**. HomeTube reads its files and
doesn't change them. Each FreeTube profile becomes a group.

From another computer, export in FreeTube under Settings › Data (subscriptions, playlists and history
are separate files), and choose those files.

## From YouTube

Google hands out your data as a ZIP file:

1. Open [Google Takeout](https://takeout.google.com/takeout/custom/youtube) and sign in.
2. Open **Multiple formats**, and set **history** to **JSON**. As HTML it can't be read.
3. Under **All YouTube data included** you can leave out your own videos, which are large.
4. Choose **Next step**, then **Create export**. A mail comes when it is ready, often within minutes.
5. Unpack the ZIP file. In HomeTube, choose **Choose a folder** and take the folder that came out of it.

Google gives only the IDs of videos in playlists. HomeTube looks up the titles slowly when you open a
playlist, so a long one takes a while.

## From others

Choose the file you exported: NewPipe (JSON), Invidious (JSON) or any app that writes OPML. Invidious
doesn't write down when a video was watched, so its history can't come along.

## What doesn't count

Videos you watched elsewhere show up in your history, but not in **Stats**, which only counts what you
watch in HomeTube.

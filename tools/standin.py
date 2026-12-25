"""A stand-in for the Invidious server, with invented videos, channels and people.

The other tools here run HomeTube against it, so no check needs the internet or touches the
real library. Its videos are test patterns that ffmpeg makes the first time (in target/test-media).

By itself it just keeps running, for trying things by hand:

    python3 tools/standin.py [--port N]
"""

import fcntl
import html
import json
import os
import shutil
import subprocess
import sys
import threading
import time
import urllib.parse
from http.server import BaseHTTPRequestHandler, ThreadingHTTPServer

HERE = os.path.dirname(os.path.abspath(__file__))
MEDIA = os.path.join(HERE, "..", "target", "test-media")
# So that several checks at once don't make the same files.
LOCK = os.path.join(HERE, "..", "target", "test-media.lock")
NOW = int(time.time())

TITLES = [
    "Building a tiny cabin by the lake, start to finish",
    "Why old bridges hum in the wind",
    "Slow morning coffee and rain sounds for focus",
    "I walked across the whole valley in one day and this is everything that went wrong on the way",
    "The simplest bread recipe that actually works",
    "How tides really work, explained with a bathtub",
    "Restoring a rusty hand plane from 1920",
    "Night train to the coast",
    "Ten small garden ideas for shady corners",
    "Drawing mountains with only three pencils",
    "What happens inside a pipe organ?",
    "Fast weeknight noodles",
    "日本の小さな村を歩く",
    "Learning to juggle in 30 days",
    "A quiet tour of the northern lighthouse",
    "Repairing a radio nobody wanted",
]
PEOPLE = [
    ("Pine & Paper", "UC" + "a" * 22, True, 1240000),
    ("Field Notes Daily", "UC" + "b" * 22, False, 88000),
    ("Kitchen Sunday", "UC" + "c" * 22, True, 3400000),
    ("Harbor Radio", "UC" + "d" * 22, False, 5200),
    ("Plain Science", "UC" + "e" * 22, True, 910000),
]


def vid(n):
    return f"demo{n:07d}"


def faces(n):
    return [{"url": f"https://yt3.ggpht.com/face{n % 5}=s{q}", "width": q, "height": q} for q in (32, 48, 76, 100, 176, 512)]


def video(n, face=True):
    name, ucid, ok, _ = PEOPLE[n % 5]
    age = [3600 * 5, 86400 * 2, 86400 * 9, 86400 * 70, 86400 * 800][n % 5]
    v = {
        "type": "video",
        "title": TITLES[n % 16],
        "videoId": vid(n),
        "author": name,
        "authorId": ucid,
        "authorVerified": ok,
        "videoThumbnails": [],
        "description": "A calm look at something ordinary, made slowly and with care. Filmed over one weekend.",
        "viewCount": 137 * (n + 1) ** 3 + 911,
        "published": NOW - age - n * 977,
        "publishedText": "",
        "lengthSeconds": 60 + n * 47,
        "liveNow": n % 11 == 7,
        "isUpcoming": False,
    }
    if face:
        v["authorThumbnails"] = faces(n)
    return v


BEGAN = time.time()


def details(n, host):
    v = video(n)
    name, ucid, ok, subs = PEOPLE[n % 5]
    v.update(
        liveNow=False,
        lengthSeconds=60,
        likeCount=48213,
        subCountText="1.24M",
        genre="Education",
        description="A calm look at something ordinary, made slowly and with care.\n\n"
        "More like this: https://www.youtube.com/@pineandpaper\nMusic and notes: https://example.org/notes\n#slow #craft\n\n"
        "0:00 Opening\n0:12 Finding the wood\n0:30 The first cut\n0:47 Finished\n\nThank you for watching.",
        adaptiveFormats=[
            {"type": 'video/mp4; codecs="avc1.64"', "url": f"http://{host}/videoplayback?f=v1080.mp4", "itag": "137", "qualityLabel": "1080p", "fps": 30, "bitrate": "900000"},
            {"type": 'video/mp4; codecs="avc1.4d"', "url": f"http://{host}/videoplayback?f=v360.mp4", "itag": "134", "qualityLabel": "360p", "fps": 30, "bitrate": "300000"},
            {"type": 'audio/mp4; codecs="mp4a"', "url": f"http://{host}/videoplayback?f=a.m4a", "itag": "140", "bitrate": "128000"},
        ],
        formatStreams=[],
        captions=[{"label": "English", "language_code": "en", "url": f"/api/v1/captions/{vid(n)}?label=English"}],
        storyboards=[{"url": f"/api/v1/storyboards/{vid(n)}?width=160&height=90", "width": 160, "height": 90, "count": 12, "interval": 5000}],
        recommendedVideos=[
            {**video(n + 1 + i), "viewCountText": "1.2M", "viewCount": None, "published": "", "publishedText": "3 weeks ago"} for i in range(14)
        ],
    )
    if n == 96 and time.time() - BEGAN < 33:  # a livestream that ends after half a minute
        v.update(liveNow=True, lengthSeconds=0, adaptiveFormats=[], storyboards=[], hlsUrl=f"http://{host}/live.m3u8?ends")
    if n == 97:  # a livestream: 5-second pieces, the last 30 seconds on offer
        v.update(liveNow=True, lengthSeconds=0, adaptiveFormats=[], storyboards=[], hlsUrl=f"http://{host}/live.m3u8", title="Harbour camera, day and night")
    if n == 99:  # a video that cannot be played
        v.update(adaptiveFormats=[], error="This video is private")
    if n == 98:  # first stream is broken, the next one works
        v["adaptiveFormats"][0]["url"] = f"http://{host}/videoplayback?f=missing.mp4"
    return v


def comment(i):
    return {
        "author": f"@viewer{i}",
        "authorId": "UC" + "z" * 22,
        "authorThumbnail": f"https://yt3.ggpht.com/face{i % 5}=s88",
        "content": ["This made my whole week. The part at 0:30 is lovely.", "First!", "I have been looking for exactly this for years.\n\nThank you\nfor\nmaking\nit\nso clear."][i % 3],
        "publishedText": f"{i + 1} days ago",
        "likeCount": 1200 // (i + 1),
        "isPinned": i == 0,
        "authorIsChannelOwner": i == 0,
        "creatorHeart": {"creatorName": "x"} if i == 1 else None,
        "commentId": str(i),
        "replies": {"replyCount": 3, "continuation": "r1"} if i % 2 == 0 else None,
    }


def feed(ucid):
    """The latest videos of a channel, the way YouTube's own feeds give them."""
    i = next((i for i, p in enumerate(PEOPLE) if p[1] == ucid), 0)
    # Channels of the big library end in their number, so each has videos of its own.
    first = 1000 + int(ucid[-5:]) * 15 if ucid[-5:].isdigit() else None
    out = ""
    for k in range(15):
        n = i + 5 * k if first is None else first + k
        v = video(n)
        when = time.strftime("%Y-%m-%dT%H:%M:%S+00:00", time.gmtime(v["published"]))
        out += (
            f"<entry><id>yt:video:{v['videoId']}</id><yt:videoId>{v['videoId']}</yt:videoId><yt:channelId>{ucid}</yt:channelId>"
            f"<title>{html.escape(v['title'])}</title><author><name>{html.escape(v['author'])}</name></author><published>{when}</published>"
            f"<media:group><media:description>{html.escape(v['description'])}</media:description>"
            f"<media:community><media:statistics views=\"{v['viewCount']}\"/></media:community></media:group></entry>"
        )
    return (
        '<?xml version="1.0" encoding="UTF-8"?><feed xmlns:yt="http://www.youtube.com/xml/schemas/2015" '
        'xmlns:media="http://search.yahoo.com/mrss/" xmlns="http://www.w3.org/2005/Atom">' + out + "</feed>"
    ).encode()


class Handler(BaseHTTPRequestHandler):
    protocol_version = "HTTP/1.1"
    # "ok", "failing" (answers every question with an error) or "silent" (takes very long).
    mood = "ok"

    def log_message(self, *a):
        pass

    def send(self, body, kind="application/json", code=200, extra=()):
        if not isinstance(body, bytes):
            body = json.dumps(body).encode()
        self.send_response(code)
        self.send_header("Content-Type", kind)
        self.send_header("Content-Length", str(len(body)))
        for k, v in extra:
            self.send_header(k, v)
        self.end_headers()
        try:
            self.wfile.write(body)
        except OSError:
            pass

    def file(self, name, kind):
        path = os.path.join(MEDIA, os.path.basename(name))
        if not os.path.isfile(path):
            return self.send({"error": "missing"}, code=404)
        data = open(path, "rb").read()
        rng = self.headers.get("Range")
        if rng:
            a, _, b = rng.split("=")[1].partition("-")
            a, b = int(a), int(b) if b else len(data) - 1
            b = min(b, len(data) - 1)
            return self.send(data[a : b + 1], kind, 206, [("Content-Range", f"bytes {a}-{b}/{len(data)}"), ("Accept-Ranges", "bytes")])
        self.send(data, kind, extra=[("Accept-Ranges", "bytes")])

    def do_GET(self):
        u = urllib.parse.urlparse(self.path)
        q = {k: v[0] for k, v in urllib.parse.parse_qs(u.query).items()}
        parts = u.path.strip("/").split("/")
        page = int(q.get("page", 1))
        host = self.headers["Host"]
        if parts[:2] == ["feed", "channel"] and self.mood == "ok":
            return self.send(feed(parts[2]), "application/atom+xml")
        if parts[:2] == ["api", "v1"]:
            what = parts[2]
            if what == "stats":
                return self.send({"software": {"name": "invidious", "version": "stand-in"}})
            if self.mood == "silent":
                time.sleep(60)
            if self.mood != "ok":
                return self.send({"error": "Something broke on the server"}, code=500)
            if what in ("popular", "trending"):
                return self.send([])
            if what == "search" and parts[3:] == ["suggestions"]:
                return self.send({"suggestions": [q["q"] + s for s in ("", " music", " tutorial", " &amp; more")]})
            if what == "search":
                k = (len(q["q"]) * 3 + page * 20) % 60
                items = [video(k + i, i % 2 == 0) for i in range(18)]
                if q.get("type") != "video" and page == 1:
                    items.insert(0, {"type": "channel", "author": PEOPLE[0][0], "authorId": PEOPLE[0][1], "authorVerified": True, "authorThumbnails": faces(0), "subCount": 1240000, "channelHandle": "@pineandpaper", "description": "Small builds and quiet places."})
                    items.insert(3, {"type": "playlist", "title": "Weekend builds", "playlistId": "PLdemo", "author": PEOPLE[0][0], "videoCount": 12, "playlistThumbnail": f"https://i.ytimg.com/vi/{vid(3)}/hqdefault.jpg", "videos": [video(3), video(4)]})
                    items.insert(5, {"type": "parse-error", "errorMessage": "x"})
                return self.send(items)
            if what == "hashtag":
                return self.send({"results": [{**video(i), "lengthSeconds": 30, "liveNow": False} for i in range(page * 10, page * 10 + 10)]})
            if what == "videos":
                return self.send(details(int(parts[3][4:]), host))
            if what == "comments":
                n = 3 if q.get("continuation") else 8
                return self.send({"commentCount": 1834, "comments": [comment(i) for i in range(n)], "continuation": None if q.get("continuation") else "c2"})
            if what == "captions":
                # Overlapping, like YouTube's auto-generated ones: each line starts before the last ends.
                words = ["Man gets fired, makes it a hundred times", "worse.", "You need to understand the protocol here,", "and I will tell you exactly why", "that is not how it works. You need to", "call a supervisor before you do that."]
                out = "WEBVTT\n\n"
                for i in range(29):
                    out += f"00:00:{i*2:02d}.000 --> 00:00:{min(i*2+4, 59):02d}.000\n{words[i % 6]}\n\n"
                return self.send(out.encode(), "text/vtt")
            if what == "storyboards":
                out = "WEBVTT\n\n"
                for i in range(12):
                    out += f"00:00:{i*5:02d}.000 --> 00:00:{i*5+4:02d}.999\nhttp://{host}/sb/i/x/y/M0.jpg#xywh={i%4*160},{i//4*90},160,90\n\n"
                return self.send(out.encode(), "text/vtt")
            if what == "playlists":
                return self.send({"title": "Weekend builds", "author": PEOPLE[0][0], "videoCount": 12, "viewCount": 91000, "description": "Everything I made on Saturdays.", "videos": [video(i) for i in range(12)]})
            if what == "resolveurl":
                return self.send({"ucid": PEOPLE[0][1], "pageType": "WEB_PAGE_TYPE_CHANNEL"})
            if what == "channels":
                i = next((i for i, p in enumerate(PEOPLE) if p[1] == parts[3]), 0)
                name, ucid, ok, subs = PEOPLE[i]
                own = [video(i + 5 * k, False) for k in range(12)]
                if parts[3][-5:].isdigit():
                    own = [video(1000 + int(parts[3][-5:]) * 15 + k, False) for k in range(15)]
                if len(parts) > 4 and parts[4] == "playlists":
                    return self.send({"playlists": [{"type": "playlist", "title": "Weekend builds", "playlistId": "PLdemo", "author": name, "videoCount": 12, "videos": [video(3)]}]})
                if len(parts) > 4 and parts[4] == "search":
                    return self.send(own[:2] if page == 1 else [])
                if len(parts) > 4:
                    return self.send({"videos": own})
                return self.send({"author": name, "authorId": ucid, "authorVerified": ok, "authorThumbnails": faces(i), "authorBanners": [{"url": "https://yt3.googleusercontent.com/banner"}], "subCount": subs, "totalViews": subs * 90, "joined": 1400000000, "description": "Small builds and quiet places.\nNew video every week.", "tabs": ["videos", "shorts", "playlists"], "latestVideos": own})
        if parts[:2] == ["api", "skipSegments"]:
            marks = [("intro", 0, 3), ("sponsor", 6, 20), ("selfpromo", 40, 46), ("outro", 54, 60)]
            return self.send([{"videoID": vid(i), "segments": [{"category": c, "actionType": "skip", "segment": [a, b]} for c, a, b in marks]} for i in range(120)])
        if parts[0] == "vi":
            return self.file(f"thumb{int(parts[1][4:]) % 8}.jpg", "image/jpeg")
        if parts[0] == "ggpht":
            return self.file("banner.jpg" if parts[1] == "banner" else parts[1].split("=")[0] + ".jpg", "image/jpeg")
        if parts[0] == "sb":
            return self.file("sheet.jpg", "image/jpeg")
        if parts[0] == "live.m3u8":
            over = "ends" in u.query and time.time() - BEGAN > 33
            last = int((33 if over else time.time() - BEGAN) / 5) + 6
            text = f"#EXTM3U\n#EXT-X-VERSION:3\n#EXT-X-TARGETDURATION:5\n#EXT-X-MEDIA-SEQUENCE:{last - 6}\n"
            text += "".join(f"#EXTINF:5.0,\nhttp://{host}/videoplayback?f=live{i % 60:02d}.ts\n" for i in range(last - 6, last))
            text += "#EXT-X-ENDLIST\n" if over else ""
            return self.send(text.encode(), "application/vnd.apple.mpegurl")
        if parts[0] == "videoplayback":
            return self.file(q["f"], "audio/mp4" if q["f"].endswith("m4a") else "video/mp4")
        self.send({"error": "not found"}, code=404)


def make_media():
    os.makedirs(MEDIA, exist_ok=True)
    with open(LOCK, "w") as lock:
        fcntl.flock(lock, fcntl.LOCK_EX)
        make_missing()


def make_missing():

    def ff(name, *args):
        out = os.path.join(MEDIA, name)
        if not os.path.exists(out):
            # Under another name first, so a file is there only once it is whole.
            part = os.path.join(MEDIA, "part-" + name)
            subprocess.run(["ffmpeg", "-v", "error", "-y", *args, part], check=True)
            os.replace(part, out)

    colors = ["0x264653:0xe9c46a", "0x1d3557:0xa8dadc", "0x6a4c93:0xffca3a", "0x2d6a4f:0xd8f3dc", "0x9d0208:0xffba08", "0x003049:0xfcbf49", "0x432818:0xffe6a7", "0x10002b:0xe0aaff"]
    for i, c in enumerate(colors):
        a, b = c.split(":")
        ff(f"thumb{i}.jpg", "-f", "lavfi", "-i", f"gradients=s=1280x720:c0={a}:c1={b}:x0=0:y0={i*90}:x1=1280:y1=720:d=1", "-frames:v", "1")
    for i in range(5):
        a, b = colors[i + 2].split(":")
        ff(f"face{i}.jpg", "-f", "lavfi", "-i", f"gradients=s=176x176:c0={b}:c1={a}:d=1", "-frames:v", "1")
    ff("banner.jpg", "-f", "lavfi", "-i", "gradients=s=2120x351:c0=0x264653:c1=0xe76f51:d=1", "-frames:v", "1")
    ff("sheet.jpg", "-f", "lavfi", "-i", "testsrc2=s=160x90:r=1:d=12", "-vf", "tile=4x3", "-frames:v", "1")
    ff("v1080.mp4", "-f", "lavfi", "-i", "testsrc2=s=1920x1080:r=30:d=60", "-c:v", "libx264", "-preset", "ultrafast", "-pix_fmt", "yuv420p", "-movflags", "+faststart")
    ff("v360.mp4", "-f", "lavfi", "-i", "testsrc2=s=640x360:r=30:d=60", "-c:v", "libx264", "-preset", "ultrafast", "-pix_fmt", "yuv420p", "-movflags", "+faststart")
    if not os.path.exists(os.path.join(MEDIA, "live59.ts")):
        subprocess.run(["ffmpeg", "-v", "error", "-y", "-f", "lavfi", "-i", "testsrc2=s=1280x720:r=30:d=300", "-f", "lavfi", "-i", "sine=f=220:d=300", "-c:v", "libx264", "-preset", "ultrafast", "-g", "150", "-keyint_min", "150", "-sc_threshold", "0", "-pix_fmt", "yuv420p", "-c:a", "aac", "-f", "segment", "-segment_time", "5", os.path.join(MEDIA, "live%02d.ts")], check=True)
    ff("a.m4a", "-f", "lavfi", "-i", "sine=f=220:d=60", "-c:a", "aac", "-movflags", "+faststart")


def library(folder, port, big=False, settings=None):
    """An invented library, so saved pages have something to show. The big one is for speed."""

    def v(n):
        x = video(n)
        return {"id": x["videoId"], "title": x["title"], "author": x["author"], "author_id": x["authorId"], "verified": x["authorVerified"], "length": x["lengthSeconds"], "views": x["viewCount"], "published": x["published"]}

    data = {
        "settings": {"autoplay": True, "sponsor_server": f"http://127.0.0.1:{port}", **(settings or {})},
        "subs": [{"id": p[1], "name": p[0], "avatar": ""} for p in PEOPLE],
        "history": [{"video": v(i), "at": NOW - i * 40000, "pos": 25.0 + i * 9} for i in range(6)],
        "liked": [v(i) for i in range(3, 9)],
        "later": [v(i) for i in range(9, 12)],
        "lists": [{"id": "L1", "name": "Rainy days", "videos": [v(2), v(7)]}, {"id": "L2", "name": "Try this", "videos": [v(4)]}],
    }
    if big:
        data["subs"] += [{"id": f"UC{'x' * 17}{i:05d}", "name": f"Channel number {i}", "avatar": ""} for i in range(495)]
        data["history"] = [{"video": v(i), "at": NOW - i * 4000, "pos": 25.0, "watched": i % 3 == 0} for i in range(3000)]
        data["liked"] = [v(i) for i in range(500)]
        data["later"] = [v(i) for i in range(400)]
        data["lists"] += [{"id": f"B{k}", "name": f"Collection {k}", "videos": [v(k * 40 + i) for i in range(40)]} for k in range(50)]
    today = int((time.time() - time.timezone + (3600 if time.localtime().tm_isdst else 0)) // 86400)
    data["notes"] = [
        {"id": "N1", "video": vid(9), "at": -1, "text": "Show this to Sam before the weekend", "made": NOW},
        {"id": "N2", "video": vid(9), "at": 34, "text": "The joint he uses here", "made": NOW},
        {"id": "N3", "video": vid(10), "at": 22, "text": "Good part starts", "made": NOW},
        {"id": "N4", "video": vid(10), "at": 41, "text": "The trick with the tape, which only works if the wood is dry and was sanded twice before", "made": NOW},
    ]
    data["stats"] = []
    for d in range(75, -1, -1):
        def add(kind, amount, key="", name=""):
            data["stats"].append({"day": today - d, "kind": kind, "key": key, "name": name, "amount": float(amount)})
        if d % 9 == 4:
            continue
        for i, p in enumerate(PEOPLE):
            add("video", 300 + (d * 37 + i * 611) % 2400 // (i + 1), p[1], p[0])
            if i < 3:
                add("short", 60 + (d * 53 + i * 97) % 700, p[1], p[0])
        for h in range(24):
            add("hour", max(0, 40 * (h - 7)) + (h * d) % 90 if h > 7 else 0, str(h))
        add("videos", 4 + d % 7); add("shorts", 11 + d % 30); add("scroll", 90000 + d * 900); add("open", 9000); add("skipped", 140 + d)
    with open(os.path.join(folder, "library.json"), "w") as f:
        json.dump(data, f)


def downloads(folder):
    """Finished downloads for that library: two single ones, a playlist and a folder."""
    make_media()
    there = os.path.join(folder, "downloads")
    trips = [f"Slow trips/{n:02} - {name}/{name} [demo{n:07}].mp4" for n, name in enumerate(("The first bridge", "Fog", "Home again"), 1)]
    for name in ["Night train to the coast.mp4", "Rain sounds.m4a", *trips, "For the kids/Paper boats.mp4"]:
        path = os.path.join(there, name)
        os.makedirs(os.path.dirname(path), exist_ok=True)
        shutil.copy(os.path.join(MEDIA, "a.m4a" if name.endswith("m4a") else "v360.mp4"), path)
        os.utime(path, (NOW - 9000, NOW - 9000))
    wanted = [{"id": f"demo{n:07}"} for n in range(1, 6)]
    for at, note in (("Slow trips", {"videos": wanted}), ("For the kids", {"own": True})):
        with open(os.path.join(there, at, ".hometube-folder"), "w") as f:
            json.dump(note, f)


class Server(ThreadingHTTPServer):
    daemon_threads = True

    def handle_error(self, request, client_address):
        # The app closing in the middle of an answer is nothing to report.
        if not isinstance(sys.exc_info()[1], ConnectionError):
            super().handle_error(request, client_address)


def start(mood="ok", port=0):
    """Starts it, on a free port if none is given. Give the result to `library`, and `shutdown()` it afterwards."""
    make_media()
    server = Server(("127.0.0.1", port), type("Moody", (Handler,), {"mood": mood}))
    threading.Thread(target=server.serve_forever, daemon=True).start()
    return server


def main():
    make_media()
    port = int(sys.argv[2]) if sys.argv[1:2] == ["--port"] else 0
    server = Server(("127.0.0.1", port), Handler)
    print(f"http://127.0.0.1:{server.server_port}", flush=True)
    server.serve_forever()


if __name__ == "__main__":
    main()

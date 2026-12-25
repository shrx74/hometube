"""Checks that HomeTube keeps to its promises about connections.

    python3 tools/leaks.py [--app FILE] [--only PART OF A NAME] [--jobs N] [--show]

Runs the real program against a stand-in server and an "internet" that is only this tool. Every
name the program (or anything it starts) looks up, and everything that arrives, is noted.

- With a proxy, nothing may arrive without it and no name may be looked up here.
- With a proxy that doesn't work, nothing may arrive at all.
- Without a server, nothing asks for one.
- With "Stream through your server" or "Never contact YouTube directly", YouTube is left alone.

A check also fails when the feature it is about wasn't used, so it can't pass by doing nothing.
Linux only, as it loads tools/leaks.c into the programs. Needs a C compiler and ffmpeg.
"""

import argparse
import json
import os
import re
import select
import shutil
import socket
import struct
import subprocess
import sys
import tempfile
import threading
import time
import urllib.parse
from concurrent.futures import ThreadPoolExecutor

sys.path.insert(0, os.path.dirname(os.path.abspath(__file__)))
import standin  # noqa: E402
import window  # noqa: E402

GOOGLE = "http://rr1---sn-test.googlevideo.com"
YOUTUBE = r"youtube|youtu\.be|googlevideo|ytimg|ggpht|googleusercontent"
VIDEO = "https://youtu.be/demo0000003"
LIVE = "https://youtu.be/demo0000097"
SIZE = (1280, 800)

# Stands in for yt-dlp: asks YouTube the way it was told to, and has ffmpeg cut a part like the real one.
YTDLP = r'''#!/usr/bin/env python3
import base64, json, os, socket, subprocess, sys
args = sys.argv[1:]
proxy = args[args.index("--proxy") + 1] if "--proxy" in args else ""
kind, _, place = proxy.rpartition("://")
login, _, place = place.rpartition("@")
def ask(host):
    head = f"Host: {host}\r\nConnection: close\r\n"
    target = "/yt-dlp/" + ("details" if "-J" in args else "subtitles" if "--skip-download" in args else "download")
    if not place:
        s = socket.create_connection((host, 80), 5)
    else:
        at, port = place.rsplit(":", 1)
        s = socket.create_connection((at, int(port)), 5)
        if kind.startswith("socks5"):
            s.sendall(b"\5\1\0"); s.recv(2)
            s.sendall(b"\5\1\0\3" + bytes([len(host)]) + host.encode() + b"\0\x50"); s.recv(10)
        else:
            target = f"http://{host}{target}"
            if login:
                head += "Proxy-Authorization: Basic " + base64.b64encode(login.encode()).decode() + "\r\n"
    s.sendall(f"GET {target} HTTP/1.1\r\n{head}\r\n".encode()); s.recv(100)
try:
    ask("www.youtube.com")
except OSError as e:
    sys.exit(f"ERROR: {e}")
live = args[-1].endswith("97")
if "--download-sections" in args:
    env = dict(os.environ)
    if proxy:
        env["HTTP_PROXY"] = env["http_proxy"] = proxy
    subprocess.run(["ffmpeg", "-v", "error", "-y", "-t", "2", "-i", GOOGLE + "/videoplayback?f=v360.mp4", "-c", "copy", "-f", "null", "-"], env=env, timeout=20)
g = GOOGLE
if live:
    f = [{"url": g + "/live.m3u8", "protocol": "m3u8_native", "vcodec": "avc1", "acodec": "mp4a", "height": 720, "fps": 30, "tbr": 2500.0}]
else:
    f = [{"url": g + "/videoplayback?f=v360.mp4", "protocol": "https", "vcodec": "avc1", "acodec": "none", "height": 360, "fps": 30, "tbr": 600.0},
         {"url": g + "/videoplayback?f=a.m4a", "protocol": "https", "vcodec": "none", "acodec": "mp4a", "abr": 128.0}]
print(json.dumps({"id": args[-1][-11:], "title": "From yt-dlp", "channel": "C", "is_live": live, "duration": None if live else 60, "formats": f}))
'''.replace("GOOGLE", repr(GOOGLE))

# Stands in for VLC: like the real one (3.0) it goes by these variables and not by its own option.
PLAYER = r'''#!/usr/bin/env python3
import os, subprocess, sys
env = dict(os.environ, http_proxy="" if "no_proxy" in os.environ else os.environ.get("http_proxy", ""))
url = sys.argv[-1].replace("https://", "http://")
subprocess.run(["ffmpeg", "-v", "error", "-i", url, "-f", "null", "-t", "1", "-"], env=env, timeout=15)
'''


class World:
    """One run's own server, internet and proxies, and what arrived there."""

    def __init__(self, server):
        self.notes, self.lock, self.through = [], threading.Lock(), set()
        world = self

        class Home(standin.Handler):
            def do_GET(self):
                world.note("server", "", self.path)
                if not world.answer(self, server):
                    super().do_GET()

        class Outside(standin.Handler):
            def do_GET(self):
                host = self.headers.get("Host", "?")
                world.note(world.how(self.client_address[1]), host, self.path)
                if self.path.startswith("/yt-dlp/"):
                    return self.send(b"hello", "text/plain")
                super().do_GET()

        self.home = self.serve(Home)
        self.outside = self.serve(Outside)
        self.tls = self.listen(self.on_tls)
        self.socks = self.listen(self.on_socks)
        self.http = self.listen(self.on_http)
        self.dead_one = socket.socket()
        self.dead_one.bind(("127.0.0.1", 0))  # taken, but nobody answers there
        self.dead = self.dead_one.getsockname()[1]

    def note(self, how, host, what):
        with self.lock:
            self.notes.append((how, host, what))

    def how(self, port):
        return "proxy" if port in self.through else "DIRECT"

    def serve(self, handler):
        s = standin.Server(("127.0.0.1", 0), handler)
        threading.Thread(target=s.serve_forever, daemon=True).start()
        return s.server_port

    def listen(self, each):
        s = socket.socket()
        s.bind(("127.0.0.1", 0))
        s.listen(64)

        def run():
            while True:
                c, _ = s.accept()
                threading.Thread(target=self.quietly, args=(each, c), daemon=True).start()

        threading.Thread(target=run, daemon=True).start()
        return s.getsockname()[1]

    @staticmethod
    def quietly(each, c):
        try:
            each(c)
        except (OSError, ValueError):
            pass
        finally:
            c.close()

    def on_tls(self, c):
        # Only who was meant is read; without a real certificate it ends there.
        names = re.findall(rb"[a-z0-9.-]+\.[a-z]{2,}", c.recv(4096))
        self.note(self.how(c.getpeername()[1]), names[0].decode() if names else "?", "https")

    def reach(self, host, port):
        """The far end of a proxy."""
        if host in ("localhost", "::1") or host.startswith("127."):
            self.note("proxy", host, "the own server, asked for through the proxy")
            raise OSError
        s = socket.socket()
        s.bind(("127.0.0.1", 0))
        self.through.add(s.getsockname()[1])
        s.connect(("127.0.0.1", self.tls if port == 443 else self.outside))
        return s

    def on_socks(self, c):
        def take(n):
            b = b""
            while len(b) < n:
                part = c.recv(n - len(b))
                if not part:
                    raise OSError
                b += part
            return b

        take(take(2)[1])
        c.sendall(b"\5\0")
        kind = take(4)[3]
        if kind == 3:
            host = take(take(1)[0]).decode()
        else:
            host = socket.inet_ntoa(take(4)) if kind == 1 else socket.inet_ntop(socket.AF_INET6, take(16))
        s = self.reach(host, struct.unpack(">H", take(2))[0])
        c.sendall(b"\5\0\0\1\0\0\0\0\0\0")
        self.pump(c, s)

    def on_http(self, c):
        head = b""
        while b"\r\n\r\n" not in head:
            part = c.recv(65536)
            if not part:
                return
            head += part
        how, url, _ = head.split(b"\r\n")[0].decode().split(" ")
        if how == "CONNECT":
            host, port = url.rsplit(":", 1)
            s = self.reach(host, int(port))
            c.sendall(b"HTTP/1.1 200 ok\r\n\r\n")
        else:
            u = urllib.parse.urlparse(url)
            s = self.reach(u.hostname, u.port or 80)
            path = u.path + ("?" + u.query if u.query else "")
            s.sendall(head.replace(url.encode(), path.encode(), 1))
        self.pump(c, s)

    @staticmethod
    def pump(a, b):
        try:
            while True:
                for s in select.select([a, b], [], [], 60)[0]:
                    data = s.recv(65536)
                    if not data:
                        return
                    (b if s is a else a).sendall(data)
        finally:
            b.close()

    def answer(self, h, server):
        """What this server does differently from the stand-in. True when it has answered."""
        path, host = h.path, h.headers["Host"]
        local = "local=true" in path
        base = f"http://{host}" if local else GOOGLE
        if path.startswith("/api/v1/videos/"):
            n = int(path.split("/")[4][4:11])
            if server == "refuses":
                h.send({"error": "Sign in to confirm you’re not a bot"}, code=500)
                return True
            d = standin.details(n, host)
            if server == "direct" and not local:
                for f in d["adaptiveFormats"]:
                    f["url"] = f["url"].replace(f"http://{host}", GOOGLE)
            if server == "lists":
                # Its files are gone, so what is left are the lists of pieces.
                for f in d["adaptiveFormats"]:
                    f["url"] += ".gone"
                d["dashUrl"] = f"http://{host}/list.mpd"
            if n == 97:
                d.pop("hlsUrl", None)
                if server == "lists":
                    d["hlsUrl"] = f"http://{host}/list.m3u8"
            h.send(d)
        elif path.startswith("/list.m3u8"):
            last = int((time.time() - standin.BEGAN) / 5) + 6
            text = f"#EXTM3U\n#EXT-X-VERSION:3\n#EXT-X-TARGETDURATION:5\n#EXT-X-MEDIA-SEQUENCE:{last - 6}\n"
            text += "".join(f"#EXTINF:5.0,\n{base}/videoplayback?f=live{i % 60:02d}.ts\n" for i in range(last - 6, last))
            h.send(text.encode(), "application/x-mpegURL")
        elif path.startswith("/list.mpd"):
            h.send(dash(base), "application/dash+xml")
        elif server == "sends away" and path.startswith("/videoplayback"):
            h.send(b"", code=302, extra=[("Location", GOOGLE + path)])
        else:
            return False
        return True


def pieces(name, out):
    """A file cut up for a DASH list, and where its table of pieces is."""
    path = os.path.join(standin.MEDIA, out)
    if not os.path.exists(path):
        part = os.path.join(standin.MEDIA, f"part-{out}")
        flags = "+dash+global_sidx+frag_keyframe+empty_moov+default_base_moof"
        subprocess.run(["ffmpeg", "-v", "error", "-y", "-i", os.path.join(standin.MEDIA, name), "-c", "copy", "-movflags", flags, part], check=True)
        os.replace(part, path)
    with open(path, "rb") as f:
        data = f.read()
    at = data.find(b"sidx") - 4
    return at, at + int.from_bytes(data[at : at + 4], "big") - 1


def dash(base):
    def one(name, out, kind, codec):
        a, b = pieces(name, out)
        return (
            f'<AdaptationSet mimeType="{kind}"><Representation id="{out}" codecs="{codec}" bandwidth="300000" width="640" height="360">'
            f'<BaseURL>{base}/videoplayback?f={out}</BaseURL><SegmentBase indexRange="{a}-{b}"><Initialization range="0-{a - 1}"/></SegmentBase>'
            "</Representation></AdaptationSet>"
        )

    return (
        '<?xml version="1.0"?><MPD xmlns="urn:mpeg:dash:schema:mpd:2011" profiles="urn:mpeg:dash:profile:full:2011" '
        'minBufferTime="PT1.5S" type="static" mediaPresentationDuration="PT60S"><Period>'
        + one("v360.mp4", "d360.mp4", "video/mp4", "avc1.42c01e")
        + one("a.m4a", "da.m4a", "audio/mp4", "mp4a.40.2")
        + "</Period></MPD>"
    ).encode()


ASKS = {"through_server": True}
NEVER = {"through_server": True, "strict_server_only": True}
STRICT = {"through_server": False, "strict_server_only": True}
DIRECT = {"through_server": False}
NO_SERVER = {"youtube_direct": True}
SERVICES = {
    "sponsor_block": True,
    "sponsor_server": "https://sponsor.ajay.app",
    "update_check": True,
    "dearrow": True,
    "dearrow_thumbs": True,
    "captions": True,
    "auto_subtitles": True,
}
FACES = [
    {"id": "UC" + "a" * 22, "name": "Imported", "avatar": "https://yt3.googleusercontent.com/abc=s176"},
    {"id": "UC" + "b" * 22, "name": "Imported 2", "avatar": "https://yt3.ggpht.com/def=s88"},
]

NAMELESS = [{"id": f"demo{n:07}"} for n in (3, 4)]

# Name: what the server does, the settings, the page, and what must have arrived, or the check is
# worth nothing. "outside" goes with a proxy, "server" is asked in any case.
FEATURES = {
    "everything around a video": dict(settings={**SERVICES, **ASKS}, outside=[r"sponsor\.ajay\.app", r"github\.com"], server=["videoplayback"]),
    "a video from YouTube": dict(does="direct", settings=DIRECT, outside=[r"googlevideo.*v1080", r"googlevideo.*a\.m4a"]),
    "a livestream from YouTube": dict(settings=DIRECT, page=LIVE, outside=[r"www\.youtube", r"googlevideo.*live\.m3u8", r"googlevideo.*\.ts"]),
    "a video the server refuses": dict(does="refuses", settings=DIRECT, outside=[r"www\.youtube", r"googlevideo.*v360"]),
    "a server that sends away": dict(does="sends away", settings=DIRECT, outside=[r"googlevideo.*v1080"], server=["videoplayback"]),
    "pointing at a video": dict(does="direct", settings=DIRECT, page="subscriptions", steps="200 move 420 450; 215 move 422 452", outside=[r"googlevideo.*v360"]),
    "a download": dict(does="direct", settings=DIRECT, steps="240 click 276 721; 400 click 900 570", frames=620, outside=[r"yt-dlp/download"]),
    "a part of a video": dict(
        does="direct",
        settings=ASKS,
        steps="240 click 276 721; 300 click 382 482; 400 click 795 497; 415 type 0:10; 430 click 795 551; 445 type 0:20; 470 click 900 683",
        frames=800,
        outside=[r"yt-dlp/download", r"googlevideo.*v360"],
    ),
    "no server, a search": dict(settings=NO_SERVER, page="search:cabin", outside=[r"www\.youtube\.com https"], alone=True),
    "no server, letters typed": dict(settings=NO_SERVER, page="history", steps="200 click 640 68; 215 type cat", outside=[r"suggestqueries\.google\.com"], alone=True),
    "no server, a video": dict(settings=NO_SERVER, outside=[r"www\.youtube\.com /yt-dlp/details", r"www\.youtube\.com https", r"googlevideo.*v360"], alone=True),
    "no server, pictures": dict(settings=NO_SERVER, page="history", subs=FACES, outside=[r"i\.ytimg\.com", r"yt3\."], alone=True),
    "no server, missing titles": dict(settings=NO_SERVER, page="later", later=NAMELESS, outside=[r"www\.youtube\.com https"], alone=True),
    "another player": dict(
        does="direct", settings={**DIRECT, "ext_player": "vlc"}, page="subscriptions", steps="200 click 574 573; 240 click 682 488", frames=500, outside=[r"youtu\.be"]
    ),
}

# Without a proxy: what may not hear from the app at all with these settings.
SWITCHES = {
    "ask first, refused video": dict(does="refuses", settings=ASKS, server=["/api/v1/videos"]),
    "ask first, livestream": dict(settings=ASKS, page=LIVE, server=["/api/v1/videos"]),
    "ask first, after a yes": dict(does="refuses", settings=ASKS, steps="240 click 478 405", frames=600, outside=[r"www\.youtube", r"googlevideo.*v360"], youtube=True),
    "never, livestream": dict(settings=NEVER, page=LIVE, server=["/api/v1/videos"]),
    "never, livestream in pieces": dict(does="lists", settings=NEVER, page=LIVE, server=["list.m3u8", r"live\d+\.ts"]),
    "never, video in pieces": dict(does="lists", settings=NEVER, frames=900, server=["list.mpd", "d360"]),
    "never, first switch off": dict(does="direct", settings=STRICT, server=["videoplayback"]),
    "never, a server that sends away": dict(does="sends away", settings=NEVER, server=["videoplayback"]),
    "never, pointing at a video": dict(does="direct", settings=STRICT, page="subscriptions", steps="200 move 420 450; 215 move 422 452", server=["videoplayback"]),
    "never, imported pictures": dict(settings=NEVER, page="subscriptions", subs=FACES, server=["ggpht"]),
    "never, missing titles": dict(settings=NEVER, page="later", later=NAMELESS, server=["/api/v1/videos"]),
    "never, though without a server": dict(settings={**NO_SERVER, **NEVER}, server=["/api/v1/videos"]),
    "never, another player": dict(settings={**NEVER, "ext_player": "vlc"}, page="subscriptions", steps="200 click 574 573; 240 click 682 488", server=["ggpht|/vi/"]),
}

PROXIES = {
    "SOCKS proxy": "socks5h://127.0.0.1:{socks}",
    "HTTP proxy": "127.0.0.1:{http}",
    "dead proxy": "socks5h://127.0.0.1:{dead}",
    "unreadable proxy": "sock5://127.0.0.1:{socks}",
}


def run(app, spy, name, way, c):
    """Uses one feature. Returns what was wrong, and what was noted."""
    world = World(c.get("does", ""))
    ports = {"socks": world.socks, "http": world.http, "dead": world.dead}
    with tempfile.TemporaryDirectory(prefix="hometube-leaks-") as d:
        for folder, file, text in (("tools", "yt-dlp", YTDLP), ("bin", "vlc", PLAYER)):
            os.makedirs(os.path.join(d, folder))
            path = os.path.join(d, folder, file)
            with open(path, "w") as f:
                f.write(text)
            os.chmod(path, 0o755)
        with open(os.path.join(d, "tools", "yt-dlp.version"), "w") as f:
            f.write("x")
        settings = {
            "server": f"http://127.0.0.1:{world.home}",
            "sponsor_block": False,
            "update_check": False,
            "less_motion": True,
            "proxy": PROXIES.get(way, "").format(**ports),
            **c["settings"],
        }
        standin.library(d, world.home, settings=settings)
        own = {k: c[k] for k in ("subs", "later") if k in c}
        if own:
            path = os.path.join(d, "library.json")
            with open(path) as f:
                library = json.load(f)
            library.update(own)
            with open(path, "w") as f:
                json.dump(library, f)
        log = os.path.join(d, "log")
        args = ["--screenshot", os.path.join(d, "shot.png"), "--writes", *window.folders(d), "--open", c.get("page", VIDEO), "--frames", c.get("frames", 480)]
        if "steps" in c:
            args += ["--steps", c["steps"]]
        cmd = window.command(app, args, SIZE)
        # Only for the program itself: what draws the window may do as it likes.
        cmd[cmd.index(app) : cmd.index(app)] = [
            "env",
            f"LD_PRELOAD={spy}",
            f"LEAKS_LOG={log}",
            f"LEAKS_PORT={world.outside}",
            f"LEAKS_TLS={world.tls}",
            f"PATH={d}/bin:{os.environ['PATH']}",
            # What the computer has set for others doesn't count here.
            "no_proxy=*",
            "NO_PROXY=*",
        ]
        try:
            done = subprocess.run(cmd, capture_output=True, text=True, timeout=100)
            bad = [] if done.returncode == 0 else [f"it ended badly: {done.stderr[-600:]}"]
        except subprocess.TimeoutExpired:
            bad = ["it took too long"]
        if os.path.exists(os.path.join(d, "shot.png")):
            shots = os.path.join(window.ROOT, "target", "leaks")
            os.makedirs(shots, exist_ok=True)
            shutil.copy(os.path.join(d, "shot.png"), os.path.join(shots, f"{name}, {way}.png".replace(" ", "-")))
        looked_up = sorted(set(open(log).read().splitlines())) if os.path.exists(log) else []
    seen = world.notes
    outside = [n for n in seen if n[0] != "server"]
    if way in PROXIES:
        bad += [f"around the proxy: {' '.join(n)}" for n in outside if n[0] == "DIRECT"]
        bad += [f"past the proxy: {l}" for l in looked_up]
        bad += [f"{' '.join(n)}" for n in outside if n[2].startswith("the own server")]
        if way in ("dead proxy", "unreadable proxy"):
            bad += [f"arrived: {' '.join(n)}" for n in outside]
    elif not c.get("youtube"):
        bad += [f"YouTube heard: {' '.join(n)}" for n in outside if re.search(YOUTUBE, n[1])]
        bad += [f"looked up: {l}" for l in looked_up if re.search(YOUTUBE, l)]
    if way not in ("dead proxy", "unreadable proxy"):
        for want in c.get("outside", []):
            if not any(re.search(want, f"{host} {what}") for _, host, what in outside):
                bad.append(f"never happened, so nothing was checked: {want}")
    if c.get("alone"):
        bad += [f"the server heard: {n[2]}" for n in seen if n[0] == "server"]
    for want in c.get("server", []):
        if not any(re.search(want, what) for how, _, what in seen if how == "server"):
            bad.append(f"the server was never asked, so nothing was checked: {want}")
    return list(dict.fromkeys(bad)), list(dict.fromkeys(" ".join(n) for n in seen)) + looked_up


def check(app, spy, *what):
    """Tries again when nothing happened: on a busy computer a click can come before its button.
    Whatever did arrive counts in every try, so something that got out is never tried away."""
    for tries in range(1, 4):
        bad, seen = run(app, spy, *what)
        if not bad or not all("so nothing was checked" in b for b in bad):
            break
    return bad, seen, tries


def main():
    p = argparse.ArgumentParser(description=__doc__, formatter_class=argparse.RawDescriptionHelpFormatter)
    p.add_argument("--app")
    p.add_argument("--only", default="")
    p.add_argument("--jobs", type=int, default=4)
    p.add_argument("--show", action="store_true", help="also print everything that was noted")
    a = p.parse_args()
    app = window.binary(a.app)
    standin.make_media()
    pieces("v360.mp4", "d360.mp4"), pieces("a.m4a", "da.m4a")
    with tempfile.TemporaryDirectory(prefix="hometube-spy-") as d:
        spy = os.path.join(d, "leaks.so")
        source = os.path.join(os.path.dirname(os.path.abspath(__file__)), "leaks.c")
        subprocess.run(["cc", "-shared", "-fPIC", "-O1", "-o", spy, source, "-ldl"], check=True)
        todo = [(n, w, c) for n, c in FEATURES.items() for w in PROXIES] + [(n, "no proxy", c) for n, c in SWITCHES.items()]
        todo = [t for t in todo if a.only in f"{t[0]}, {t[1]}"]
        if not todo:
            raise SystemExit("There is no such check.")
        failed = 0
        with ThreadPoolExecutor(a.jobs) as pool:
            for (name, way, _), (bad, seen, tries) in zip(todo, pool.map(lambda t: check(app, spy, *t), todo)):
                print(f"{'FAILED' if bad else 'ok    '} {name}, {way}{f' (try {tries})' if tries > 1 else ''}", flush=True)
                for line in bad[:12] + ([f"  {s}" for s in seen[:60]] if a.show else []):
                    print(f"         {line[:260]}")
                failed += bool(bad)
    print(f"{len(todo) - failed} of {len(todo)} passed")
    sys.exit(bool(failed))


if __name__ == "__main__":
    main()

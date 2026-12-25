#!/usr/bin/env python3
"""Takes a picture of every page, and compares two sets of them.

    python3 tools/pages.py shoot FOLDER [--app PROGRAM] [--only WORD]
    python3 tools/pages.py compare BEFORE AFTER

For a change that must not alter how anything looks, take one set with the program from before the
change and one with the new one, right after each other: pages say things like "2 days ago" and some
go by the time of day, so old pictures go out of date. `compare` ends with an error when a page
differs, and leaves a picture with before, after and the difference in AFTER/differences.
"""

import argparse
import fcntl
import os
import shutil
import sys
import tempfile
from concurrent.futures import ThreadPoolExecutor

import standin
import window

WIDE, NARROW = (1440, 900), (640, 900)
CHANNEL = "channel:" + standin.PEOPLE[0][1]
VIDEO = "https://youtu.be/" + standin.vid(3)
BROKEN = "https://youtu.be/" + standin.vid(99)

PAGES = {
    "home": "home",
    "search": "search:cabin",
    "subscriptions": "subscriptions",
    "history": "history",
    "you": "you",
    "playlists": "playlists",
    "playlist-own": "list:L1",
    "playlist": "playlist:PLdemo",
    "later": "later",
    "liked": "liked",
    "downloads": "downloads",
    "folder": "downloads:Slow trips",
    "stats": "stats",
    "shorts": "shorts",
    "channel": CHANNEL,
    "watch": VIDEO,
    "watch-broken": BROKEN,
    "server": "server",
    "settings-general": "settings",
    "settings-look": "settings:theme",
    "settings-playback": "settings:player",
    "settings-network": "settings:network",
    "settings-data": "settings:data",
    "settings-profiles": "settings:profiles",
    "settings-focus": "settings:focus",
    "settings-privacy": "settings:privacy",
    "settings-sponsor": "settings:sponsor",
    "settings-downloads": "settings:downloads",
    "settings-keys": "settings:shortcuts",
}
# Pages that ask the server or show the library, so they can be empty, slow or broken.
CHANGING = ["home", "search", "subscriptions", "history", "you", "playlists", "later", "liked", "downloads", "stats", "channel", "playlist", "watch"]
# Where a video plays, as parts of the picture, in a wide and in a narrow window: it is never at
# the same moment twice.
PLAYING = {
    "watch": ((0.0, 0.12, 0.7, 0.76), (0.0, 0.1, 1.0, 0.55)),
    "shorts": ((0.41, 0.4, 0.73, 0.71), (0.12, 0.4, 0.81, 0.71)),
}


def jobs(only):
    out = []
    for name, page in PAGES.items():
        out.append((f"{name}.dark", page, "ok", "usual", WIDE, []))
        out.append((f"{name}.light", page, "ok", "usual", WIDE, ["--light"]))
        out.append((f"{name}.narrow", page, "ok", "usual", NARROW, []))
    for name in CHANGING:
        out.append((f"{name}.empty", PAGES[name], "ok", "none", WIDE, []))
        out.append((f"{name}.failed", PAGES[name], "failing", "usual", WIDE, []))
        out.append((f"{name}.loading", PAGES[name], "silent", "usual", WIDE, []))
    return [j for j in out if only in j[0]]


def shoot(folder, app, only):
    app = window.binary(app)
    os.makedirs(folder, exist_ok=True)
    work = os.path.join(tempfile.gettempdir(), f"hometube-pages-{os.getuid()}")
    os.makedirs(work, mode=0o700, exist_ok=True)
    lock = open(os.path.join(work, "lock"), "w")
    try:
        fcntl.flock(lock, fcntl.LOCK_EX | fcntl.LOCK_NB)
    except BlockingIOError:
        raise SystemExit("Pictures are being taken already; wait for that to end.")
    for left in os.scandir(work):
        if left.is_dir():
            shutil.rmtree(left.path, ignore_errors=True)
    servers = {m: standin.start(m, 28481 + i) for i, m in enumerate(("ok", "failing", "silent"))}

    def one(job):
        name, page, mood, lib, size, more = job
        out = os.path.abspath(os.path.join(folder, name + ".png"))
        if os.path.exists(out):
            os.remove(out)
        port = servers[mood].server_port
        # The same folder every time, because some pages show where it is.
        data = os.path.join(work, name)
        os.makedirs(data)
        try:
            if lib != "none":
                settings = {"update_check": False, "strict_server_only": True, "less_motion": True}
                standin.library(data, port, settings={**settings, "no_shorts": not name.startswith("shorts")})
                standin.downloads(data)
            args = ["--screenshot", out, "--server", f"127.0.0.1:{port}", *window.folders(data), "--open", page, "--frames", 240, *more]
            ok, said = window.run(app, args, size)
        finally:
            shutil.rmtree(data, ignore_errors=True)
        return name, ok and os.path.exists(out), said

    bad = 0
    # Each needs memory on the graphics chip, so not one for every processor.
    with ThreadPoolExecutor(min(11, max(2, (os.cpu_count() or 2) // 2))) as pool:
        for name, ok, said in pool.map(one, jobs(only)):
            if not ok:
                bad += 1
                print(f"{name}: no picture {' '.join(said)}")
    print(f"{len(jobs(only)) - bad} pictures in {folder}, {bad} failed")
    return bad == 0


def compare(before, after):
    from PIL import Image, ImageChops, ImageDraw

    a, b = ({f for f in os.listdir(d) if f.endswith(".png")} for d in (before, after))
    for f in sorted(a ^ b):
        print(f"{f}: only in one of them")
    odd = len(a ^ b)

    def one(f):
        x, y = (Image.open(os.path.join(d, f)).convert("RGB") for d in (before, after))
        if x.size != y.size:
            return f, 100.0
        part = PLAYING.get(f.split(".")[0]) if f.split(".")[1] in ("dark", "light", "narrow", "empty") else None
        if part:
            (w, h), box = x.size, part[x.width < 1000]
            for img in (x, y):
                ImageDraw.Draw(img).rectangle((box[0] * w, box[1] * h, box[2] * w, box[3] * h), fill="black")
        # Soft edges of letters may differ by a hair; a moved or recoloured thing differs by more.
        diff = ImageChops.difference(x, y).convert("L").point(lambda v: 255 if v > 24 else 0)
        share = 100.0 * diff.histogram()[255] / (x.width * x.height)
        if share > 0.02:
            where = os.path.join(after, "differences")
            os.makedirs(where, exist_ok=True)
            all_ = Image.new("RGB", (x.width * 3, x.height))
            for i, img in enumerate((x, y, diff.convert("RGB"))):
                all_.paste(img, (i * x.width, 0))
            all_.save(os.path.join(where, f))
        return f, share

    with ThreadPoolExecutor() as pool:
        for f, share in pool.map(one, sorted(a & b)):
            if share > 0.02:
                odd += 1
                print(f"{f}: {share:.2f}% is different")
    print(f"{len(a & b)} pages compared, {odd} differ")
    return odd == 0


def main():
    p = argparse.ArgumentParser(description=__doc__, formatter_class=argparse.RawDescriptionHelpFormatter)
    do = p.add_subparsers(dest="do", required=True)
    s = do.add_parser("shoot")
    s.add_argument("folder")
    s.add_argument("--app")
    s.add_argument("--only", default="")
    c = do.add_parser("compare")
    c.add_argument("before")
    c.add_argument("after")
    a = p.parse_args()
    sys.exit(0 if (shoot(a.folder, a.app, a.only) if a.do == "shoot" else compare(a.before, a.after)) else 1)


if __name__ == "__main__":
    main()

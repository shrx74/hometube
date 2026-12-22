"""Runs HomeTube for a check, off screen where that is possible.

With gamescope the window lives on a display that nobody sees but the real graphics chip still
draws it, so many can run at once and speeds are honest. Otherwise xvfb-run is used (slower, without
the graphics chip), and without either the window simply opens.
"""

import os
import shutil
import subprocess

ROOT = os.path.normpath(os.path.join(os.path.dirname(os.path.abspath(__file__)), ".."))


def binary(given=None):
    names = [given] if given else [os.path.join(ROOT, "target", k, "hometube") for k in ("release", "debug")]
    there = [n for n in names if os.path.isfile(n)]
    if not there:
        raise SystemExit("Build HomeTube first: cargo build --release")
    # The newest, so that an old build isn't tested by mistake.
    return os.path.abspath(max(there, key=os.path.getmtime))


def display():
    for tool in ("gamescope", "xvfb-run"):
        if shutil.which(tool):
            return tool
    return None


def folders(where):
    """The options that keep a run away from the real library and the real downloads."""
    return ["--data-dir", where, "--download-dir", os.path.join(where, "downloads")]


def command(app, args, size=(1440, 900), rate=60):
    if "--data-dir" not in args or "--download-dir" not in args:
        raise SystemExit("A check must never use the real library or downloads: add window.folders(...)")
    w, h = size
    start = {
        "gamescope": ["gamescope", "--backend", "headless", "-W", str(w), "-H", str(h), "-r", str(rate), "--expose-wayland", "--"],
        "xvfb-run": ["xvfb-run", "-a", "-s", f"-screen 0 {w}x{h}x24"],
        None: [],
    }[display()]
    return [*start, app, "--size", f"{w}x{h}", *map(str, args)]


def run(app, args, size=(1440, 900), rate=60, timeout=60):
    """Runs it to the end. Returns whether it ended well, and what it said about its speed."""
    try:
        done = subprocess.run(command(app, args, size, rate), capture_output=True, text=True, timeout=timeout)
    except subprocess.TimeoutExpired:
        return False, ["took too long"]
    said = done.stderr.splitlines()
    crash = next((i for i, l in enumerate(said) if "panicked" in l), None)
    if crash is not None:
        return False, said[crash:]
    return done.returncode == 0, [l for l in said if l.startswith("timings:")]

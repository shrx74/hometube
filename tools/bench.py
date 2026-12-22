#!/usr/bin/env python3
"""Measures how fast HomeTube is, with a small and a big invented library.

    python3 tools/bench.py [--app PROGRAM] [--only WORD] [--runs N]

Leave the computer alone while it runs, and compare only numbers from the same computer. The big
library has 500 channels, 3,000 videos in the history and 52 playlists. "Drawing" is the time the
app itself needs for a picture of its window; at 60 pictures a second there are 16.7 ms for all of
it. Memory is what only HomeTube uses, without what it shares with other programs.
"""

import argparse
import os
import re
import signal
import statistics
import subprocess
import tempfile
import time

import standin
import window

QUIET = {"update_check": False, "auto_update_tools": False, "strict_server_only": True, "muted": True, "autoplay": False, "notify_new": False}
SCROLL = "; ".join(
    [f"{90 + i * 12} wheel -3" for i in range(12)]
    + [f"{250 + i * 2} pan {-20 - i * 3}" for i in range(8)]
    + ["268 lift"]
    + [f"{330 + i * 12} wheel 3" for i in range(10)]
)


class Library:
    """A folder with a library in it, already in the form the app keeps it."""

    def __init__(self, app, port, big):
        self.dir = tempfile.TemporaryDirectory(prefix="hometube-bench-")
        standin.library(self.dir.name, port, big, QUIET)
        self.args = ["--server", f"127.0.0.1:{port}", *window.folders(self.dir.name), "--timings"]
        with tempfile.TemporaryDirectory() as t:
            window.run(app, [*self.args, "--writes", "--screenshot", os.path.join(t, "x.png"), "--frames", 30])
        assert os.path.exists(os.path.join(self.dir.name, "library.db")), "the library wasn't made"


def number(said, pattern):
    for line in said:
        if m := re.search(pattern, line):
            return float(m[1])
    return None


def start_time(app, lib, runs):
    got = []
    for _ in range(runs):
        with tempfile.TemporaryDirectory() as t:
            _, said = window.run(app, [*lib.args, "--screenshot", os.path.join(t, "x.png"), "--frames", 5])
        got.append(number(said, r"first frame after (\d+)"))
    return f"{statistics.median(got):.0f} ms (of {min(got):.0f} to {max(got):.0f})"


def scrolling(app, lib, page):
    with tempfile.TemporaryDirectory() as t:
        args = [*lib.args, "--screenshot", os.path.join(t, "x.png"), "--open", page, "--frames", 480, "--steps", "20 move 700 500; " + SCROLL]
        _, said = window.run(app, args)
    line = next((l for l in said if "interval" in l), "")
    if not line:
        return "no answer: " + " ".join(said)
    mean, p95, p99 = re.search(r"draw mean ([\d.]+) ms, p95 ([\d.]+) ms, p99 ([\d.]+)", line).groups()
    late = re.search(r"interval .*?p99 ([\d.]+) ms, max ([\d.]+)", line).groups()
    return f"drawing {mean} ms on average, slowest 1% {p99} ms; between pictures: slowest 1% {late[0]} ms, worst {late[1]} ms"


def family(pid):
    """The process that runs HomeTube itself, inside gamescope's."""
    found, todo = [], [pid]
    while todo:
        p = todo.pop()
        found.append(p)
        try:
            # Any of its threads may have started the next one.
            for thread in os.listdir(f"/proc/{p}/task"):
                with open(f"/proc/{p}/task/{thread}/children") as f:
                    todo += [int(c) for c in f.read().split()]
        except OSError:
            pass
    for p in found:
        try:
            if os.path.basename(os.readlink(f"/proc/{p}/exe")) == "hometube":
                return p
        except OSError:
            pass
    return None


def used(pid):
    with open(f"/proc/{pid}/stat") as f:
        parts = f.read().rsplit(")", 1)[1].split()
    ticks = (int(parts[11]) + int(parts[12])) / os.sysconf("SC_CLK_TCK")
    memory = 0
    with open(f"/proc/{pid}/smaps_rollup") as f:
        for line in f:
            if line.startswith(("Private_Clean", "Private_Dirty")):
                memory += int(line.split()[1])
    return ticks, memory / 1024


def resting(app, lib, page, settle=8, watch=12):
    """Opens it like a person would and then leaves it alone."""
    with tempfile.TemporaryFile("w+") as log:
        p = subprocess.Popen(window.command(app, [*lib.args, "--open", page]), stdout=log, stderr=log, start_new_session=True)
        try:
            time.sleep(settle)
            pid = family(p.pid)
            if not pid:
                return "it didn't start"
            a, _ = used(pid)
            time.sleep(watch)
            b, memory = used(pid)
        finally:
            os.killpg(p.pid, signal.SIGTERM)
            p.wait()
        log.seek(0)
        came = number(log.read().splitlines(), r"video plays after (\d+)")
    text = f"{100 * (b - a) / watch:.1f}% of one processor, {memory:.0f} MB"
    return text + (f", played after {came:.0f} ms" if came else "")


def main():
    p = argparse.ArgumentParser(description=__doc__, formatter_class=argparse.RawDescriptionHelpFormatter)
    p.add_argument("--app")
    p.add_argument("--only", default="")
    p.add_argument("--runs", type=int, default=5)
    a = p.parse_args()
    app = window.binary(a.app)
    port = standin.start().server_port
    small, big = Library(app, port, False), Library(app, port, True)
    print(f"Program: {os.path.getsize(app) / 1e6:.1f} MB. Shown through: {window.display() or 'a real window'}", flush=True)
    video = "https://youtu.be/" + standin.vid(20)
    tests = [
        ("start, small library", lambda: start_time(app, small, a.runs)),
        ("start, big library", lambda: start_time(app, big, a.runs)),
        ("scroll Home, small library", lambda: scrolling(app, small, "home")),
        ("scroll Home, big library", lambda: scrolling(app, big, "home")),
        ("scroll Subscriptions, big library", lambda: scrolling(app, big, "subscriptions")),
        ("scroll History, big library", lambda: scrolling(app, big, "history")),
        ("rest on Home, small library", lambda: resting(app, small, "home")),
        ("rest on Home, big library", lambda: resting(app, big, "home")),
        ("play a 1080p video", lambda: resting(app, small, video)),
    ]
    # One after the other: together they would slow each other down.
    for name, test in tests:
        if a.only in name:
            print(f"{name}: {test()}", flush=True)


if __name__ == "__main__":
    main()

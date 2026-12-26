#!/usr/bin/env python3
"""Takes the pictures that Pond is judged by: every scene by day and by night at three sizes, a crossing
frame by frame, and what the pointer and the keyboard bring up.

    cargo build -p pond-app --features pictures
    scripts/gallery.py [--out shots] [--only offer] [--sizes 860x600,520x440,1400x900] [--moods day,night]
"""

import argparse
import concurrent.futures
import os
import pathlib
import sys

from drive import ROOT, Pond

# What happens in each scene until its picture: commands of drive.rs.
SCENES = {
    "alone": ("alone", ["wait 6500"]),
    "offline": ("offline", ["wait 1500"]),
    "cant-look": ("cant-look", ["wait 1500"]),
    "walled": ("walled", ["wait 1500"]),
    "one": ("one", ["wait 5000"]),
    "three": ("three", ["wait 5000"]),
    "seven": ("seven", ["wait 5000"]),
    "twelve": ("twelve", ["wait 6000"]),
    "long-names": ("long-names", ["wait 5000"]),
    "first-offer": ("first-offer", ["wait 3000"]),
    "offer": ("offer", ["wait 3000"]),
    "first-meeting": ("first-meeting", ["wait 3500"]),
    "sending": ("sending", ["wait 5600"]),
    "receiving": ("receiving", ["wait 5000"]),
    "busy": ("busy", ["wait 5600"]),
    "folder": ("folder", ["wait 12000"]),
    "stalled": ("stalled", ["wait 9000"]),
    "declined": ("declined", ["wait 2700"]),
    "failed": ("failed", ["wait 6300"]),
    "received": ("received", ["wait 13000"]),
    "full": ("full", ["wait 19000"]),
    "queue": ("queue", ["wait 2000"]),
    "offers": ("offers", ["wait 2600"]),
    "pointing": ("three", ["wait 5000", "move {pad}", "wait 400"]),
    "has-it": ("sending", ["wait 11000"]),
    "dragging": ("seven", ["wait 5000", "file-drag {mid} {low} /x/harbour.mov", "wait 150",
                           "file-drag {pad} /x/harbour.mov", "wait 500"]),
    "who-is-it-for": ("three", ["wait 4000", "file-drag 40 {low} /x/a.jpg|/x/b.jpg|/x/c.jpg", "wait 200",
                                "file-drop 40 {low}", "wait 700"]),
    "settings": ("seven", ["wait 5000", "click {mid} {foot}", "wait 700"]),
    "keyboard": ("three", ["wait 5000", "key tab", "wait 400"]),
    "stop": ("sending", ["wait 5000", "key tab", "key tab", "key tab", "key tab", "wait 400"]),
    "quitting": ("sending", ["wait 5000", "key cmd-q" if sys.platform == "darwin" else "key ctrl-q", "wait 600"]),
}


def take(exe, out, title, scene, commands, mood, size, less_motion=False):
    w, h = map(int, size.split("x"))
    spots = dict(mid=w // 2, low=int(h * 0.72), high=int(h * 0.35), foot=h - 40,
                 # Over somebody, whose place depends on the size.
                 pad="930 500" if w == 1400 else f"{w // 2} {int(h * 0.35)}")
    with Pond(exe, scene, mood, size, less_motion=less_motion) as pond:
        for command in commands:
            pond.send(command.format(**spots))
        return pond.shot(out / f"{title}-{mood}-{size}.png")


def film(exe, out, mood):
    """A file that takes a few seconds, from the moment it is let go until it is there."""
    with Pond(exe, "three", mood) as pond:
        for command in ["wait 4500", "file-drag 600 260 /x/harbour.mov", "wait 400"]:
            pond.send(command)
        pond.shot(out / f"crossing-{mood}-00.png")
        pond.send("file-drop 600 260")
        for at in range(1, 16):
            pond.send("wait 130" if at < 5 else "wait 800")
            pond.shot(out / f"crossing-{mood}-{at:02}.png")


def main():
    parser = argparse.ArgumentParser(description=__doc__, formatter_class=argparse.RawDescriptionHelpFormatter)
    parser.add_argument("--exe", default=os.environ.get("POND_EXE", str(ROOT / "target/debug/pond")))
    parser.add_argument("--out", default=str(ROOT / "shots"))
    parser.add_argument("--only", default="")
    parser.add_argument("--sizes", default="860x600,520x440,1400x900")
    parser.add_argument("--moods", default="day,night")
    args = parser.parse_args()
    out = pathlib.Path(args.out)
    only = [name for name in args.only.split(",") if name]
    with concurrent.futures.ThreadPoolExecutor(6) as pool:
        work = []
        for mood in args.moods.split(","):
            for title, (scene, commands) in SCENES.items():
                if only and title not in only:
                    continue
                for size in args.sizes.split(","):
                    work.append(pool.submit(take, args.exe, out, title, scene, commands, mood, size))
            if not only or "less-motion" in only:
                work.append(pool.submit(take, args.exe, out, "less-motion", "sending", ["wait 5600"], mood,
                                        "860x600", True))
            if not only or "crossing" in only:
                work.append(pool.submit(film, args.exe, out, mood))
        for done in concurrent.futures.as_completed(work):
            done.result()
    print(f"{len(work)} pictures and films in {out}")


if __name__ == "__main__":
    main()

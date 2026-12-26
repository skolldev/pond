#!/usr/bin/env python3
"""Two real Ponds on this computer, used through their windows: they find each other over the network,
hand each other files and a folder, and what arrived is compared with what was sent.

    cargo build --release -p pond-app --features pictures
    scripts/two-ponds.py [--exe target/release/pond] [--out shots/two-ponds]

Both run unseen, each with a throwaway home and folder. It takes about half a minute, leaves pictures
of both windows at each step, and stops both at the end, whatever happens.
"""

import argparse
import hashlib
import os
import pathlib
import socket
import subprocess
import sys
import tempfile
import time

from drive import ROOT, Pond


# As `state` tells them.
MIRA, SAM = "Mira’s-MacBook-Air", "Sam’s-MacBook-Pro"


def free_port():
    with socket.socket() as s:
        s.bind(("", 0))
        return s.getsockname()[1]


def tree(top):
    """Everything under `top`: its path, its kind, whether it can be run, and its hash."""
    found = {}
    for path in sorted([top, *top.rglob("*")]):
        name = str(path.relative_to(top.parent))
        if path.is_dir():
            found[name] = "folder"
        else:
            with open(path, "rb") as f:
                found[name] = (hashlib.file_digest(f, "sha256").hexdigest(), bool(path.stat().st_mode & 0o100))
    return found


def stretch(path, size):
    """Makes a file longer, with a hole that takes no room on this disk."""
    if sys.platform != "win32":
        os.truncate(path, size)
        return
    # Windows wants to be told that a file may have holes, and Python fills them when it truncates.
    subprocess.run(["fsutil", "sparse", "setflag", str(path)], check=True, stdout=subprocess.DEVNULL)
    with open(path, "r+b") as f:
        f.seek(size - 1)
        f.write(b"\0")


def make_files(place):
    place.mkdir()
    film = place / "harbour.mov"
    with open(film, "wb") as f:
        for _ in range(400):
            f.write(os.urandom(1_000_000))
    folder = place / "Iceland, day 3"
    (folder / "raw/late").mkdir(parents=True)
    (folder / "nothing yet").mkdir()
    for n in range(300):
        (folder / f"raw/IMG_{n:04}.dng").write_bytes(os.urandom(n * 997))
    (folder / "raw/late/Þingvellir 🏔.txt").write_text("cold")
    (folder / "empty").touch()
    (folder / "resize.sh").write_text("#!/bin/sh\n")
    (folder / "resize.sh").chmod(0o755)
    photos = [place / f"sunset {n}.jpg" for n in range(3)]
    for photo in photos:
        photo.write_bytes(os.urandom(2_000_000))
    long = place / "whole trip.mov"
    long.touch()
    stretch(long, 12_000_000_000)
    regatta = place / "regatta.mov"
    regatta.write_bytes(film.read_bytes())
    stretch(regatta, 6_000_000_000)
    return film, folder, photos, long, regatta


class Two:
    def __init__(self, out):
        self.out = out
        self.step = 0
        self.ponds = {}
        self.began = time.monotonic()

    def both(self, ms):
        """Lets time pass on both sides at once, as nearly as a script can."""
        until = time.monotonic() + ms / 1000
        while time.monotonic() < until:
            for pond in self.ponds.values():
                pond.send("wait 33")

    def until(self, what, done, seconds=15):
        until = time.monotonic() + seconds
        while not done():
            if time.monotonic() > until:
                self.shot("stuck")
                states = {name: pond.state() for name, pond in self.ponds.items()}
                sys.exit(f"never happened: {what}. {states}")
            self.both(30)
        print(f"{time.monotonic() - self.began:5.1f} s  {what}", flush=True)

    def shot(self, title):
        self.step += 1
        for name, pond in self.ponds.items():
            pond.shot(self.out / f"{self.step:02}-{title}-{name}.png")


def check(what, holds):
    if not holds:
        sys.exit(f"wrong: {what}")
    print(f"         {what}", flush=True)


def main():
    parser = argparse.ArgumentParser(description=__doc__, formatter_class=argparse.RawDescriptionHelpFormatter)
    parser.add_argument("--exe", default=os.environ.get("POND_EXE", str(ROOT / "target/release/pond")))
    parser.add_argument("--out", default=str(ROOT / "shots/two-ponds"))
    args = parser.parse_args()
    out = pathlib.Path(args.out)
    out.mkdir(parents=True, exist_ok=True)
    for old in out.glob("*.png"):
        old.unlink()
    with tempfile.TemporaryDirectory(prefix="pond-two-") as scratch:
        scratch = pathlib.Path(scratch)
        files = make_files(scratch / "from")
        two = Two(out)
        try:
            run(two, args, scratch, *files)
        finally:
            for pond in two.ponds.values():
                pond.close()
        print(f"{time.monotonic() - two.began:5.1f} s  all as it should be. Pictures in {out}")


def run(two, args, scratch, film, folder, photos, long, regatta):
    port = free_port()

    def open_mira():
        two.ponds["mira"] = Pond(args.exe, home=scratch / "mira", name=MIRA.replace("-", " "), mood="night", port=port)
        return two.ponds["mira"]

    def open_sam():
        two.ponds["sam"] = Pond(args.exe, home=scratch / "sam", name=SAM.replace("-", " "), port=free_port())
        return two.ponds["sam"]

    def pads(pond):
        found = (pad.rsplit("@", 1) for pad in pond.state()["pads"].split("|") if pad)
        return {name: at.replace(",", " ") for name, at in found}

    def see_each_other():
        return SAM in pads(mira) and MIRA in pads(sam)

    def give(pond, *paths):
        # Onto the other one, and nobody else: there may be more Ponds on this network. When one of
        # them comes, the pads make room, so it is aimed until it is right.
        other = SAM if pond is mira else MIRA
        for _ in range(20):
            at = pads(pond)[other]
            pond.send(f"file-drag {at} {'|'.join(map(str, paths))}")
            pond.send("wait 250")
            if pond.state()["aim"] == other:
                pond.send(f"file-drop {at}")
                return
        sys.exit(f"wrong: a file can't be held over {other}")

    def press(pond, *keys):
        for key in keys:
            pond.send(f"key {key}")

    mira, sam = open_mira(), open_sam()
    miras, sams = scratch / "mira/received", scratch / "sam/received"
    two.until("they see each other", see_each_other)
    two.both(1200)
    two.shot("met")

    # The first file between the two: both see the same words, and Mira says yes.
    give(sam, film)
    two.until("Mira is asked", lambda: mira.state()["asked"] == "1" and sam.state()["words"])
    check(f"both see “{mira.state()['words']}”", mira.state()["words"] == sam.state()["words"])
    two.both(700)
    two.shot("asked")
    press(mira, "tab", "tab", "enter")
    for part in range(3):
        two.both(330)
        two.shot(f"crossing-{part}")
    two.until("the film is there", lambda: mira.state()["received"] == "1" and sam.state()["transfers"] == "0")
    two.shot("there")
    check("the film is the same, byte for byte", tree(film) == tree(miras / film.name))

    # A folder back. Now they know each other, so no words, and Sam always accepts from now on.
    give(mira, folder)
    two.until("Sam is asked", lambda: sam.state()["asked"] == "1")
    check("they have met, so there are no words", not sam.state()["words"] and not mira.state()["words"])
    two.both(600)
    press(sam, "tab", "space")
    sam.send("wait 200")
    two.shot("folder-asked")
    press(sam, "tab", "tab", "enter")
    two.until("the folder is there", lambda: sam.state()["received"] == "1" and mira.state()["transfers"] == "0")
    check("the folder is the same, with all that is in it", tree(folder) == tree(sams / folder.name))

    give(mira, *photos)
    two.until("three photos came without a question",
              lambda: sam.state()["received"] == "2" and mira.state()["transfers"] == "0")
    check("they are the same", all(tree(photo) == tree(sams / photo.name) for photo in photos))
    two.shot("without-asking")

    # The same film again: Mira says no.
    give(sam, film)
    two.until("Mira is asked again", lambda: mira.state()["asked"] == "1")
    two.both(500)
    press(mira, "tab", "tab", "enter")
    two.until("she says no", lambda: sam.state()["transfers"] == "0")
    two.shot("declined")

    # Sam quits in the middle of something long, and comes back.
    give(sam, long)
    two.until("Mira is asked about something long", lambda: mira.state()["asked"] == "1")
    two.both(500)
    press(mira, "tab", "tab", "tab", "enter")
    two.until("it is under way", lambda: int(mira.state()["arrived"]) > 500_000_000)
    two.shot("under-way")
    press(sam, "cmd-q" if sys.platform == "darwin" else "ctrl-q")
    sam.send("wait 500")
    two.shot("quit-asked")
    press(sam, "tab", "enter")
    del two.ponds["sam"]
    before = time.monotonic()
    code = sam.process.wait(timeout=10)
    check(f"Sam’s Pond stopped by itself after {time.monotonic() - before:.1f} s", code == 0)
    sam.close()
    two.until("Mira hears of it, and Sam’s pad sinks",
              lambda: mira.state()["transfers"] == "0" and SAM not in pads(mira))
    two.shot("sam-left")
    check("nothing half-received is left", [path.name for path in miras.iterdir()] == [film.name])
    sam = open_sam()
    two.until("Sam is back", see_each_other)
    give(sam, film)
    two.until("Mira is asked without words", lambda: mira.state()["asked"] == "1" and not mira.state()["words"])
    two.both(500)
    press(mira, "tab", "tab", "tab", "enter")
    two.until("the film is there twice", lambda: mira.state()["received"] == "2")
    two.both(900)
    two.shot("back")
    again = miras / "harbour 2.mov"
    check("and neither was overwritten", again.exists() and tree(film)[film.name] == tree(again)[again.name])

    # Mira's Pond dies in the middle of a file, and is opened again. She is asked again, and until she
    # says yes, Sam's window doesn't pretend that anything is over there.
    give(sam, regatta)
    two.until("Mira is asked about the regatta", lambda: mira.state()["asked"] == "1")
    two.both(500)
    press(mira, "tab", "tab", "tab", "enter")
    two.until("a part of it is there", lambda: int(sam.state()["arrived"]) > 1_000_000_000)
    mira.process.kill()
    mira.close()
    del two.ponds["mira"]
    two.both(600)
    two.shot("mira-died")
    mira = open_mira()
    two.until("Mira is asked again after the restart", lambda: mira.state()["asked"] == "1")
    two.until("Sam waits for a yes", lambda: sam.state()["busy"] == "false")
    check("nothing is said to be there", sam.state()["arrived"] == "0")
    two.both(1500)
    two.shot("asked-afresh")
    press(mira, "tab", "tab", "tab", "enter")
    two.until("it sets out again", lambda: int(sam.state()["arrived"]) > 0)
    for _ in range(5):
        told, there = int(sam.state()["arrived"]), int(mira.state()["arrived"])
        if mira.state()["busy"] == "true":
            check(f"Sam is told of {told / 1e9:.2f} GB, and Mira has {there / 1e9:.2f}", told <= there)
        two.both(150)
    two.shot("afresh")
    # Six gigabytes take a slow disk a while.
    two.until("the regatta is there",
              lambda: mira.state()["received"] == "1" and sam.state()["transfers"] == "0", seconds=90)
    check("it is the same, byte for byte", tree(regatta) == tree(miras / regatta.name))
    check("and nothing half-received is left", not list(miras.glob(".pond-*")))
    for name in list(two.ponds):
        pond = two.ponds.pop(name)
        pond.close()
        check(f"{name}’s Pond stopped cleanly", pond.process.returncode == 0)


if __name__ == "__main__":
    main()

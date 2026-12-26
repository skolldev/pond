#!/usr/bin/env python3
"""Uses Pond from a script and takes pictures of its window, which is never shown.

    scripts/drive.py [--scene three] [--mood day|night] [--size 860x600] [--out shots] <<'END'
    wait 1500
    shot three
    file-drag 300 200 /tmp/harbour.mov
    wait 200
    shot over a pad
    file-drop 300 200
    film crossing 12 250
    END

Each line is a command of crates/app/src/drive.rs, or `shot NAME`, which writes OUT/NAME.png in
physical pixels, or `film NAME COUNT MS`, which writes COUNT pictures MS apart. It takes a build with
`cargo build -p pond-app --features pictures`.

With a scene, time stands still between commands and `wait` steps through it, so a script always
gives the same pictures. Without one the real engine runs, in real time, with a throwaway home and
folder unless --home says otherwise.
"""

import argparse
import os
import pathlib
import queue
import subprocess
import sys
import tempfile
import threading

ROOT = pathlib.Path(__file__).resolve().parent.parent


class Pond:
    """One running Pond. Leaves it, and nothing else, when done."""

    def __init__(self, exe, scene=None, mood="day", size="860x600", home=None, less_motion=False, name=None,
                 port=None):
        self.scratch = tempfile.TemporaryDirectory(prefix="pond-drive-")
        place = pathlib.Path(home or self.scratch.name)
        env = dict(os.environ, POND_DRIVE="1", POND_MOOD=mood, POND_HOME=str(place / "home"),
                   POND_FOLDER=str(place / "received"))
        env.pop("POND_DEMO", None)
        (place / "received").mkdir(parents=True, exist_ok=True)
        if scene:
            env["POND_DEMO"] = scene
        if less_motion:
            env["POND_LESS_MOTION"] = "1"
        if name:
            env["POND_NAME"] = name
        if port:
            env["POND_PORT"] = str(port)
        # Not every Python on Windows starts a program by a relative path with slashes.
        self.process = subprocess.Popen([str(pathlib.Path(exe).resolve())], stdin=subprocess.PIPE, stdout=subprocess.PIPE,
                                        stderr=None, env=env, encoding="utf-8")
        self.answers = queue.Queue()
        threading.Thread(target=self._listen, daemon=True).start()
        self.send("size " + size.replace("x", " "))

    def _listen(self):
        for line in self.process.stdout:
            if line.startswith("drive: "):
                self.answers.put(line)
            elif line.startswith("state: "):
                self._state = dict(pair.split("=", 1) for pair in line.split()[1:])
            else:
                print(line, end="", flush=True)
        self.answers.put(None)

    def send(self, line):
        self.process.stdin.write(line + "\n")
        self.process.stdin.flush()
        if self.answers.get(timeout=60) is None:
            raise SystemExit(f"pond exited at `{line}`")

    def state(self):
        """What the window knows: see `state` in drive.rs."""
        self.send("state")
        return self._state

    def shot(self, file):
        file = pathlib.Path(file).resolve()
        file.parent.mkdir(parents=True, exist_ok=True)
        file.unlink(missing_ok=True)
        self.send(f"picture {file}")
        if not file.exists():
            raise SystemExit("no picture: build with `--features pictures`")
        return file

    def close(self):
        try:
            self.process.stdin.close()
            self.process.wait(timeout=30)
        except (OSError, subprocess.TimeoutExpired):
            self.process.kill()
            self.process.wait()
        self.scratch.cleanup()

    def __enter__(self):
        return self

    def __exit__(self, *_):
        self.close()


def main():
    parser = argparse.ArgumentParser(description=__doc__, formatter_class=argparse.RawDescriptionHelpFormatter)
    parser.add_argument("--exe", default=os.environ.get("POND_EXE", str(ROOT / "target/debug/pond")))
    parser.add_argument("--out", default=str(ROOT / "shots"))
    parser.add_argument("--scene")
    parser.add_argument("--mood", choices=["day", "night"], default="day")
    parser.add_argument("--size", default="860x600")
    parser.add_argument("--home")
    parser.add_argument("--less-motion", action="store_true")
    args = parser.parse_args()
    out = pathlib.Path(args.out)
    with Pond(args.exe, args.scene, args.mood, args.size, args.home, args.less_motion) as pond:
        for line in map(str.strip, sys.stdin):
            if not line or line.startswith("#"):
                continue
            name, _, rest = line.partition(" ")
            if name == "shot":
                print(pond.shot(out / f"{rest}.png"))
            elif name == "film":
                title, count, step = rest.rsplit(" ", 2)
                for at in range(int(count)):
                    print(pond.shot(out / f"{title}-{at:02}.png"))
                    pond.send(f"wait {step}")
            else:
                pond.send(line)


if __name__ == "__main__":
    main()

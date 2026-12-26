# Pond

Hand a file to someone nearby.

![Four lily pads on jade water, each a computer. A small white sheet is on its way from one to another.](docs/pond.png)

Your network is a small, still pond, and everyone on it with Pond open floats there. Drop a file on somebody. Their Pond asks them, they say yes, and the file crosses the water into their Downloads. It works for any file, for many at once, and for whole folders.

There is no account, no server and no cloud. Pond talks to nothing but the other Ponds on your network.

## Run it

Download the zip from the latest release, if there is one, and put Pond in Applications. It isn't signed by a developer known to Apple, so macOS stops it the first time: allow it in System Settings, under Privacy & Security.

To build it yourself, you need a Mac with macOS 12 or newer, Xcode's command line tools, and Rust from [rustup.rs](https://rustup.rs). The right version of Rust installs itself.

```sh
scripts/bundle.sh          # makes dist/Pond.app
open dist/Pond.app
```

Open it on two computers on the same network. The first time, macOS asks whether Pond may find devices on the local network, and, if the firewall is on, whether it may accept connections. It needs both.

If somebody doesn't appear, click your own pad: there you can connect to the address that their Pond shows. The app is signed only for the Mac that built it, so build it on each, or allow it by hand in System Settings, under Privacy & Security.

## How it keeps files safe

- **Nothing arrives uninvited.** You say yes to each file, unless you chose to always accept from that device.
- **Everything is encrypted between the two devices**, with keys that never leave them. The first time two devices meet, both screens show the same two words. If they match when you are asked, nobody is in between. When you send, the file goes out as soon as the other side says yes, so for something secret, look at both screens first.
- **Every file is checked** against its fingerprint before it gets its name. Until then it lies in a hidden folder, so half a file never looks like a whole one.
- **Nothing is overwritten.** A second `photo.jpg` becomes `photo 2.jpg`.
- **A lost connection picks up where it stopped**, if it is back within two minutes.

Links to other places (symbolic links) aren't sent. An app that has them inside arrives broken, so zip apps first.

[docs/protocol.md](docs/protocol.md) has the details.

## Work on it

| | |
|---|---|
| `crates/core` | Finds the others and moves the files. Knows nothing of windows. |
| `crates/water` | The surface of the pond, its light and its leaves. Also draws the icon. |
| `crates/app` | The window, with [GPUI](https://gpui.rs). |

[PRODUCT.md](PRODUCT.md) says what Pond promises, and [DESIGN.md](DESIGN.md) how it looks and moves.

```sh
POND_DEMO=three cargo run --release -p pond-app     # the window with a scripted pond, no network
cargo test --workspace
cargo clippy --workspace --all-targets -- -D warnings
```

Two real Ponds that find each other, send files and a folder through their windows, and compare what arrived, with pictures of each step in `shots/`:

```sh
cargo build --release -p pond-app --features pictures
scripts/two-ponds.py
```

To make a release, set the version in `Cargo.toml`, commit it, and push a tag with the same number, such as `v0.2.0`. CI tests it, builds `Pond.app` for Macs with Apple silicon, and puts it in a draft release for you to look at and publish.

`POND_HOME`, `POND_FOLDER`, `POND_NAME` and `POND_PORT` keep a trial run apart from your own Pond.

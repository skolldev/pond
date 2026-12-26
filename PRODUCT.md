# Pond

**Hand a file to someone nearby.** That is the whole job.

Your network is a small, still pond, and everyone on it with Pond open floats there. Drop a file on somebody and it crosses the water to them.

## Who, and when

Two people in one room, or one person with two computers. They have a file in Finder and want it over there now, without a cable, an account, a cloud or a chat app. They open Pond a few times a week, for ten seconds.

## Promises

1. **One job.** No chat, no history, no sync, no clipboard sharing, no remote folders.
2. **Nothing leaves the network.** No server, account, telemetry or update check. The app makes no connection except to peers on the local network.
3. **Private and authenticated.** Every byte is encrypted between the two devices. The first time two devices meet, both screens show the same two words, so that the receiver knows who asks before saying yes. They don't hold the sender's file back: it goes to whoever says yes. A sender who isn't sure whose pad that is should compare the words first, and can stop.
4. **Nothing arrives uninvited.** The receiver says yes first, unless they chose to always accept from that device.
5. **Never lose or damage a file.** Nothing is overwritten, a half-received file never looks like a finished one, and a dropped connection picks up where it stopped.
6. **Honest progress.** What moves on the water is what moved on the wire.

## The first ten seconds

Open Pond on two computers: each sees the other appear, with no setup. Drag a file onto the other one. It asks, they accept, the file crosses, and it is in their Downloads.

## Done well means

- Any file, any size, many files, whole folders with their structure. A 50 GB file uses no more memory than a small one.
- As fast as the network. Encryption and disk work must not be the bottleneck on 2.5 gigabit Ethernet.
- Everything works from the keyboard and with a screen reader, and with less motion.
- An idle window costs nothing: no frames drawn, no CPU used.

macOS and Windows are the platforms. On each, Pond behaves as an app of that system does. The code stays portable to Linux wherever that is free.

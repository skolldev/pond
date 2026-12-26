# Protocol, version 1

What two Ponds say to each other. The receiver treats every byte as hostile until the handshake proves who sent it, and every name and number as hostile even after that.

## Identity

Each device makes one X25519 key pair at first launch and keeps the private half in its home directory, readable by its user only. `PeerId` is the BLAKE3 hash of the public key. Names are labels and prove nothing.

## Discovery

mDNS, service `_pond._tcp.local.`, on every usable interface, IPv4 and IPv6. The TXT record holds `v=1`, `id` (hex PeerId), `name` and `kind`. What it says is a hint only: a connection to a peer is valid only if the key it proves hashes to the `id` that was announced. So nobody is shown before they have answered a call and proved that key, with one exception below, and from then on each is greeted every 4 seconds or so by a short connection, unless it greets us first. A device that says goodbye leaves at once, and one that stops answering leaves within about 15 seconds. Lost multicast makes nobody disappear, and an announcement keeps nobody there who doesn't answer. Network changes, sleep and wake are survived without a restart.

A device also calls its own address now and then. If that fails, a firewall keeps others away, and the user is told. Another Pond on the same computer, as when two people share it, is called over the loopback interface first, where no firewall is in the way.

Where multicast is blocked, the user can give an address (`host` or `host:port`). The default port is 47800, and the next free one when it is taken: without a port in the address, 47800 to 47804 are tried. Addresses that worked are tried again at the next start.

## Channel

TCP, then Noise `XX` with X25519, AES-GCM and SHA-256 (the `snow` crate with its `ring` resolver), with the prologue `pond/1`. Handshake messages have their length in two bytes in front, as all others do.

The first handshake message carries one byte, the version: 1. A Pond of another version answers it with a message of one byte, its own version, and closes. Nobody can trust that byte, but all it does is explain why nothing comes of this: a device that is announced with another `v`, and answers a call in this way, is shown by the name in its announcement. It is always shown as a stranger, for it has proved nothing, and never in place of a device that has proved its key and still answers.

After the handshake a message is encrypted as a body followed by one byte that says what it is. The body comes first so that file data can be decrypted to where it is wanted. Numbers are big-endian.

| | | Body |
|--:|---|---|
| 0 | still here | |
| 1 | hello | flags (1: I know you, 2: I am leaving), 1 for a laptop, port (u16), name |
| 2 | commit | BLAKE3 of the caller's nonce. A transfer follows |
| 3 | nonce | 32 bytes |
| 4 | reveal | 32 bytes |
| 5 | withdraw | transfer id |
| 6 | offer | the next piece of the offer |
| 7 | offered | |
| 8 | asking | two bytes, which words the receiver shows; or nothing |
| 9 | accept | file (u32), bytes of it (u64) |
| 10 | data | bytes of the current file |
| 11 | hash | BLAKE3 of the current file, which ends here |
| 12 | sent | |
| 13 | got | bytes written in all (u64) |
| 14 | end | how: 0 arrived, 1 declined, 2 cancelled, 3 busy, 4 no room (needed, free: u64), 5 can't read (name), 6 can't write, 7 changed (name), 8 lost |
| 15 | about | transfer id |

**Hello** comes first, from both sides, the caller's first. A connection that ends after that was a greeting. `I know you` means that the speaker remembers the other from an earlier transfer. If either side doesn't, it is first contact.

## The two words

On first contact both sides show the same two words, from two lists of 128 plain, distinct, friendly English words (an adjective and a thing from nature: "quiet heron"), 14 bits together. A plain hash of the handshake would let someone in the middle search for keys that give matching words, so the words are committed to first, inside the channel:

1. The sender says `commit = BLAKE3(nonce_s)`, with a random 32-byte nonce, and then its whole offer.
2. The receiver finds a place for the question (see the limits below), and only then says `nonce_r`.
3. The sender reveals `nonce_s`. The receiver checks it against the commitment, and closes on a mismatch.
4. Both derive the words from `BLAKE3-derive("pond/1 words", handshake_hash || nonce_s || nonce_r)`. The receiver asks its user, and `asking` says which words it shows. The sender shows them only if it has worked out the same itself.

Whoever learns both nonces knows the words before anybody sees them. So somebody in the middle, who has the words on one screen, could hang up and call again until the other screen gets the same ones. That is why each exchange costs something:

- The receiver tells its nonce only to somebody who then has a place among the questions, and a question that ends in any other way than by the user's answer keeps its place taken for ten minutes. That is eight guesses in ten minutes, at 1 in 16384 each: for an even chance somebody has to go on for ten days, while the sender waits.
- The sender takes part in at most four exchanges for one sending, and then gives up.

There is one exchange for each question, not for each connection. If the connection is lost while the receiver is asked, both sides keep their words. Only a receiver that was restarted before the answer needs new ones, and then both windows show those.

A receiver that says yes, or claims that they have met, without an exchange gets nothing from a sender that doesn't know it. Once the receiver has accepted, both sides remember the other's key, and the words are not shown again for it. If the sender's user stops that first transfer, the sender forgets it again.

**What the words don't do.** They protect the receiver, who compares them before saying yes. The sender's window shows them too, but the file goes out as soon as the other side says yes. A device that has taken somebody's name, and says yes at once, has the file before anybody could compare anything. Whoever sends something secret to a device for the first time has to look at the words on the other screen, or ask, and stop if they differ or don't come up there.

## A transfer

One connection per transfer.

1. **Offer**, sender: a random 16-byte transfer id, and the manifest: for each entry its flags (1: folder, 2: executable), the folder it is in (u32: 0 for none, or one more than that entry's place in the manifest), its size (u64), modification time (i64 seconds, u32 nanoseconds), and its name with its length (u16) in front. A folder comes before what is in it. So a path is a chain of single names, and none is sent twice. It is bounded: at most 200,000 entries, 64 MiB and 100 folders deep, and it is read incrementally.
2. **Answer**, receiver, after the exchange above if this is first contact: declined with a reason, or accepted with the point to go on from. Files go in order, so one point is enough: how many files are whole, and how many bytes of the next are there.
3. **Data**, sender: files in manifest order, in messages of the largest useful size, and after each file its BLAKE3 hash over all of it. The receiver acknowledges bytes written at least every 100 ms: the sender's progress is what the receiver has, not what was put on the wire.
4. **Done**, receiver: after every file is checked and in its final place. Only then has it arrived.

Either side can cancel, and says so. Whoever hears an `end` answers with one, and then closes, so that it is known to have been heard. A sender that cancels while there is no connection calls again for up to 10 seconds, to `withdraw`. A keepalive passes every 2 seconds in both directions, also while waiting for an answer, and 8 seconds of silence is a lost connection.

**Resuming.** After a lost connection the sender tries again for up to 2 minutes, with the same transfer id. If the same key had that transfer accepted, with the same offer to the byte, the receiver carries on without asking, from the bytes it holds. It remembers for 5 minutes how a transfer ended, for a sender that missed the end. Before the receiver has answered, the sender gives up after 10 seconds instead. The receiver waits a quarter longer than the sender, and as long as it has told nobody a yes, a quarter longer than those 10 seconds. After the receiver was restarted it starts afresh, and asks again. The sender's window then goes back to waiting for an answer, and what had arrived counts for nothing.

A receiver whose transfer has no connection doesn't only wait. While the sender's device is there, it calls every few seconds and asks `about` the transfer. `still here` means that the sender means to go on, and an `end` that it doesn't, or knows nothing of it, as after it was restarted. So a question whose sender has given up, while the receiver slept, goes away as soon as both are awake.

If a file changes while it is sent, the transfer fails for that reason rather than deliver a mixture.

## Putting files down

- Bytes go to a hidden directory `.pond-<transfer id>` inside the destination, and are renamed into place at the end. Nothing half-received ever has the real name.
- Nothing is ever overwritten: `photo.jpg` becomes `photo 2.jpg`. The check and the rename are one atomic step.
- Path components that are empty, `.`, `..`, absolute, contain a separator or NUL, or are too long are refused, and the whole offer with them. Names that Windows can't hold are changed there. Names that would hide or disguise a file (control characters, bidirectional overrides, letters that can't be seen, rows of spaces or of anything that looks like them) are cleaned before they are shown or written. Names that are the same here, though they differed there, are numbered. That goes by full case folding, as on a Mac's disk, where `Straße` and `STRASSE` are one name.
- Symbolic links are not followed or sent, and are never written through. Nothing says that they were left out, and an app bundle that needs them arrives without.
- Received files are marked as coming from elsewhere, as a browser marks a download: with the quarantine attribute on macOS, and with `Zone.Identifier` on Windows.
- Room on the disk is checked before accepting. What other transfers still have to write there doesn't count as free. Running out later fails cleanly.

## Limits against strangers

A handshake has 5 seconds. At most 32 callers may be shaking hands or still have to say what they want, and one more pushes out the oldest. At most 8 strangers may be sending an offer, which must be whole within a minute. All their offers together, those that come in and those that wait for an answer, may have 128 MiB, of which the first 64 KiB of each don't count.

A stranger has one open question at a time, and there are 8 places in all. The user's answer frees a place at once. If the question ends in another way, because it is cancelled, or the connection is lost, or the exchange of nonces is broken off, the place stays taken for ten minutes, and that stranger may ask again only after 2 seconds, then 4, then 8 and so on. Whoever finds no place is told `busy`, and an honest sender tries again every second or so until its user stops it. So it also asks its next question only after the first is answered. A device that we know but that doesn't know us needs a place too, since its question shows words. A connection that breaks the protocol is closed without an answer. No input may panic, or allocate what the sender merely claims.

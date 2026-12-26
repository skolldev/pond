//! Somebody who speaks the protocol from `docs/protocol.md`, but needn't keep to it. Written apart
//! from the engine, so that both can't have the same mistake.

use std::io::{Read, Write};
use std::net::{TcpListener, TcpStream};
use std::time::Duration;

use pond_core::{PeerId, TransferId};
use snow::{Builder, TransportState};

pub const STILL: u8 = 0;
pub const HELLO: u8 = 1;
pub const COMMIT: u8 = 2;
pub const NONCE: u8 = 3;
pub const REVEAL: u8 = 4;
pub const WITHDRAW: u8 = 5;
pub const OFFER: u8 = 6;
pub const OFFERED: u8 = 7;
pub const ASKING: u8 = 8;
pub const ACCEPT: u8 = 9;
pub const DATA: u8 = 10;
pub const HASH: u8 = 11;
pub const SENT: u8 = 12;
pub const GOT: u8 = 13;
pub const END: u8 = 14;
pub const ABOUT: u8 = 15;

const PATTERN: &str = "Noise_XX_25519_AESGCM_SHA256";

#[derive(Clone)]
pub struct Stranger {
    private: Vec<u8>,
    pub id: PeerId,
}

pub struct Talk {
    pub tcp: TcpStream,
    noise: TransportState,
    pub handshake: Vec<u8>,
    pub them: PeerId,
    /// The two words, once both nonces are known.
    pub pair: Option<[u8; 2]>,
    /// Heard already, but not by the test.
    held: Option<Option<(u8, Vec<u8>)>>,
}

/// Our nonce, whenever a test doesn't bring its own.
const NONCE_OF_OURS: [u8; 32] = [5; 32];

/// One entry of an offer: flags, the number of its folder, its size and its name.
pub type Entry<'a> = (u8, u32, u64, &'a [u8]);

impl Stranger {
    pub fn new() -> Self {
        let keys = Builder::new(PATTERN.parse().unwrap())
            .generate_keypair()
            .unwrap();
        Self {
            private: keys.private,
            id: PeerId(*blake3::hash(&keys.public).as_bytes()),
        }
    }

    fn noise(&self) -> Builder<'_> {
        Builder::new(PATTERN.parse().unwrap())
            .local_private_key(&self.private)
            .unwrap()
            .prologue(b"pond/1")
            .unwrap()
    }

    /// Calls, and shakes hands.
    pub fn shake(&self, port: u16) -> Talk {
        let mut tcp = connect(port);
        let mut noise = self.noise().build_initiator().unwrap();
        let mut buffer = [0; 1000];
        let length = noise.write_message(&[1], &mut buffer).unwrap();
        write(&mut tcp, &buffer[..length]);
        noise
            .read_message(&read(&mut tcp).unwrap(), &mut buffer)
            .unwrap();
        let length = noise.write_message(&[], &mut buffer).unwrap();
        write(&mut tcp, &buffer[..length]);
        Talk::new(tcp, noise)
    }

    /// Calls and says hello, with the port at which it can be called back.
    pub fn call(&self, port: u16, own_port: u16) -> Talk {
        let mut talk = self.shake(port);
        talk.hello(own_port);
        assert_eq!(talk.hear().unwrap().0, HELLO);
        talk
    }

    /// Does everything up to the offer.
    pub fn commit(&self, port: u16, own_port: u16) -> Talk {
        let mut talk = self.call(port, own_port);
        talk.say(COMMIT, blake3::hash(&NONCE_OF_OURS).as_bytes());
        talk
    }

    /// Offers these entries, and works out the words.
    pub fn offer(&self, port: u16, id: TransferId, entries: &[Entry]) -> Talk {
        let mut talk = self.half_offer(port, id, entries);
        if talk.pair.is_some() {
            talk.say(REVEAL, &NONCE_OF_OURS);
        }
        talk
    }

    /// The same, but keeps to itself what it had committed to.
    pub fn half_offer(&self, port: u16, id: TransferId, entries: &[Entry]) -> Talk {
        let mut talk = self.commit(port, 9);
        talk.say(OFFER, &offer(id, entries));
        talk.say(OFFERED, &[]);
        match talk.hear() {
            Some((NONCE, theirs)) => {
                talk.pair = Some(talk.words(&NONCE_OF_OURS, &theirs.try_into().unwrap()));
            }
            other => talk.held = Some(other),
        }
        talk
    }

    /// Answers one caller, and shakes hands with it.
    pub fn answer(&self, listener: &TcpListener) -> Option<Talk> {
        let (mut tcp, _) = listener.accept().unwrap();
        tcp.set_read_timeout(Some(Duration::from_secs(20))).unwrap();
        let mut noise = self.noise().build_responder().unwrap();
        let mut buffer = [0; 1000];
        noise.read_message(&read(&mut tcp)?, &mut buffer).ok()?;
        let length = noise.write_message(&[], &mut buffer).unwrap();
        write(&mut tcp, &buffer[..length]);
        noise.read_message(&read(&mut tcp)?, &mut buffer).ok()?;
        Some(Talk::new(tcp, noise))
    }
}

pub fn offer(id: TransferId, entries: &[Entry]) -> Vec<u8> {
    let mut out = id.0.to_vec();
    for (flags, parent, size, name) in entries {
        out.push(*flags);
        out.extend(parent.to_be_bytes());
        out.extend(size.to_be_bytes());
        out.extend(1_000_000_000_i64.to_be_bytes());
        out.extend(0_u32.to_be_bytes());
        out.extend((name.len() as u16).to_be_bytes());
        out.extend(*name);
    }
    out
}

pub fn connect(port: u16) -> TcpStream {
    let tcp = TcpStream::connect(("127.0.0.1", port)).unwrap();
    tcp.set_read_timeout(Some(Duration::from_secs(20))).unwrap();
    tcp
}

pub fn write(tcp: &mut TcpStream, message: &[u8]) {
    let mut out = (message.len() as u16).to_be_bytes().to_vec();
    out.extend(message);
    let _ = tcp.write_all(&out);
}

pub fn read(tcp: &mut TcpStream) -> Option<Vec<u8>> {
    let mut length = [0; 2];
    tcp.read_exact(&mut length).ok()?;
    let mut message = vec![0; u16::from_be_bytes(length).into()];
    tcp.read_exact(&mut message).ok()?;
    Some(message)
}

impl Talk {
    fn new(tcp: TcpStream, noise: snow::HandshakeState) -> Self {
        Self {
            tcp,
            handshake: noise.get_handshake_hash().to_vec(),
            them: PeerId(*blake3::hash(noise.get_remote_static().unwrap()).as_bytes()),
            noise: noise.into_transport_mode().unwrap(),
            pair: None,
            held: None,
        }
    }

    pub fn hello(&mut self, own_port: u16) {
        let mut hello = vec![0, 0];
        hello.extend(own_port.to_be_bytes());
        hello.extend(b"Stranger");
        self.say(HELLO, &hello);
    }

    pub fn say(&mut self, kind: u8, body: &[u8]) {
        let mut plain = body.to_vec();
        plain.push(kind);
        let mut out = vec![0; plain.len() + 16];
        self.noise.write_message(&plain, &mut out).unwrap();
        write(&mut self.tcp, &out);
    }

    /// The next message that isn't just a sign of life. `None` when the connection is closed.
    pub fn hear(&mut self) -> Option<(u8, Vec<u8>)> {
        if let Some(held) = self.held.take() {
            return held;
        }
        loop {
            let message = read(&mut self.tcp)?;
            let mut plain = vec![0; message.len()];
            let length = self.noise.read_message(&message, &mut plain).unwrap();
            plain.truncate(length);
            let kind = plain.pop().unwrap();
            if kind != STILL {
                return Some((kind, plain));
            }
        }
    }

    /// Hears until a message of this kind comes. `None` when the connection is closed first.
    pub fn hear_until(&mut self, wanted: u8) -> Option<Vec<u8>> {
        loop {
            let (kind, body) = self.hear()?;
            if kind == wanted {
                return Some(body);
            }
        }
    }

    /// Takes a transfer's connection up to the point where the caller knows the words, and gives
    /// the id that was offered. `None` if it called for something else.
    pub fn take_offer(&mut self, own_port: u16) -> Option<Vec<u8>> {
        self.hello(own_port);
        self.hear_until(COMMIT)?;
        let id = self.hear_until(OFFER)?[..16].to_vec();
        self.hear_until(OFFERED)?;
        self.say(NONCE, &NONCE_OF_OURS);
        let theirs = self.hear_until(REVEAL)?.try_into().unwrap();
        self.pair = Some(self.words(&theirs, &NONCE_OF_OURS));
        Some(id)
    }

    /// The words, worked out as the protocol says.
    pub fn words(&self, caller: &[u8; 32], answerer: &[u8; 32]) -> [u8; 2] {
        let mut hasher = blake3::Hasher::new_derive_key("pond/1 words");
        hasher
            .update(&self.handshake)
            .update(caller)
            .update(answerer);
        let hash = hasher.finalize();
        [hash.as_bytes()[0] & 127, hash.as_bytes()[1] & 127]
    }
}

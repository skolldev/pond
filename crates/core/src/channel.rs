//! An encrypted, authenticated connection to one other device, and what keeps it alive.

use std::io::{self, Read, Write};
use std::net::{Shutdown, TcpStream};
use std::sync::{Arc, Condvar, Mutex, MutexGuard};
use std::thread;
use std::time::{Duration, Instant};

use snow::{Builder, HandshakeState, StatelessTransportState};

use crate::api::PeerId;
use crate::lock;
use crate::wire::{Ending, kind};

const PATTERN: &str = "Noise_XX_25519_AESGCM_SHA256";
const PROLOGUE: &[u8] = b"pond/1";
const VERSION: u8 = 1;

/// The longest encrypted message, and what is left of it for a body: the rest is the tag and the
/// kind.
const LONGEST: usize = 65535;
pub const BODY: usize = LONGEST - 16 - 1;
/// The longest message of the handshake. Ours take under 100 bytes.
const LONGEST_HANDSHAKE: usize = 512;

/// How long a goodbye may take before the connection is cut.
const FAREWELL: Duration = Duration::from_secs(2);

/// Why a connection is over.
#[derive(Debug)]
pub enum Gone {
    /// Closed, silent, or damaged on the way. Another connection may work.
    Lost,
    /// The other side said what nobody should.
    Broke(&'static str),
    /// It speaks another version.
    Version,
}

impl From<io::Error> for Gone {
    fn from(_: io::Error) -> Self {
        Self::Lost
    }
}

pub type Result<T> = std::result::Result<T, Gone>;

/// This device's key pair.
pub struct Key {
    private: [u8; 32],
    pub id: PeerId,
}

impl Key {
    pub fn new(private: [u8; 32]) -> Self {
        // The Noise library derives the public half only while it shakes hands, so one is started.
        let public = x25519(&private);
        Self {
            private,
            id: id_of(&public),
        }
    }

    pub fn generate() -> io::Result<[u8; 32]> {
        let mut private = [0; 32];
        getrandom::fill(&mut private).map_err(io::Error::other)?;
        Ok(private)
    }
}

fn x25519(private: &[u8; 32]) -> [u8; 32] {
    use snow::params::DHChoice;
    use snow::resolvers::{CryptoResolver, DefaultResolver};
    let mut dh = DefaultResolver
        .resolve_dh(&DHChoice::Curve25519)
        .expect("the library has X25519");
    dh.set(private);
    let mut public = [0; 32];
    public.copy_from_slice(dh.pubkey());
    public
}

fn id_of(public: &[u8]) -> PeerId {
    PeerId(*blake3::hash(public).as_bytes())
}

/// A connection after its handshake.
pub struct Channel {
    pub ear: Ear,
    pub voice: Voice,
    /// Who it is, by the key that it proved.
    pub them: PeerId,
    /// The same on both sides, and on no other connection.
    pub handshake: Vec<u8>,
}

/// Shakes hands with a device that we called.
pub fn call(tcp: TcpStream, key: &Key, by: Instant) -> Result<Channel> {
    let mut noise = builder(key)?.build_initiator().map_err(|_| Gone::Lost)?;
    write_shake(&tcp, &mut noise, &[VERSION])?;
    let answer = read_raw(&tcp, by)?;
    if answer.len() == 1 && answer[0] != VERSION {
        return Err(Gone::Version);
    }
    read_shake(&mut noise, &answer)?;
    write_shake(&tcp, &mut noise, &[])?;
    finished(tcp, noise)
}

/// Shakes hands with a device that called us.
pub fn answer(tcp: TcpStream, key: &Key, by: Instant) -> Result<Channel> {
    let mut noise = builder(key)?.build_responder().map_err(|_| Gone::Lost)?;
    let theirs = read_shake(&mut noise, &read_raw(&tcp, by)?)?;
    if theirs != [VERSION] {
        // One byte is a Pond of another version, and is told which one this is. Anything else is
        // no Pond.
        if theirs.len() == 1 {
            (&tcp).write_all(&[0, 1, VERSION])?;
        }
        return Err(Gone::Version);
    }
    write_shake(&tcp, &mut noise, &[])?;
    read_shake(&mut noise, &read_raw(&tcp, by)?)?;
    finished(tcp, noise)
}

fn builder(key: &Key) -> Result<Builder<'_>> {
    PATTERN
        .parse()
        .and_then(|pattern| {
            Builder::new(pattern)
                .local_private_key(&key.private)?
                .prologue(PROLOGUE)
        })
        .map_err(|_| Gone::Lost)
}

fn finished(tcp: TcpStream, noise: HandshakeState) -> Result<Channel> {
    tcp.set_nodelay(true)?;
    let handshake = noise.get_handshake_hash().to_vec();
    let them = id_of(noise.get_remote_static().ok_or(Gone::Lost)?);
    let crypt = noise
        .into_stateless_transport_mode()
        .map_err(|_| Gone::Lost)?;
    let crypt = Arc::new(crypt);
    Ok(Channel {
        ear: Ear {
            tcp: tcp.try_clone()?,
            crypt: crypt.clone(),
            nonce: 0,
            held: vec![0; LONGEST + 2],
            from: 0,
            to: 0,
            heard: vec![0; LONGEST],
        },
        voice: Voice {
            tcp,
            crypt,
            said: Mutex::new(Said {
                nonce: 0,
                body: Vec::new(),
                out: Vec::new(),
                last: Instant::now(),
            }),
        },
        them,
        handshake,
    })
}

fn write_shake(mut tcp: &TcpStream, noise: &mut HandshakeState, payload: &[u8]) -> Result<()> {
    let mut out = [0; LONGEST_HANDSHAKE];
    let length = noise
        .write_message(payload, &mut out[2..])
        .map_err(|_| Gone::Lost)?;
    out[..2].copy_from_slice(&(length as u16).to_be_bytes());
    Ok(tcp.write_all(&out[..length + 2])?)
}

fn read_shake(noise: &mut HandshakeState, message: &[u8]) -> Result<Vec<u8>> {
    let mut payload = vec![0; LONGEST_HANDSHAKE];
    let length = noise
        .read_message(message, &mut payload)
        .map_err(|_| Gone::Broke("a handshake that doesn't add up"))?;
    payload.truncate(length);
    Ok(payload)
}

fn read_raw(tcp: &TcpStream, by: Instant) -> Result<Vec<u8>> {
    let mut length = [0; 2];
    read_exact_by(tcp, &mut length, by)?;
    let length = usize::from(u16::from_be_bytes(length));
    if length == 0 || length > LONGEST_HANDSHAKE {
        return Err(Gone::Broke("a handshake of the wrong length"));
    }
    let mut message = vec![0; length];
    read_exact_by(tcp, &mut message, by)?;
    Ok(message)
}

/// Fills `into`, however slowly the bytes drip, but not after `by`.
fn read_exact_by(tcp: &TcpStream, mut into: &mut [u8], by: Instant) -> Result<()> {
    while !into.is_empty() {
        let read = read_by(tcp, into, by)?;
        into = &mut into[read..];
    }
    Ok(())
}

fn read_by(mut tcp: &TcpStream, into: &mut [u8], by: Instant) -> Result<usize> {
    loop {
        let left = by.saturating_duration_since(Instant::now());
        if left.is_zero() {
            return Err(Gone::Lost);
        }
        tcp.set_read_timeout(Some(left.max(Duration::from_millis(1))))?;
        match tcp.read(into) {
            Ok(0) => return Err(Gone::Lost),
            Ok(read) => return Ok(read),
            Err(error) if error.kind() == io::ErrorKind::Interrupted => {}
            Err(_) => return Err(Gone::Lost),
        }
    }
}

/// Closes a connection for everybody who uses it. In two steps, because macOS refuses to close both
/// directions at once when the other side has closed one, and then closes neither.
pub fn hang_up(tcp: &TcpStream) {
    let _ = tcp.shutdown(Shutdown::Write);
    let _ = tcp.shutdown(Shutdown::Read);
    // Elsewhere that wakes whoever waits for the connection.
    #[cfg(windows)]
    crate::on_windows::stop_waiting(tcp);
}

/// The half that listens.
pub struct Ear {
    tcp: TcpStream,
    crypt: Arc<StatelessTransportState>,
    nonce: u64,
    held: Vec<u8>,
    from: usize,
    to: usize,
    heard: Vec<u8>,
}

impl Ear {
    /// Takes more off the network at once, for a connection that carries files.
    pub fn widen(&mut self) {
        self.held.resize(1 << 20, 0);
    }

    /// The next message, whole, or the connection counts as lost at `by`.
    pub fn hear(&mut self, by: Instant) -> Result<(u8, &[u8])> {
        let mut heard = std::mem::take(&mut self.heard);
        let result = self.hear_into(&mut heard, by);
        self.heard = heard;
        let (kind, length) = result?;
        Ok((kind, &self.heard[..length]))
    }

    /// The same, with its body written to the start of `out`, which must have room for the longest.
    pub fn hear_into(&mut self, out: &mut [u8], by: Instant) -> Result<(u8, usize)> {
        self.fill(2, by)?;
        let length = usize::from(self.length());
        // A tag and a kind are the least there can be.
        if length < 17 {
            return Err(Gone::Broke("a message that is too short"));
        }
        self.fill(2 + length, by)?;
        let message = &self.held[self.from + 2..self.from + 2 + length];
        // Only bytes that were changed on the way fail to decrypt. That is a broken line, and says
        // nothing about the device at its other end.
        let read = self
            .crypt
            .read_message(self.nonce, message, out)
            .map_err(|_| Gone::Lost)?;
        self.nonce += 1;
        self.from += 2 + length;
        Ok((out[read - 1], read - 1))
    }

    /// Whether the next message can be had without waiting.
    pub fn has_more(&self) -> bool {
        let held = self.to - self.from;
        held >= 2 && held >= 2 + usize::from(self.length())
    }

    fn length(&self) -> u16 {
        u16::from_be_bytes([self.held[self.from], self.held[self.from + 1]])
    }

    fn fill(&mut self, wanted: usize, by: Instant) -> Result<()> {
        if self.to - self.from >= wanted {
            return Ok(());
        }
        if self.held.len() - self.from < wanted || self.from == self.to {
            self.held.copy_within(self.from..self.to, 0);
            self.to -= self.from;
            self.from = 0;
        }
        while self.to - self.from < wanted {
            self.to += read_by(&self.tcp, &mut self.held[self.to..], by)?;
        }
        Ok(())
    }
}

/// The half that speaks. Several threads can: messages go out whole and in order.
pub struct Voice {
    tcp: TcpStream,
    crypt: Arc<StatelessTransportState>,
    said: Mutex<Said>,
}

struct Said {
    nonce: u64,
    body: Vec<u8>,
    out: Vec<u8>,
    last: Instant,
}

/// Messages that go out together, in one write.
pub struct Words<'a> {
    voice: &'a Voice,
    said: MutexGuard<'a, Said>,
}

impl Words<'_> {
    pub fn add(&mut self, kind: u8, body: &[u8]) -> Result<()> {
        let said = &mut *self.said;
        said.body.clear();
        said.body.extend_from_slice(body);
        said.body.push(kind);
        let start = said.out.len();
        said.out.resize(start + 2 + said.body.len() + 16, 0);
        let length = self
            .voice
            .crypt
            .write_message(said.nonce, &said.body, &mut said.out[start + 2..])
            .map_err(|_| Gone::Lost)?;
        said.nonce += 1;
        said.out[start..start + 2].copy_from_slice(&(length as u16).to_be_bytes());
        Ok(())
    }

    pub fn send(&mut self) -> Result<()> {
        let sent = (&self.voice.tcp).write_all(&self.said.out);
        self.said.out.clear();
        self.said.last = Instant::now();
        Ok(sent?)
    }
}

impl Voice {
    pub fn words(&self) -> Words<'_> {
        Words {
            voice: self,
            said: lock(&self.said),
        }
    }

    pub fn say(&self, kind: u8, body: &[u8]) -> Result<()> {
        let mut words = self.words();
        words.add(kind, body)?;
        words.send()
    }

    /// Says it if nobody else is speaking. False if somebody is.
    fn try_say(&self, kind: u8, body: &[u8]) -> Result<bool> {
        let Ok(said) = self.said.try_lock() else {
            return Ok(false);
        };
        let mut words = Words { voice: self, said };
        words.add(kind, body)?;
        words.send()?;
        Ok(true)
    }

    /// How long nothing was said. Nothing at all while somebody is speaking.
    fn quiet(&self) -> Duration {
        self.said
            .try_lock()
            .map_or(Duration::ZERO, |said| said.last.elapsed())
    }
}

/// A live connection about one transfer. Its own thread, the pulse, keeps it alive and says the
/// last word, so that nobody else ever waits for the other side.
pub struct Line {
    pub voice: Voice,
    /// A keepalive passes when nothing else has for this long.
    beat: Duration,
    plan: Mutex<Plan>,
    changed: Condvar,
}

#[derive(Default)]
struct Plan {
    /// The last word, to be said as soon as possible.
    parting: Option<Ending>,
    /// Nobody listens to this connection any more.
    over: bool,
    nudged: bool,
}

impl Line {
    /// Starts the pulse, for another side that takes `silence` for the end. `report` runs at each
    /// beat, and can want the next one sooner.
    pub fn new(
        voice: Voice,
        silence: Duration,
        mut report: impl FnMut(&Voice) -> Option<Duration> + Send + 'static,
    ) -> Arc<Self> {
        let line = Arc::new(Self {
            voice,
            beat: silence / 4,
            plan: Mutex::default(),
            changed: Condvar::new(),
        });
        let pulse = line.clone();
        thread::spawn(move || pulse.pulse(&mut report));
        line
    }

    fn pulse(&self, report: &mut dyn FnMut(&Voice) -> Option<Duration>) {
        let parting = loop {
            let wait = report(&self.voice).unwrap_or(self.beat);
            let quiet = self.voice.quiet();
            if quiet >= self.beat && self.voice.try_say(kind::STILL, &[]).is_err() {
                self.cut();
            }
            let rest = self
                .beat
                .saturating_sub(quiet)
                .max(Duration::from_millis(20));
            let mut plan = lock(&self.plan);
            if !plan.over && plan.parting.is_none() && !plan.nudged {
                plan = self.wait(plan, wait.min(rest));
            }
            plan.nudged = false;
            if plan.over {
                return;
            }
            if let Some(parting) = &plan.parting {
                break parting.bytes();
            }
        };
        // Whoever speaks now may be stuck, because nobody listens at the other end.
        let give_up = Instant::now() + FAREWELL;
        while matches!(self.voice.try_say(kind::END, &parting), Ok(false)) {
            if Instant::now() > give_up {
                return self.cut();
            }
            thread::sleep(Duration::from_millis(2));
        }
        // The other side closes when it has heard that. Closing first could take the last word
        // away from it, together with what it had not read yet.
        let _ = self.voice.tcp.shutdown(Shutdown::Write);
        let give_up = Instant::now() + FAREWELL;
        let mut plan = lock(&self.plan);
        while !plan.over && Instant::now() < give_up {
            plan = self.wait(plan, give_up.saturating_duration_since(Instant::now()));
        }
        drop(plan);
        self.cut();
    }

    fn wait<'a>(&self, plan: MutexGuard<'a, Plan>, long: Duration) -> MutexGuard<'a, Plan> {
        self.changed
            .wait_timeout(plan, long)
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .0
    }

    /// Something is to be said now rather than at the next beat.
    pub fn nudge(&self) {
        lock(&self.plan).nudged = true;
        self.changed.notify_all();
    }

    /// Says `ending` as the last word, and closes when it was heard. The first ending counts.
    pub fn part(&self, ending: Ending) {
        lock(&self.plan).parting.get_or_insert(ending);
        self.changed.notify_all();
    }

    pub fn is_parting(&self) -> bool {
        lock(&self.plan).parting.is_some()
    }

    /// Closes at once and without a word.
    pub fn cut(&self) {
        hang_up(&self.voice.tcp);
    }

    /// Called by who listens, when they stop. Says `ending` first, if there is one to say.
    ///
    /// True if the other side answered our last word with its own, so that it is known to have
    /// heard it.
    pub fn close(&self, ear: &mut Ear, ending: Option<Ending>) -> bool {
        if let Some(ending) = ending {
            self.part(ending);
        }
        let mut is_heard = false;
        if self.is_parting() {
            let by = Instant::now() + FAREWELL * 2;
            while !is_heard && let Ok((kind, _)) = ear.hear(by) {
                is_heard = kind == kind::END;
            }
        }
        lock(&self.plan).over = true;
        self.changed.notify_all();
        self.cut();
        is_heard
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::net::TcpListener;
    use std::sync::mpsc;

    /// Seen red on Windows: both waited for ever, and so did a transfer whose network was gone.
    #[test]
    fn hanging_up_wakes_whoever_reads_or_writes() {
        type Wait = fn(TcpStream);
        let read: Wait = |mut tcp| {
            let _ = tcp.read(&mut [0; 9]);
        };
        // Nobody takes these bytes, so that it is stuck once all buffers are full.
        let write: Wait = |mut tcp| while tcp.write_all(&[0; 1 << 16]).is_ok() {};
        for (what, wait) in [("read", read), ("write", write)] {
            let listener = TcpListener::bind("127.0.0.1:0").unwrap();
            let tcp = TcpStream::connect(listener.local_addr().unwrap()).unwrap();
            let _other = listener.accept().unwrap();
            let waiting = tcp.try_clone().unwrap();
            let (done, is_done) = mpsc::channel();
            thread::spawn(move || {
                wait(waiting);
                let _ = done.send(());
            });
            thread::sleep(Duration::from_millis(400));
            assert!(is_done.try_recv().is_err(), "{what} didn't wait");
            hang_up(&tcp);
            let woken = is_done.recv_timeout(Duration::from_secs(3));
            assert!(woken.is_ok(), "{what} still waits");
        }
    }
}

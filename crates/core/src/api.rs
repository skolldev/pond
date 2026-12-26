//! What the window and the engine say to each other.
//!
//! Whatever answers [`Command`]s with [`Event`]s is an engine: the real one, or a scripted one for
//! working on the window. Events about one transfer come in this order:
//!
//! - Sending: [`Event::Sending`], then [`Event::Words`] on first contact, then [`Event::Moving`]
//!   any number of times, then exactly one [`Event::Ended`]. If the receiver's Pond is restarted in
//!   between, it asks its user again, and all of that begins anew with a second [`Event::Sending`].
//! - Receiving: [`Event::Offered`], then [`Event::Moving`], then exactly one [`Event::Ended`].

use std::net::SocketAddr;
use std::path::PathBuf;
use std::time::Duration;

/// A device, by its key. The same one tomorrow, whatever it is called by then.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub struct PeerId(pub [u8; 32]);

/// One sending of one or more files, the same on both sides.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub struct TransferId(pub [u8; 16]);

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum DeviceKind {
    Laptop,
    #[default]
    Desktop,
}

/// Another device that can be reached now.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Peer {
    pub id: PeerId,
    /// Already cleaned for display.
    pub name: String,
    pub kind: DeviceKind,
    /// The user accepted a file from it, or it accepted one from us, before.
    pub known: bool,
    /// Its files are accepted without asking.
    pub always_accept: bool,
}

/// What is being sent, in the few facts that a person wants.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Contents {
    /// Names at the top level, as the user picked them: at most the first eight, cleaned for display.
    pub names: Vec<String>,
    /// How many there are at the top level.
    pub items: usize,
    /// How many files there are in all, those inside folders too.
    pub files: usize,
    /// How many of the top level are folders.
    pub folders: usize,
    pub bytes: u64,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Direction {
    Sending,
    Receiving,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Answer {
    Accept,
    /// And from now on without asking, from this device.
    AcceptAlways,
    Decline,
}

/// Who we are, as others see us, and how we behave.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Me {
    pub id: PeerId,
    pub name: String,
    pub kind: DeviceKind,
    /// Where received files go.
    pub folder: PathBuf,
    /// Where others can reach us, for connecting by address.
    pub addresses: Vec<SocketAddr>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Command {
    /// `transfer` is chosen by the caller, at random, so that the window can show the file at once.
    Send {
        transfer: TransferId,
        to: PeerId,
        paths: Vec<PathBuf>,
    },
    Answer {
        transfer: TransferId,
        answer: Answer,
    },
    /// Either side, at any time. The transfer ends with [`Outcome::Cancelled`].
    Cancel {
        transfer: TransferId,
    },
    /// Find a device by `host` or `host:port`, where discovery can't.
    Visit {
        address: String,
    },
    Rename {
        name: String,
    },
    SaveTo {
        folder: PathBuf,
    },
    /// Ask again before accepting from this device.
    StopAlwaysAccepting {
        peer: PeerId,
    },
    /// Say goodbye and stop. The event channel closes when that is done.
    Leave,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Event {
    /// The first event, and again whenever something in it changes.
    Me(Me),
    /// A device came, or something about it changed.
    Peer(Peer),
    Gone(PeerId),
    /// Our own sending was measured up and is on its way to be asked about. If it comes again, the
    /// receiver's Pond was restarted after it had said yes. It has nothing any more, and is asking.
    Sending {
        transfer: TransferId,
        to: PeerId,
        contents: Contents,
    },
    /// Somebody wants to give us something. If `accepted`, no answer is needed.
    Offered {
        transfer: TransferId,
        from: PeerId,
        contents: Contents,
        /// On first contact: the two words that both sides see.
        words: Option<String>,
        accepted: bool,
    },
    /// On first contact: the two words that the receiver of our files sees too. They come again,
    /// and are others, if its Pond was restarted while it asked.
    Words {
        transfer: TransferId,
        words: String,
    },
    /// Comes about ten times a second while bytes arrive, and when that changes.
    Moving {
        transfer: TransferId,
        /// What the receiver has written. Goes down only when we are sending, and only if the
        /// receiver's Pond was restarted and has to begin afresh.
        arrived: u64,
        total: u64,
        /// Bytes a second lately, and the time left at that speed. `None` until it can be told, and
        /// after about two seconds in which nothing arrived.
        speed: u64,
        left: Option<Duration>,
        /// The connection was lost, and is being looked for again.
        stalled: bool,
    },
    Ended {
        transfer: TransferId,
        outcome: Outcome,
    },
    /// A [`Command::Visit`] found nobody.
    NotFound {
        address: String,
    },
    /// Something is wrong that the user can do something about.
    Trouble(Trouble),
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Outcome {
    /// Checked, and in its place. `paths` are the received top-level items, empty for the sender.
    Arrived {
        paths: Vec<PathBuf>,
    },
    Declined,
    /// `by_us`: on this device.
    Cancelled {
        by_us: bool,
    },
    Failed(Failure),
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Failure {
    /// It went away and didn't come back.
    Lost,
    /// The receiver hasn't enough room.
    NoRoom { needed: u64, free: u64 },
    /// A file couldn't be read: gone, or not allowed.
    CantRead { name: String },
    /// The receiver couldn't write to its folder.
    CantWrite,
    /// A file changed while it was on its way.
    Changed { name: String },
    /// There was nothing to send, such as only symbolic links.
    Nothing,
    /// The device isn't the one it says it is.
    WrongDevice,
    /// The other Pond speaks another version.
    Version,
    /// Anything else, for the log.
    Other(String),
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Trouble {
    /// No network that others could be on.
    Offline,
    /// Finding others doesn't work, for instance because the system doesn't allow it. Sending by
    /// address may.
    CantLook,
    /// A firewall on this computer keeps others from calling us. We may see them, and they don't
    /// see us.
    Walled,
    /// It is fine again.
    Fine,
}

/// The window's end of an engine.
#[derive(Clone)]
pub struct Link {
    pub commands: async_channel::Sender<Command>,
    pub events: async_channel::Receiver<Event>,
}

//! The messages inside the channel, as bytes. `docs/protocol.md` lists them.

use crate::api::{DeviceKind, Failure, Outcome, TransferId};
use crate::names;
use crate::words::Pair;

/// What a message is. It is the last byte of each, so that file data starts where it is wanted.
pub mod kind {
    /// Still here.
    pub const STILL: u8 = 0;
    /// Who I am, from both sides, before anything else.
    pub const HELLO: u8 = 1;
    /// The caller has something to give, and commits to a nonce.
    pub const COMMIT: u8 = 2;
    pub const NONCE: u8 = 3;
    pub const REVEAL: u8 = 4;
    /// The caller cancelled a transfer while there was no connection.
    pub const WITHDRAW: u8 = 5;
    /// The next piece of the offer.
    pub const OFFER: u8 = 6;
    /// That was all of the offer.
    pub const OFFERED: u8 = 7;
    /// The user is being asked, and sees these words, if any.
    pub const ASKING: u8 = 8;
    /// Yes. Carry on from this point.
    pub const ACCEPT: u8 = 9;
    pub const DATA: u8 = 10;
    /// The hash over all of the file that was just sent.
    pub const HASH: u8 = 11;
    /// Everything was sent.
    pub const SENT: u8 = 12;
    /// How many bytes have been written.
    pub const GOT: u8 = 13;
    /// The last word on this transfer.
    pub const END: u8 = 14;
    /// The caller waits for more of a transfer that has no connection. Is it still on?
    pub const ABOUT: u8 = 15;
}

/// The longest device name on the wire, in bytes.
const NAME: usize = 256;

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Hello {
    pub name: String,
    pub kind: DeviceKind,
    /// Where the speaker answers calls.
    pub port: u16,
    /// The speaker remembers the listener from an earlier transfer.
    pub knows_you: bool,
    /// The speaker is about to close.
    pub leaving: bool,
}

impl Hello {
    pub fn bytes(&self) -> Vec<u8> {
        let mut out = vec![
            u8::from(self.knows_you) | u8::from(self.leaving) << 1,
            match self.kind {
                DeviceKind::Desktop => 0,
                DeviceKind::Laptop => 1,
            },
        ];
        out.extend(self.port.to_be_bytes());
        out.extend(self.name.bytes().take(NAME));
        out
    }

    pub fn read(body: &[u8]) -> Option<Self> {
        let mut body = Take(body);
        let [flags, kind] = body.array()?;
        let port = u16::from_be_bytes(body.array()?);
        let name = body.0;
        (name.len() <= NAME && port != 0).then(|| Self {
            name: names::device(&String::from_utf8_lossy(name)),
            kind: if kind == 1 {
                DeviceKind::Laptop
            } else {
                DeviceKind::Desktop
            },
            port,
            knows_you: flags & 1 != 0,
            leaving: flags & 2 != 0,
        })
    }
}

/// A point in the stream of files: this many bytes of this file, and all files before it.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Point {
    pub file: u32,
    pub held: u64,
}

impl Point {
    pub fn bytes(self) -> Vec<u8> {
        [&self.file.to_be_bytes()[..], &self.held.to_be_bytes()].concat()
    }

    pub fn read(body: &[u8]) -> Option<Self> {
        let mut body = Take(body);
        let point = Self {
            file: u32::from_be_bytes(body.array()?),
            held: u64::from_be_bytes(body.array()?),
        };
        body.0.is_empty().then_some(point)
    }
}

/// How a transfer ended, as one side tells the other.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Ending {
    Arrived,
    Declined,
    Cancelled,
    /// Too much is being asked already. The caller may try again.
    Busy,
    NoRoom {
        needed: u64,
        free: u64,
    },
    CantRead {
        name: String,
    },
    CantWrite,
    Changed {
        name: String,
    },
    /// It was given up, or went wrong in a way that only the log explains.
    Lost,
}

impl Ending {
    pub fn bytes(&self) -> Vec<u8> {
        match self {
            Self::Arrived => vec![0],
            Self::Declined => vec![1],
            Self::Cancelled => vec![2],
            Self::Busy => vec![3],
            Self::NoRoom { needed, free } => {
                [&[4][..], &needed.to_be_bytes(), &free.to_be_bytes()].concat()
            }
            Self::CantRead { name } => [&[5], name.as_bytes()].concat(),
            Self::CantWrite => vec![6],
            Self::Changed { name } => [&[7], name.as_bytes()].concat(),
            Self::Lost => vec![8],
        }
    }

    pub fn read(body: &[u8]) -> Option<Self> {
        let (code, rest) = body.split_first()?;
        let mut rest = Take(rest);
        let ending = match code {
            0 => Self::Arrived,
            1 => Self::Declined,
            2 => Self::Cancelled,
            3 => Self::Busy,
            4 => Self::NoRoom {
                needed: u64::from_be_bytes(rest.array()?),
                free: u64::from_be_bytes(rest.array()?),
            },
            5 => Self::CantRead { name: rest.name()? },
            6 => Self::CantWrite,
            7 => Self::Changed { name: rest.name()? },
            8 => Self::Lost,
            _ => return None,
        };
        rest.0.is_empty().then_some(ending)
    }

    /// What it means to the side that hears it.
    pub fn heard(self) -> Outcome {
        Outcome::Failed(match self {
            Self::Arrived => return Outcome::Arrived { paths: Vec::new() },
            Self::Declined => return Outcome::Declined,
            Self::Cancelled => return Outcome::Cancelled { by_us: false },
            Self::Busy => Failure::Other("The other device has too many questions open".into()),
            Self::NoRoom { needed, free } => Failure::NoRoom { needed, free },
            Self::CantRead { name } => Failure::CantRead { name },
            Self::CantWrite => Failure::CantWrite,
            Self::Changed { name } => Failure::Changed { name },
            Self::Lost => Failure::Lost,
        })
    }

    /// What to tell the other side about a failure here.
    pub fn of(failure: &Failure) -> Self {
        match failure.clone() {
            Failure::NoRoom { needed, free } => Self::NoRoom { needed, free },
            Failure::CantRead { name } => Self::CantRead { name },
            Failure::CantWrite => Self::CantWrite,
            Failure::Changed { name } => Self::Changed { name },
            _ => Self::Lost,
        }
    }
}

pub fn read_words(body: &[u8]) -> Option<Option<Pair>> {
    match body {
        [] => Some(None),
        [how, what] => Some(Some([*how, *what])),
        _ => None,
    }
}

pub fn read_transfer(body: &[u8]) -> Option<TransferId> {
    body.try_into().ok().map(TransferId)
}

/// Takes fields off the front of a message, and nothing that isn't there.
pub struct Take<'a>(pub &'a [u8]);

impl<'a> Take<'a> {
    pub fn array<const N: usize>(&mut self) -> Option<[u8; N]> {
        let (field, rest) = self.0.split_first_chunk()?;
        self.0 = rest;
        Some(*field)
    }

    pub fn slice(&mut self, length: usize) -> Option<&'a [u8]> {
        let (field, rest) = self.0.split_at_checked(length)?;
        self.0 = rest;
        Some(field)
    }

    /// All of the rest, as a file's name to show.
    fn name(&mut self) -> Option<String> {
        let name = self.slice(self.0.len())?;
        (name.len() <= names::LONGEST_ON_WIRE).then(|| names::clean(&String::from_utf8_lossy(name)))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn what_is_written_is_read_and_one_byte_less_or_more_is_not() {
        let name = String::from("päge.txt");
        for ending in [
            Ending::Arrived,
            Ending::Declined,
            Ending::Cancelled,
            Ending::Busy,
            Ending::NoRoom {
                needed: u64::MAX,
                free: 3,
            },
            Ending::CantRead { name: name.clone() },
            Ending::CantWrite,
            Ending::Changed { name },
            Ending::Lost,
        ] {
            assert_eq!(Ending::read(&ending.bytes()), Some(ending));
        }
        assert_eq!(Ending::read(&[]), None);
        assert_eq!(Ending::read(&[0, 0]), None);
        assert_eq!(Ending::read(&[4; 16]), None);
        assert_eq!(Ending::read(&[99]), None);
        let point = Point {
            file: 7,
            held: 1 << 40,
        };
        assert_eq!(Point::read(&point.bytes()), Some(point));
        assert_eq!(Point::read(&point.bytes()[1..]), None);
        assert_eq!(Point::read(&[0; 13]), None);
    }

    #[test]
    fn a_hello_is_cleaned_and_bounded() {
        let hello = Hello {
            name: "Mira’s Mac".into(),
            kind: DeviceKind::Laptop,
            port: 47800,
            knows_you: true,
            leaving: false,
        };
        assert_eq!(Hello::read(&hello.bytes()), Some(hello.clone()));
        let hostile = Hello {
            name: "\u{202e}\n".into(),
            ..hello.clone()
        };
        assert_eq!(Hello::read(&hostile.bytes()).unwrap().name, "Somebody");
        assert_eq!(Hello::read(&[0; 3]), None);
        assert_eq!(Hello::read(&[1; 5000]), None);
    }
}

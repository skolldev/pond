//! Pieces of files on their way between two threads.
//!
//! A batch holds the end of one file, a thousand small ones, or a piece from the middle of a large
//! one. A fixed number of them goes round and round, so memory stays the same for any transfer.

use std::sync::mpsc::{Receiver, SyncSender, sync_channel};

use crate::channel::BODY;

/// When a batch is full enough to pass on.
pub const FULL: usize = 1 << 20;
/// How many there are of one transfer.
const ROUND: usize = 8;

pub enum Part {
    /// So many bytes of the current file.
    Bytes(usize),
    /// The same, but the receiver has them. They only count for the hash.
    Held(usize),
    /// The current file ends here, with this hash.
    End([u8; 32]),
}

pub struct Batch {
    /// Always long enough for a full batch and one message more.
    pub bytes: Vec<u8>,
    pub used: usize,
    pub parts: Vec<Part>,
}

impl Batch {
    fn new() -> Self {
        Self {
            // With room for the tag, which is decrypted in place.
            bytes: vec![0; FULL + BODY + 17],
            used: 0,
            parts: Vec::new(),
        }
    }

    pub fn is_empty(&self) -> bool {
        self.parts.is_empty()
    }

    /// A thousand empty files are as much work as a full batch.
    pub fn is_full(&self) -> bool {
        self.used >= FULL || self.parts.len() >= 4096
    }

    /// Notes `length` more bytes, which are in place already.
    pub fn took(&mut self, length: usize) {
        self.used += length;
        if let Some(Part::Bytes(before)) = self.parts.last_mut() {
            *before += length;
        } else {
            self.parts.push(Part::Bytes(length));
        }
    }

    /// Each part with its bytes.
    pub fn pieces(&self) -> impl Iterator<Item = (&Part, &[u8])> {
        let mut rest = &self.bytes[..self.used];
        self.parts.iter().map(move |part| {
            let length = match part {
                Part::Bytes(length) | Part::Held(length) => *length,
                Part::End(_) => 0,
            };
            let (piece, after) = rest.split_at(length);
            rest = after;
            (part, piece)
        })
    }
}

/// Where used batches come back to.
pub struct Pool {
    made: usize,
    back: Receiver<Batch>,
}

impl Pool {
    pub fn new() -> (Self, SyncSender<Batch>) {
        let (give_back, back) = sync_channel(ROUND);
        (Self { made: 0, back }, give_back)
    }

    /// An empty batch, once there is one. `None` when nobody gives them back any more.
    pub fn take(&mut self) -> Option<Batch> {
        let mut batch = match self.back.try_recv() {
            Ok(batch) => batch,
            Err(_) if self.made < ROUND => {
                self.made += 1;
                return Some(Batch::new());
            }
            Err(_) => self.back.recv().ok()?,
        };
        batch.used = 0;
        batch.parts.clear();
        Some(batch)
    }
}

/// A queue from one thread to the next.
pub fn queue() -> (SyncSender<Batch>, Receiver<Batch>) {
    sync_channel(ROUND)
}

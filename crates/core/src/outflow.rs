//! From the disk to the network: one thread reads, one hashes, and one encrypts and sends.

use std::collections::VecDeque;
use std::fs::{File, OpenOptions};
use std::io::{ErrorKind, Read, Seek, SeekFrom};
use std::sync::Mutex;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{Receiver, SyncSender};
use std::thread::Scope;

use crate::api::Failure;
use crate::batch::{Batch, FULL, Part, Pool, queue};
use crate::channel::{BODY, Line};
use crate::lock;
use crate::manifest::{Entry, Load, Modified};
use crate::many;
use crate::names;
use crate::wire::{Ending, Point, kind};

/// How often the state of the hash is kept within a large file.
const MARK: u64 = 16 << 20;
/// How many of those are kept: more than can be under way, so that the receiver's point is always
/// behind one of them, and little is read twice after a break.
const MARKS: usize = 8;

/// Files up to this size are read several at once, and at most so many.
const SMALL: u64 = 64 << 10;
const GROUP: usize = 512;

/// States of the hash along the way, to start from after a lost connection.
#[derive(Default)]
pub struct Trail(VecDeque<(Point, blake3::Hasher)>);

impl Trail {
    fn mark(&mut self, point: Point, hasher: &blake3::Hasher) {
        self.0.push_back((point, hasher.clone()));
        if self.0.len() > MARKS {
            self.0.pop_front();
        }
    }

    /// The last state in the same file that is not beyond `point`, or the start of the file.
    fn before(&mut self, point: Point) -> (u64, blake3::Hasher) {
        self.0
            .retain(|(mark, _)| mark.file == point.file && mark.held <= point.held);
        self.0.back().map_or_else(
            || (0, blake3::Hasher::new()),
            |(mark, hasher)| (mark.held, hasher.clone()),
        )
    }
}

/// How sending is going, for the thread that listens meanwhile.
#[derive(Default)]
pub struct Flow {
    /// Everything went out.
    pub is_whole: AtomicBool,
    pub failure: Mutex<Option<Failure>>,
}

impl Flow {
    fn fail(&self, line: &Line, failure: Failure) {
        line.part(Ending::of(&failure));
        lock(&self.failure).get_or_insert(failure);
    }
}

/// Sends everything after `point`. The threads end by themselves once `line` is parting or cut.
pub fn start<'scope>(
    scope: &'scope Scope<'scope, '_>,
    load: &'scope Load,
    trail: &'scope mut Trail,
    point: Point,
    line: &'scope Line,
    flow: &'scope Flow,
) {
    let (mut pool, give_back) = Pool::new();
    let (to_hash, read) = queue();
    let (to_send, hashed) = queue();
    let (from, hasher) = trail.before(point);
    scope.spawn(move || {
        let mut reader = Reader {
            load,
            batch: None,
            pool: &mut pool,
            out: to_hash,
            line,
        };
        match reader.run(point, from) {
            Err(Stop::Failed(failure)) => flow.fail(line, failure),
            Err(Stop::Unwanted) | Ok(()) => {}
        }
    });
    let start = Point {
        held: from,
        ..point
    };
    scope.spawn(move || hash(&read, &to_send, start, hasher, trail));
    scope.spawn(move || {
        if send(&hashed, &give_back, line, flow).is_err() {
            line.cut();
        }
    });
}

enum Stop {
    Failed(Failure),
    /// Nobody takes the batches any more.
    Unwanted,
}

struct Reader<'a> {
    load: &'a Load,
    batch: Option<Batch>,
    pool: &'a mut Pool,
    out: SyncSender<Batch>,
    line: &'a Line,
}

impl Reader<'_> {
    fn run(&mut self, point: Point, from: u64) -> Result<(), Stop> {
        let files = &self.load.manifest.files;
        let mut next = point.file as usize;
        if let Some(first) = files.get(next) {
            self.file(*first, from, point.held)?;
            next += 1;
        }
        while next < files.len() {
            let small = self.small_files(&files[next..]);
            if small < many::FEW {
                self.file(files[next], 0, 0)?;
                next += 1;
                continue;
            }
            let load = self.load;
            let group = &files[next..next + small];
            let contents = many::all(small, |index| read_small(load, group[index]))?;
            for bytes in contents {
                let batch = self.batch()?;
                batch.bytes[batch.used..batch.used + bytes.len()].copy_from_slice(&bytes);
                if !bytes.is_empty() {
                    batch.took(bytes.len());
                }
                batch.parts.push(Part::End([0; 32]));
                if batch.is_full() {
                    self.pass_on()?;
                }
            }
            next += small;
        }
        self.pass_on()
    }

    /// How many of the next files are so small that several are read at once.
    fn small_files(&self, files: &[u32]) -> usize {
        let mut bytes = 0;
        files
            .iter()
            .take(GROUP)
            .take_while(|index| {
                let size = self.load.manifest.entries[**index as usize].size;
                bytes += size;
                size <= SMALL && bytes <= FULL as u64
            })
            .count()
    }

    /// Reads one file from `from` on. The receiver has the first `held` bytes of it.
    fn file(&mut self, index: u32, from: u64, held: u64) -> Result<(), Stop> {
        let entry = &self.load.manifest.entries[index as usize];
        let mut file = open(self.load, index)?;
        let cant_read = |_| cant_read(entry);
        if from > 0 {
            file.seek(SeekFrom::Start(from)).map_err(cant_read)?;
        }
        let mut at = from;
        while at < entry.size {
            let batch = self.batch()?;
            let end = if at < held { held } else { entry.size };
            let wanted = (end - at).min((FULL - batch.used) as u64) as usize;
            let room = &mut batch.bytes[batch.used..batch.used + wanted];
            let read = match file.read(room) {
                Ok(0) => return Err(changed(entry)),
                Ok(read) => read,
                Err(error) if error.kind() == ErrorKind::Interrupted => continue,
                Err(error) => return Err(cant_read(error)),
            };
            if at < held {
                batch.used += read;
                batch.parts.push(Part::Held(read));
            } else {
                batch.took(read);
            }
            at += read as u64;
            if batch.is_full() {
                self.pass_on()?;
            }
        }
        check(&file, entry)?;
        let batch = self.batch()?;
        batch.parts.push(Part::End([0; 32]));
        if batch.is_full() {
            self.pass_on()?;
        }
        Ok(())
    }

    fn batch(&mut self) -> Result<&mut Batch, Stop> {
        if self.batch.is_none() {
            self.batch = Some(self.pool.take().ok_or(Stop::Unwanted)?);
        }
        self.batch.as_mut().ok_or(Stop::Unwanted)
    }

    fn pass_on(&mut self) -> Result<(), Stop> {
        if self.line.is_parting() {
            return Err(Stop::Unwanted);
        }
        if let Some(batch) = self.batch.take() {
            self.out.send(batch).map_err(|_| Stop::Unwanted)?;
        }
        Ok(())
    }
}

fn changed(entry: &Entry) -> Stop {
    Stop::Failed(Failure::Changed {
        name: names::clean(&entry.name),
    })
}

fn cant_read(entry: &Entry) -> Stop {
    Stop::Failed(Failure::CantRead {
        name: names::clean(&entry.name),
    })
}

/// It has to be the file that was offered, before and after it is read.
fn check(file: &File, entry: &Entry) -> Result<(), Stop> {
    let now = file.metadata().map_err(|_| cant_read(entry))?;
    if now.is_file() && now.len() == entry.size && Modified::of(&now) == entry.modified {
        Ok(())
    } else {
        Err(changed(entry))
    }
}

/// Opens a file that was measured before. By now something else can have its name, such as a pipe,
/// where opening would wait for ever.
fn open(load: &Load, index: u32) -> Result<File, Stop> {
    let entry = &load.manifest.entries[index as usize];
    let mut options = OpenOptions::new();
    options.read(true);
    #[cfg(unix)]
    std::os::unix::fs::OpenOptionsExt::custom_flags(
        &mut options,
        libc::O_NONBLOCK | libc::O_NOFOLLOW,
    );
    let file = options
        .open(load.path(index))
        .map_err(|_| cant_read(entry))?;
    check(&file, entry)?;
    Ok(file)
}

fn read_small(load: &Load, index: u32) -> Result<Vec<u8>, Stop> {
    let entry = &load.manifest.entries[index as usize];
    let mut file = open(load, index)?;
    let mut bytes = vec![0; entry.size as usize];
    file.read_exact(&mut bytes)
        .map_err(|error| match error.kind() {
            ErrorKind::UnexpectedEof => changed(entry),
            _ => cant_read(entry),
        })?;
    check(&file, entry)?;
    Ok(bytes)
}

fn hash(
    read: &Receiver<Batch>,
    to_send: &SyncSender<Batch>,
    mut point: Point,
    mut hasher: blake3::Hasher,
    trail: &mut Trail,
) {
    while let Ok(mut batch) = read.recv() {
        let mut at = 0;
        for part in &mut batch.parts {
            match part {
                Part::Bytes(length) | Part::Held(length) => {
                    hasher.update(&batch.bytes[at..at + *length]);
                    at += *length;
                    let before = point.held;
                    point.held += *length as u64;
                    if before / MARK != point.held / MARK {
                        trail.mark(point, &hasher);
                    }
                }
                Part::End(hash) => {
                    *hash = *hasher.finalize().as_bytes();
                    hasher.reset();
                    point = Point {
                        file: point.file + 1,
                        held: 0,
                    };
                }
            }
        }
        if to_send.send(batch).is_err() {
            return;
        }
    }
}

fn send(
    hashed: &Receiver<Batch>,
    give_back: &SyncSender<Batch>,
    line: &Line,
    flow: &Flow,
) -> crate::channel::Result<()> {
    while let Ok(batch) = hashed.recv() {
        if line.is_parting() {
            return Ok(());
        }
        let mut words = line.voice.words();
        for (part, bytes) in batch.pieces() {
            match part {
                Part::Bytes(_) => {
                    for piece in bytes.chunks(BODY) {
                        words.add(kind::DATA, piece)?;
                    }
                }
                Part::Held(_) => {}
                Part::End(hash) => words.add(kind::HASH, hash)?,
            }
        }
        words.send()?;
        drop(words);
        let _ = give_back.send(batch);
    }
    // A reader that failed has the line parting before it stops, so this was all.
    if !line.is_parting() {
        flow.is_whole.store(true, Ordering::Release);
        line.voice.say(kind::SENT, &[])?;
    }
    Ok(())
}

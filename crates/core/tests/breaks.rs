//! Everything that can come in between: people who change their minds, networks that fail, disks
//! that are full, and files that change.

mod common;

use std::fs;
use std::net::TcpListener;
use std::time::{Duration, Instant};

use common::stranger::{ACCEPT, ASKING, DATA, END, GOT, HASH, SENT, Stranger};
use common::{
    Device, befriend, free_port, meet, noise, pair, pair_apart, pair_between, proxy::Proxy, tree,
    tuning,
};
use pond_core::{Answer, Command, Event, Failure, Outcome, Tuning};

const CANCELLED_HERE: Outcome = Outcome::Cancelled { by_us: true };
const CANCELLED_THERE: Outcome = Outcome::Cancelled { by_us: false };

#[test]
fn a_cut_connection_carries_on_where_it_stopped() {
    let (mut a, mut b, proxy) = pair_apart();
    let bytes = noise(90_000_000);
    let path = a.file("film.mov", &bytes);
    proxy.slow(150_000_000);
    let id = a.send(b.me.id, &[path]);
    b.wait_offer();
    b.answer(id, Answer::Accept);
    // Past a mark of the hash, then right after a new start, and then without warning.
    b.wait_arrived(id, 40_000_000);
    proxy.cut();
    a.wait_stalled(id, true);
    b.wait_stalled(id, true);
    proxy.cut_after(300_000);
    a.wait_stalled(id, false);
    a.wait_stalled(id, true);
    b.wait_arrived(id, 60_000_000);
    proxy.cut();
    assert!(matches!(b.wait_end(id), Outcome::Arrived { .. }));
    assert!(matches!(a.wait_end(id), Outcome::Arrived { .. }));
    let received = fs::read(b.folder().join("film.mov")).unwrap();
    assert_eq!(blake3::hash(&received), blake3::hash(&bytes));
    b.assert_tidy();
    // Asked once, in spite of three connections, and what had arrived was not sent again: the
    // count never went down, which `story` checks, and began again where it was.
    b.story(id);
    let after_break = a.story(id).into_iter().find_map({
        let mut stalled = false;
        move |event| match event {
            Event::Moving { stalled: true, .. } => {
                stalled = true;
                None
            }
            Event::Moving { arrived, .. } if stalled => Some(arrived),
            _ => None,
        }
    });
    assert!(after_break.unwrap() >= 40_000_000, "{after_break:?}");
}

#[test]
fn many_small_files_survive_cuts() {
    let (mut a, mut b, proxy) = pair_apart();
    befriend(&mut a, &mut b);
    for index in 0..800 {
        a.file(&format!("many/{index}"), noise(index * 31));
    }
    let many = a.dir.path().join("mine/many");
    proxy.cut_after(3_000_000);
    let id = a.send(b.me.id, std::slice::from_ref(&many));
    a.wait_stalled(id, true);
    a.wait_stalled(id, false);
    proxy.cut_after(2_000_000);
    assert!(matches!(b.wait_end(id), Outcome::Arrived { .. }));
    assert!(matches!(a.wait_end(id), Outcome::Arrived { .. }));
    assert_eq!(tree(&b.folder().join("many")), tree(&many));
}

#[test]
fn a_question_survives_a_short_break_with_its_words() {
    let (mut a, mut b, proxy) = pair_apart();
    let path = a.file("x", "x");
    let id = a.send(b.me.id, &[path]);
    let words = b.wait_offer().words;
    let shown = a.wait("the words", |event| match event {
        Event::Words { words, .. } => Some(words.clone()),
        _ => None,
    });
    assert_eq!(Some(shown), words);
    proxy.cut();
    // Answered while nobody is connected.
    b.answer(id, Answer::Accept);
    assert!(matches!(a.wait_end(id), Outcome::Arrived { .. }));
    assert!(matches!(b.wait_end(id), Outcome::Arrived { .. }));
    // The words came once on each side, which `story` checks.
    a.story(id);
    b.story(id);
}

#[test]
fn a_question_survives_any_number_of_breaks() {
    let (mut a, mut b, proxy) = pair_apart();
    let path = a.file("x", "x");
    let id = a.send(b.me.id, &[path]);
    b.wait_offer();
    a.wait("the words", |event| {
        matches!(event, Event::Words { .. }).then_some(())
    });
    for _ in 0..4 {
        proxy.cut();
        std::thread::sleep(Duration::from_millis(700));
    }
    b.answer(id, Answer::Accept);
    assert!(matches!(a.wait_end(id), Outcome::Arrived { .. }));
    assert!(matches!(b.wait_end(id), Outcome::Arrived { .. }));
    a.story(id);
    b.story(id);
}

/// The sender gave up while the receiver slept. The question must not stay, nor a yes to it wait
/// for minutes.
#[test]
fn a_question_goes_when_its_sender_has_given_up() {
    let (mut a, mut b, proxy) = pair_between(
        Tuning {
            unasked: Duration::from_millis(500),
            ..tuning()
        },
        Tuning {
            unasked: Duration::from_secs(25),
            ..tuning()
        },
    );
    for accepts in [false, true] {
        let path = a.file("x", "x");
        let id = a.send(b.me.id, &[path]);
        b.wait_offer();
        proxy.refuse(true);
        let started = Instant::now();
        if accepts {
            b.answer(id, Answer::Accept);
        }
        assert_eq!(a.wait_end(id), Outcome::Failed(Failure::Lost));
        assert_eq!(b.wait_end(id), Outcome::Failed(Failure::Lost));
        assert!(started.elapsed() < Duration::from_secs(8));
        b.story(id);
        b.assert_tidy();
        proxy.refuse(false);
        // It takes a moment until a stranger may ask again.
        std::thread::sleep(Duration::from_millis(2100));
    }
}

#[test]
fn a_transfer_ends_when_its_sender_was_restarted() {
    let (mut a, mut b, proxy) = pair_between(
        tuning(),
        Tuning {
            lost: Duration::from_secs(25),
            ..tuning()
        },
    );
    befriend(&mut a, &mut b);
    proxy.slow(20_000_000);
    let path = a.file("x", noise(60_000_000));
    let id = a.send(b.me.id, &[path]);
    b.wait_arrived(id, 1_000_000);
    // As when it is killed: nobody hears a word of it.
    proxy.refuse(true);
    b.wait_stalled(id, true);
    let mut a = a.restart();
    let started = Instant::now();
    assert_eq!(b.wait_end(id), Outcome::Failed(Failure::Lost));
    assert!(started.elapsed() < Duration::from_secs(8));
    b.assert_tidy();
    proxy.refuse(false);
    a.seen();
}

#[test]
fn a_receiver_that_was_restarted_asks_again_and_begins_afresh() {
    let slow = Tuning {
        silence: Duration::from_secs(40),
        ..tuning()
    };
    let mut a = Device::tuned("Ann", slow);
    let someone = Stranger::new();
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let port = listener.local_addr().unwrap().port();
    let path = a.file("x", noise(100));
    let them = someone.id;
    let (go, going) = std::sync::mpsc::channel();
    std::thread::spawn(move || {
        let take = || loop {
            if let Some(mut talk) = someone.answer(&listener)
                && talk.take_offer(port).is_some()
            {
                return talk;
            }
        };
        let mut talk = take();
        talk.say(ACCEPT, &[0; 12]);
        // Right after the yes, so too soon to be told at once. It has to be told all the same.
        talk.say(GOT, &60_u64.to_be_bytes());
        going.recv().unwrap();
        drop(talk);
        let mut talk = take();
        let pair = talk.pair.unwrap();
        talk.say(ASKING, &pair);
        going.recv().unwrap();
        talk.say(ACCEPT, &[0; 12]);
        talk.say(GOT, &10_u64.to_be_bytes());
        talk.hear_until(SENT).unwrap();
        talk.say(GOT, &100_u64.to_be_bytes());
        talk.say(END, &[0]);
        while talk.hear().is_some() {}
    });
    a.command(Command::Visit {
        address: format!("127.0.0.1:{port}"),
    });
    a.wait_peer(them);
    let id = a.send(them, &[path]);
    let sent = Instant::now();
    a.wait_arrived(id, 60);
    // Without waiting for the next keepalive, which is ten seconds away.
    assert!(sent.elapsed() < Duration::from_secs(8));
    go.send(()).unwrap();
    a.wait_stalled(id, true);
    a.wait("a new question", |event| {
        matches!(event, Event::Sending { transfer, .. } if *transfer == id).then_some(())
    });
    // The words are new ones, on both sides.
    a.wait("its words", |event| {
        matches!(event, Event::Words { .. }).then_some(())
    });
    go.send(()).unwrap();
    let first = a.wait("progress", |event| match event {
        Event::Moving { arrived, .. } => Some(*arrived),
        _ => None,
    });
    assert_eq!(first, 0);
    assert!(matches!(a.wait_end(id), Outcome::Arrived { .. }));
}

/// The words didn't match, and that was seen only after the other side had said yes.
#[test]
fn whoever_is_stopped_at_the_first_meeting_stays_a_stranger() {
    let (mut a, mut b, proxy) = pair_apart();
    proxy.slow(20_000_000);
    let path = a.file("x", noise(60_000_000));
    let id = a.send(b.me.id, &[path]);
    b.wait_offer();
    b.answer(id, Answer::Accept);
    a.wait_arrived(id, 1);
    a.cancel(id);
    assert_eq!(a.wait_end(id), CANCELLED_HERE);
    assert!(!a.wait_peer(b.me.id).known);
    assert_eq!(b.wait_end(id), CANCELLED_THERE);
    let path = a.file("y", "y");
    let id = a.send(b.me.id, &[path]);
    let words = b.wait_offer().words.expect("they meet again");
    let shown = a.wait("the words", |event| match event {
        Event::Words { words, .. } => Some(words.clone()),
        _ => None,
    });
    assert_eq!(shown, words);
    b.answer(id, Answer::Accept);
    assert!(matches!(a.wait_end(id), Outcome::Arrived { .. }));
}

#[test]
fn a_connection_that_falls_silent_is_noticed_and_a_lost_one_is_given_up() {
    let port = free_port();
    let proxy = Proxy::start(port);
    let quick = Tuning {
        silence: Duration::from_millis(1500),
        lost: Duration::from_secs(2),
        ..tuning()
    };
    let mut a = Device::tuned("Ann", quick);
    let dir = tempfile::tempdir().unwrap();
    fs::create_dir(dir.path().join("folder")).unwrap();
    let mut b = Device::start_in(
        dir,
        "Bob",
        port,
        Tuning {
            told_port: Some(proxy.port),
            ..quick
        },
    );
    a.command(Command::Visit {
        address: format!("127.0.0.1:{}", proxy.port),
    });
    a.wait_peer(b.me.id);
    proxy.slow(5_000_000);
    let path = a.file("x", noise(50_000_000));
    let id = a.send(b.me.id, &[path]);
    b.wait_offer();
    b.answer(id, Answer::Accept);
    b.wait_arrived(id, 500_000);
    proxy.silence(true);
    a.wait_stalled(id, true);
    b.wait_stalled(id, true);
    assert_eq!(a.wait_end(id), Outcome::Failed(Failure::Lost));
    assert_eq!(b.wait_end(id), Outcome::Failed(Failure::Lost));
    b.assert_tidy();
    assert_eq!(fs::read_dir(b.folder()).unwrap().count(), 0);
}

#[test]
fn a_question_can_wait_as_long_as_it_takes() {
    let quick = Tuning {
        silence: Duration::from_millis(800),
        ..tuning()
    };
    let (mut a, mut b) = (Device::tuned("Ann", quick), Device::tuned("Bob", quick));
    meet(&mut a, &mut b);
    let path = a.file("x", "x");
    let id = a.send(b.me.id, &[path]);
    b.wait_offer();
    // Far longer than a silent connection is taken for a live one.
    std::thread::sleep(Duration::from_millis(2500));
    b.answer(id, Answer::Accept);
    assert!(matches!(b.wait_end(id), Outcome::Arrived { .. }));
    assert!(matches!(a.wait_end(id), Outcome::Arrived { .. }));
    // Without keepalives the connection is lost and made again in between.
    let is_stalled = |event: &Event| matches!(event, Event::Moving { stalled: true, .. });
    assert!(!a.story(id).iter().any(is_stalled) && !b.story(id).iter().any(is_stalled));
}

#[test]
fn cancelling_while_the_other_side_is_asked() {
    let (mut a, mut b) = pair();
    let path = a.file("x", "x");
    // By the sender.
    let id = a.send(b.me.id, std::slice::from_ref(&path));
    b.wait_offer();
    a.cancel(id);
    assert_eq!(a.wait_end(id), CANCELLED_HERE);
    assert_eq!(b.wait_end(id), CANCELLED_THERE);
    // A late answer changes nothing.
    b.answer(id, Answer::Accept);
    // By the receiver.
    let id = a.send(b.me.id, &[path]);
    b.wait_offer();
    b.cancel(id);
    assert_eq!(b.wait_end(id), CANCELLED_HERE);
    assert_eq!(a.wait_end(id), CANCELLED_THERE);
    a.story(id);
    b.story(id);
    assert_eq!(fs::read_dir(b.folder()).unwrap().count(), 0);
}

#[test]
fn cancelling_under_way() {
    let (mut a, mut b, proxy) = pair_apart();
    befriend(&mut a, &mut b);
    let path = a.file("x", noise(60_000_000));
    proxy.slow(60_000_000);
    for by_sender in [true, false] {
        let id = a.send(b.me.id, std::slice::from_ref(&path));
        b.wait_arrived(id, 1_000_000);
        if by_sender {
            a.cancel(id);
            assert_eq!(a.wait_end(id), CANCELLED_HERE);
            assert_eq!(b.wait_end(id), CANCELLED_THERE);
        } else {
            b.cancel(id);
            assert_eq!(b.wait_end(id), CANCELLED_HERE);
            assert_eq!(a.wait_end(id), CANCELLED_THERE);
        }
        a.story(id);
        b.story(id);
        b.assert_tidy();
        assert!(!b.folder().join("x").exists());
    }
}

#[test]
fn cancelling_at_any_moment_ends_both_sides_once() {
    let (mut a, mut b) = pair();
    befriend(&mut a, &mut b);
    let path = a.file("x", noise(3_000_000));
    for step in 0..30 {
        let id = a.send(b.me.id, std::slice::from_ref(&path));
        std::thread::sleep(Duration::from_micros(step * 700));
        if step % 2 == 0 {
            a.cancel(id);
        } else {
            b.cancel(id);
        }
        a.wait_end(id);
        a.story(id);
        // The other side may never have heard of it. If it has, it has to end there too.
        if b.seen()
            .iter()
            .any(|event| matches!(event, Event::Offered { transfer, .. } if *transfer == id))
        {
            let ended =
                |event: &Event| matches!(event, Event::Ended { transfer, .. } if *transfer == id);
            if !b.seen().iter().any(ended) {
                b.wait_end(id);
            }
            b.story(id);
        }
    }
    b.assert_tidy();
}

#[test]
fn cancelling_without_a_connection_reaches_the_other_side_later() {
    let (mut a, mut b, proxy) = pair_apart();
    befriend(&mut a, &mut b);
    let path = a.file("x", noise(60_000_000));
    proxy.slow(60_000_000);
    for by_sender in [true, false] {
        let id = a.send(b.me.id, std::slice::from_ref(&path));
        b.wait_arrived(id, 1_000_000);
        proxy.refuse(true);
        a.wait_stalled(id, true);
        b.wait_stalled(id, true);
        if by_sender {
            a.cancel(id);
            assert_eq!(a.wait_end(id), CANCELLED_HERE);
            proxy.refuse(false);
            assert_eq!(b.wait_end(id), CANCELLED_THERE);
        } else {
            b.cancel(id);
            assert_eq!(b.wait_end(id), CANCELLED_HERE);
            b.assert_tidy();
            proxy.refuse(false);
            assert_eq!(a.wait_end(id), CANCELLED_THERE);
        }
        b.assert_tidy();
    }
}

#[test]
fn a_file_that_changes_on_the_way_is_not_delivered() {
    let (mut a, mut b, proxy) = pair_apart();
    befriend(&mut a, &mut b);
    let path = a.file("log.txt", noise(60_000_000));
    proxy.slow(60_000_000);
    let id = a.send(b.me.id, std::slice::from_ref(&path));
    b.wait_arrived(id, 1_000_000);
    use std::io::Write;
    let mut log = fs::OpenOptions::new().append(true).open(&path).unwrap();
    log.write_all(b"one line more").unwrap();
    let changed = Outcome::Failed(Failure::Changed {
        name: "log.txt".into(),
    });
    assert_eq!(a.wait_end(id), changed);
    assert_eq!(b.wait_end(id), changed);
    b.assert_tidy();
    assert!(!b.folder().join("log.txt").exists());
}

#[test]
fn a_file_that_goes_away_before_the_answer_fails_on_both_sides() {
    let (mut a, mut b) = pair();
    let path = a.file("x", "x");
    let id = a.send(b.me.id, std::slice::from_ref(&path));
    b.wait_offer();
    fs::remove_file(path).unwrap();
    b.answer(id, Answer::Accept);
    let failed = Outcome::Failed(Failure::CantRead { name: "x".into() });
    assert_eq!(a.wait_end(id), failed);
    assert_eq!(b.wait_end(id), failed);
    b.assert_tidy();
}

#[test]
fn no_room_is_said_before_anything_moves() {
    let (mut a, mut b) = pair();
    let path = a.file("huge", "");
    // NTFS holds no file of 16 TiB or more.
    let size = if cfg!(windows) { 15 << 40 } else { 1 << 50 };
    // Takes no room here: it is one big hole.
    let file = fs::File::create(&path).unwrap();
    #[cfg(windows)]
    may_have_holes(&file);
    file.set_len(size).unwrap();
    let id = a.send(b.me.id, &[path]);
    assert_eq!(b.wait_offer().contents.bytes, size);
    b.answer(id, Answer::Accept);
    for outcome in [a.wait_end(id), b.wait_end(id)] {
        let Outcome::Failed(Failure::NoRoom { needed, free }) = outcome else {
            panic!("{outcome:?}");
        };
        assert!(needed == size && free < size && free > 0);
    }
    b.assert_tidy();
}

/// Without this, Windows sets the room aside at once.
#[cfg(windows)]
fn may_have_holes(file: &fs::File) {
    use std::os::windows::io::AsRawHandle;
    use windows_sys::Win32::System::IO::DeviceIoControl;
    use windows_sys::Win32::System::Ioctl::FSCTL_SET_SPARSE;
    let (none, mut written) = (std::ptr::null_mut(), 0);
    // SAFETY: the file is open, and this takes and gives nothing but the number of bytes given.
    let is_done = unsafe {
        DeviceIoControl(
            file.as_raw_handle(),
            FSCTL_SET_SPARSE,
            none,
            0,
            none,
            0,
            &raw mut written,
            none.cast(),
        )
    };
    assert_ne!(is_done, 0, "{}", std::io::Error::last_os_error());
}

#[test]
fn a_folder_that_cant_be_written_to() {
    let (mut a, mut b) = pair();
    let path = a.file("x", "x");
    let missing = b.dir.path().join("missing");
    b.command(Command::SaveTo {
        folder: missing.clone(),
    });
    let id = a.send(b.me.id, std::slice::from_ref(&path));
    b.wait_offer();
    b.answer(id, Answer::Accept);
    assert_eq!(a.wait_end(id), Outcome::Failed(Failure::CantWrite));
    assert_eq!(b.wait_end(id), Outcome::Failed(Failure::CantWrite));
    assert!(!missing.exists());
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        let locked = b.dir.path().join("locked");
        fs::create_dir(&locked).unwrap();
        fs::set_permissions(&locked, fs::Permissions::from_mode(0o500)).unwrap();
        b.command(Command::SaveTo {
            folder: locked.clone(),
        });
        let id = a.send(b.me.id, &[path]);
        b.wait_offer();
        b.answer(id, Answer::Accept);
        assert_eq!(a.wait_end(id), Outcome::Failed(Failure::CantWrite));
        assert_eq!(b.wait_end(id), Outcome::Failed(Failure::CantWrite));
        fs::set_permissions(&locked, fs::Permissions::from_mode(0o700)).unwrap();
        assert_eq!(fs::read_dir(&locked).unwrap().count(), 0);
    }
}

#[test]
fn leaving_ends_transfers_and_the_others_see_it_at_once() {
    let (mut a, mut b, proxy) = pair_apart();
    befriend(&mut a, &mut b);
    proxy.slow(20_000_000);
    let path = a.file("x", noise(60_000_000));
    let id = a.send(b.me.id, &[path]);
    b.wait_arrived(id, 1_000_000);
    let started = Instant::now();
    let folder = b.folder();
    let dir = b.leave();
    assert!(
        started.elapsed() < Duration::from_secs(3),
        "{:?}",
        started.elapsed()
    );
    assert_eq!(a.wait_end(id), CANCELLED_THERE);
    let names = fs::read_dir(folder)
        .unwrap()
        .map(|entry| entry.unwrap().file_name());
    assert_eq!(names.collect::<Vec<_>>(), ["first"]);
    drop(dir);
}

#[test]
fn people_come_go_and_are_renamed() {
    let (mut a, b) = pair();
    b.command(Command::Rename {
        name: "  Bob’s \u{202e}new Mac ".into(),
    });
    assert_eq!(a.wait_peer(b.me.id).name, "Bob’s new Mac");
    b.command(Command::Rename { name: " ".into() });
    assert_eq!(a.wait_peer(b.me.id).name, "Bob");
    let id = b.me.id;
    let started = Instant::now();
    let dir = b.leave();
    a.wait_gone(id);
    assert!(
        started.elapsed() < Duration::from_secs(2),
        "{:?}",
        started.elapsed()
    );
    // Dropping the commands is leaving too.
    let port = a.port;
    let commands = a.link.commands.clone();
    let events = a.link.events.clone();
    let home = a.dir.path().join("home");
    let kept = {
        let Device { link, dir, .. } = a;
        drop(link);
        drop(commands);
        dir
    };
    while events.recv_blocking().is_ok() {}
    assert!(home.exists());
    // Everything is free again.
    let mut a = Device::start_in(kept, "Ann", port, tuning());
    let mut b = Device::start_in(dir, "Bob", free_port(), tuning());
    meet(&mut a, &mut b);
}

#[test]
fn a_device_that_vanishes_is_gone_soon_and_can_come_back() {
    let mut a = Device::start("Ann");
    let someone = Stranger::new();
    let port = free_port();
    let visit = Command::Visit {
        address: format!("127.0.0.1:{port}"),
    };
    let come = |a: &mut Device| {
        let listener = TcpListener::bind(("127.0.0.1", port)).unwrap();
        a.command(visit.clone());
        let mut talk = someone.answer(&listener).unwrap();
        talk.hello(port);
        talk.hear();
        a.wait_peer(someone.id);
        listener
    };
    // No goodbye, as when the power fails.
    drop(come(&mut a));
    let started = Instant::now();
    a.wait_gone(someone.id);
    // Windows calls a closed port three times before it says so, and each greeting waits for that.
    let most = Duration::from_secs(if cfg!(windows) { 12 } else { 9 });
    assert!(started.elapsed() < most, "{:?}", started.elapsed());
    come(&mut a);
}

#[test]
fn a_transfer_goes_on_when_its_receiver_was_gone_for_a_while() {
    let mut a = Device::start("Ann");
    let someone = Stranger::new();
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let port = listener.local_addr().unwrap().port();
    let path = a.file("x", noise(100));
    let them = someone.id;
    // Takes a transfer's connection up to the yes, and gives the id that was offered.
    let accept = move |listener: &TcpListener, held: u8| loop {
        let Some(mut talk) = someone.answer(listener) else {
            continue;
        };
        if let Some(id) = talk.take_offer(port) {
            talk.say(ACCEPT, &[0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, held]);
            return (talk, id);
        }
    };
    let (send_first, first) = std::sync::mpsc::channel();
    let server = std::thread::spawn({
        let accept = accept.clone();
        move || send_first.send(accept(&listener, 0)).unwrap()
    });
    a.command(Command::Visit {
        address: format!("127.0.0.1:{port}"),
    });
    a.wait_peer(them);
    let id = a.send(them, &[path]);
    let (talk, offered) = first.recv().unwrap();
    assert_eq!(offered, id.0);
    server.join().unwrap();
    drop(talk);
    a.wait_gone(them);
    let listener = TcpListener::bind(("127.0.0.1", port)).unwrap();
    let (mut talk, offered) = accept(&listener, 40);
    assert_eq!(offered, id.0);
    // Only what is missing, and the hash over all of it.
    assert_eq!(talk.hear_until(DATA).unwrap(), noise(100)[40..]);
    let hash = blake3::hash(&noise(100));
    assert_eq!(talk.hear_until(HASH).unwrap(), hash.as_bytes());
    talk.hear_until(SENT).unwrap();
    talk.say(END, &[0]);
    assert!(matches!(a.wait_end(id), Outcome::Arrived { .. }));
}

#[test]
fn visiting_nobody_or_oneself_finds_nobody() {
    let mut a = Device::start("Ann");
    for address in [
        format!("127.0.0.1:{}", free_port()),
        a.address(),
        "127.0.0.1:x".into(),
    ] {
        a.command(Command::Visit {
            address: address.clone(),
        });
        a.wait("nobody", |event| {
            matches!(event, Event::NotFound { address: told } if *told == address).then_some(())
        });
    }
}

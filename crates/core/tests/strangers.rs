//! Devices that don't keep to the protocol, or keep to it in bad faith.

mod common;

use std::fs;
use std::io::{Read, Write};
use std::net::{Shutdown, TcpListener};
use std::sync::atomic::{AtomicUsize, Ordering};
use std::time::{Duration, Instant};

use common::stranger::{self, *};
use common::{Device, befriend, meet, new_id, noise, pair, tuning};
use pond_core::{Answer, Command, Event, Failure, Outcome, TransferId};

const FILE: u8 = 0;
const FOLDER: u8 = 1;

/// Still does what it is there for.
fn assert_well(device: &mut Device) {
    let mut friend = Device::start("Friend");
    meet(&mut friend, device);
    let path = friend.file("fine", "fine");
    let id = friend.send(device.me.id, &[path]);
    while device.wait_offer().transfer != id {}
    device.answer(id, Answer::Accept);
    assert!(matches!(friend.wait_end(id), Outcome::Arrived { .. }));
}

/// The code of the last word, once it comes.
fn ending(talk: &mut Talk) -> Option<u8> {
    talk.hear_until(END).map(|body| body[0])
}

#[test]
fn an_honest_stranger_is_served_as_the_protocol_says() {
    let mut b = Device::start("Bob");
    let someone = Stranger::new();
    let mut talk = someone.call(b.port, 9);
    assert_eq!(talk.them, b.me.id);
    let ours = [8; 32];
    talk.say(COMMIT, blake3::hash(&ours).as_bytes());
    let id = new_id();
    let entries: [Entry; 2] = [(FOLDER, 0, 0, b"d"), (FILE, 1, 5, b"f")];
    // In as many pieces as there can be.
    for byte in stranger::offer(id, &entries) {
        talk.say(OFFER, &[byte]);
    }
    talk.say(OFFERED, &[]);
    let theirs: [u8; 32] = talk.hear_until(NONCE).unwrap().try_into().unwrap();
    talk.say(REVEAL, &ours);
    let offer = b.wait_offer();
    assert_eq!((offer.transfer, offer.from), (id, someone.id));
    let shown = talk.hear_until(ASKING).unwrap();
    assert_eq!(shown, talk.words(&ours, &theirs));
    assert!(offer.words.is_some());
    b.answer(id, Answer::Accept);
    assert_eq!(talk.hear_until(ACCEPT).unwrap(), [0; 12]);
    talk.say(DATA, b"he");
    talk.say(DATA, b"llo");
    talk.say(HASH, blake3::hash(b"hello").as_bytes());
    talk.say(SENT, &[]);
    assert_eq!(talk.hear_until(GOT).unwrap().len(), 8);
    assert_eq!(ending(&mut talk), Some(0));
    assert_eq!(fs::read(b.folder().join("d/f")).unwrap(), b"hello");

    // It missed the end, and asks how it went: told again, and nothing is received twice.
    let mut talk = someone.offer(b.port, id, &entries);
    assert_eq!(ending(&mut talk), Some(0));
    // The same id with other files, or from somebody else, is not that transfer.
    let mut talk = someone.offer(b.port, id, &entries[..1]);
    assert_eq!(talk.hear(), None);
    let mut talk = Stranger::new().offer(b.port, id, &entries);
    assert_eq!(talk.hear(), None);
    b.story(id);
    assert_eq!(fs::read_dir(b.folder()).unwrap().count(), 1);
}

#[test]
fn hostile_offers_are_refused_without_a_question() {
    let mut b = Device::start("Bob");
    let long = [b'n'; 1025];
    let hostile: [&[Entry]; 13] = [
        &[(FILE, 0, 1, b"../up")],
        &[(FILE, 0, 1, b"..")],
        &[(FOLDER, 0, 0, b".."), (FILE, 1, 1, b"x")],
        &[(FILE, 0, 1, b"/tmp/pond-was-here")],
        &[(FILE, 0, 1, b".\xe2\x80\xae.")],
        &[(FILE, 0, 1, b"")],
        &[(FILE, 0, 1, b"nul\0")],
        &[(FILE, 0, 1, b"\xff\xfe")],
        &[(FILE, 0, 1, &long)],
        &[(FILE, 0, 1, b"f"), (FILE, 1, 1, b"in a file")],
        &[(FILE, 7, 1, b"nowhere")],
        &[(FILE, 0, u64::MAX, b"a"), (FILE, 0, u64::MAX, b"b")],
        &[(FILE, 0, 1, b"fine"), (4, 0, 1, b"flags")],
    ];
    for entries in hostile {
        let mut talk = Stranger::new().offer(b.port, new_id(), entries);
        assert_eq!(talk.hear(), None, "{entries:?}");
    }
    let offers = b
        .seen()
        .iter()
        .filter(|event| matches!(event, Event::Offered { .. }));
    assert_eq!(offers.count(), 0);
    assert_eq!(fs::read_dir(b.folder()).unwrap().count(), 0);
    assert_well(&mut b);
}

#[test]
fn files_that_arent_what_was_offered_never_get_a_name() {
    let mut b = Device::start("Bob");
    type Messages<'a> = &'a [(u8, &'a [u8])];
    let cases: [(&str, Messages, Option<u8>); 7] = [
        ("too long", &[(DATA, b"123456")], None),
        ("too short", &[(DATA, b"1234"), (HASH, &[0; 32])], None),
        ("without an end", &[(DATA, b"12345"), (SENT, b"")], None),
        ("nothing at all", &[(SENT, b"")], None),
        ("half a hash", &[(DATA, b"12345"), (HASH, &[0; 31])], None),
        (
            "another hash",
            &[(DATA, b"12345"), (HASH, &[0; 32])],
            Some(7),
        ),
        ("out of turn", &[(DATA, b"12"), (OFFER, b"x")], None),
    ];
    for (what, messages, code) in cases {
        let someone = Stranger::new();
        let id = new_id();
        let mut talk = someone.offer(b.port, id, &[(FILE, 0, 5, b"five")]);
        while b.wait_offer().transfer != id {}
        b.answer(id, Answer::Accept);
        talk.hear_until(ACCEPT).unwrap();
        for (kind, body) in messages {
            talk.say(*kind, body);
        }
        assert_eq!(ending(&mut talk), code, "{what}");
        let outcome = b.wait_end(id);
        let is_named = match code {
            Some(_) => matches!(outcome, Outcome::Failed(Failure::Changed { .. })),
            None => matches!(outcome, Outcome::Failed(Failure::Other(_))),
        };
        assert!(is_named, "{what}: {outcome:?}");
        b.story(id);
        b.assert_tidy();
    }
    assert_eq!(fs::read_dir(b.folder()).unwrap().count(), 0);
}

#[test]
fn files_before_the_answer_are_refused() {
    let mut b = Device::start("Bob");
    let id = new_id();
    let mut talk = Stranger::new().offer(b.port, id, &[(FILE, 0, 5, b"five")]);
    b.wait_offer();
    talk.say(DATA, b"12345");
    assert!(matches!(b.wait_end(id), Outcome::Failed(Failure::Other(_))));
    assert_eq!(ending(&mut talk), None);
    assert_eq!(fs::read_dir(b.folder()).unwrap().count(), 0);
}

#[test]
fn another_nonce_than_the_promised_one_is_caught() {
    let mut b = Device::start("Bob");
    let mut talk = Stranger::new().call(b.port, 9);
    talk.say(COMMIT, blake3::hash(&[1; 32]).as_bytes());
    talk.say(OFFER, &stranger::offer(new_id(), &[(FILE, 0, 1, b"x")]));
    talk.say(OFFERED, &[]);
    talk.hear_until(NONCE).unwrap();
    talk.say(REVEAL, &[2; 32]);
    assert_eq!(talk.hear(), None);
    let offers = b
        .seen()
        .iter()
        .filter(|event| matches!(event, Event::Offered { .. }));
    assert_eq!(offers.count(), 0);
}

#[test]
fn strangers_can_ask_only_so_much() {
    const BUSY: u8 = 3;
    let mut b = Device::start("Bob");
    let file: &[Entry] = &[(FILE, 0, 1, b"x")];
    let first = Stranger::new();
    let mut open = vec![first.offer(b.port, new_id(), file)];
    assert!(open[0].hear_until(ASKING).is_some());
    // One question each.
    assert_eq!(ending(&mut first.offer(b.port, new_id(), file)), Some(BUSY));
    for _ in 1..8 {
        let mut talk = Stranger::new().offer(b.port, new_id(), file);
        assert!(talk.hear_until(ASKING).is_some());
        open.push(talk);
    }
    // Eight in all.
    let mut ninth = Stranger::new().offer(b.port, new_id(), file);
    assert_eq!(ending(&mut ninth), Some(BUSY));
    // An answer makes room for the next.
    let id = b.wait_offer().transfer;
    b.answer(id, Answer::Decline);
    assert_eq!(ending(&mut open[0]), Some(1));
    let mut next = Stranger::new().offer(b.port, new_id(), file);
    assert!(next.hear_until(ASKING).is_some());
}

/// Somebody in the middle knows the words on the sender's screen, and wants the same ones here. A
/// new key for each try costs nothing.
#[test]
fn the_words_cant_be_guessed_by_calling_again_and_again() {
    let mut b = Device::start("Bob");
    let port = b.port;
    let guesses = AtomicUsize::new(0);
    let end = Instant::now() + Duration::from_secs(2);
    std::thread::scope(|scope| {
        for hangs_up in [true, true, true, false, false, false] {
            let guesses = &guesses;
            scope.spawn(move || {
                while Instant::now() < end {
                    let (someone, id) = (Stranger::new(), new_id());
                    let file: &[Entry] = &[(FILE, 0, 1, b"x")];
                    let mut talk = if hangs_up {
                        someone.half_offer(port, id, file)
                    } else {
                        someone.offer(port, id, file)
                    };
                    guesses.fetch_add(usize::from(talk.pair.is_some()), Ordering::Relaxed);
                    // Or takes the question back once it is there.
                    if !hangs_up && talk.hear_until(ASKING).is_some() {
                        talk.say(END, &[2]);
                        talk.hear();
                    }
                }
            });
        }
    });
    let guesses = guesses.into_inner();
    assert!((1..=8).contains(&guesses), "{guesses} guesses");
    let is_offer = |event: &&Event| matches!(event, Event::Offered { .. });
    assert!(b.seen().iter().filter(is_offer).count() <= 8);
}

#[test]
fn one_stranger_cant_ask_again_and_again() {
    let mut b = Device::start("Bob");
    let someone = Stranger::new();
    let started = Instant::now();
    while started.elapsed() < Duration::from_secs(3) {
        let mut talk = someone.offer(b.port, new_id(), &[(FILE, 0, 1, b"x")]);
        if talk.hear_until(ASKING).is_some() {
            talk.say(END, &[2]);
            talk.hear();
        }
    }
    let is_offer = |event: &&Event| matches!(event, Event::Offered { .. });
    // The second one is let through, for somebody who took the wrong file.
    assert_eq!(b.seen().iter().filter(is_offer).count(), 2);
}

#[test]
fn files_accepted_together_dont_get_the_same_room() {
    fn accepted(b: &mut Device, size: u64) -> (TransferId, Talk) {
        let id = new_id();
        let talk = Stranger::new().offer(b.port, id, &[(FILE, 0, size, b"big")]);
        while b.wait_offer().transfer != id {}
        b.answer(id, Answer::Accept);
        (id, talk)
    }
    let no_room = |mut talk: Talk| {
        let body = talk.hear_until(END).unwrap();
        assert_eq!(body[0], 4);
        u64::from_be_bytes(body[9..].try_into().unwrap())
    };
    let mut b = Device::start("Bob");
    let free = no_room(accepted(&mut b, 1 << 60).1);
    let most = free / 10 * 6;
    let (first, mut one) = accepted(&mut b, most);
    assert!(one.hear_until(ACCEPT).is_some());
    let left = no_room(accepted(&mut b, most).1);
    assert!(left < free / 2, "{left} of {free}");
    // Once the first is over, its room is there again.
    one.say(END, &[2]);
    b.wait_end(first);
    let (_, mut third) = accepted(&mut b, most);
    assert!(third.hear_until(ACCEPT).is_some());
}

#[test]
fn a_friend_gets_through_while_strangers_fill_the_place() {
    let (mut a, mut b) = pair();
    befriend(&mut a, &mut b);
    let mut silent: Vec<_> = (0..60).map(|_| stranger::connect(b.port)).collect();
    let _asking: Vec<_> = (0..8)
        .map(|_| Stranger::new().offer(b.port, new_id(), &[(FILE, 0, 1, b"x")]))
        .collect();
    let path = a.file("still", "x");
    let id = a.send(b.me.id, &[path]);
    assert!(matches!(a.wait_end(id), Outcome::Arrived { .. }));
    assert!(matches!(b.wait_end(id), Outcome::Arrived { .. }));
    // The oldest of those who say nothing were pushed out at once, well before their time.
    let started = Instant::now();
    let closed = |tcps: &mut [std::net::TcpStream]| {
        for tcp in tcps {
            assert_eq!(tcp.read(&mut [0; 9]).unwrap_or(0), 0);
        }
        started.elapsed()
    };
    assert!(closed(&mut silent[..25]) < Duration::from_millis(500));
    closed(&mut silent[25..]);
    assert!(started.elapsed() < Duration::from_secs(4));
}

#[test]
fn garbage_and_dripping_bytes_are_closed_without_an_answer() {
    let mut b = Device::start("Bob");
    let closed = |tcp: &mut std::net::TcpStream| {
        let mut answer = Vec::new();
        let _ = tcp.read_to_end(&mut answer);
        assert_eq!(answer, b"");
    };
    for garbage in [
        &b"GET / HTTP/1.1\r\nHost: x\r\n\r\n"[..],
        &[0; 100],
        &[0xff; 70_000],
        &[0, 5, 1, 2, 3, 4, 5],
        &noise(5000),
    ] {
        let mut tcp = stranger::connect(b.port);
        let _ = tcp.write_all(garbage);
        closed(&mut tcp);
    }
    // A byte at a time never gets past the time for a handshake.
    let mut tcp = stranger::connect(b.port);
    let started = Instant::now();
    let _ = tcp.write_all(&[0, 200]);
    while tcp.write_all(&[1]).is_ok() && started.elapsed() < Duration::from_secs(20) {
        std::thread::sleep(Duration::from_millis(50));
    }
    assert!(
        started.elapsed() < Duration::from_secs(5),
        "{:?}",
        started.elapsed()
    );

    // After the handshake: noise that doesn't decrypt, and messages that make no sense.
    let mut talk = Stranger::new().shake(b.port);
    stranger::write(&mut talk.tcp, &noise(300));
    assert_eq!(talk.hear(), None);
    let mut talk = Stranger::new().shake(b.port);
    stranger::write(&mut talk.tcp, &[1, 2, 3]);
    assert_eq!(talk.hear(), None);
    for (kind, body) in [
        (HELLO, &[0; 3][..]),
        (HELLO, &[1; 5000]),
        (DATA, b"x"),
        (99, b""),
    ] {
        let mut talk = Stranger::new().shake(b.port);
        talk.say(kind, body);
        assert_eq!(talk.hear(), None, "{kind}");
    }
    for (kind, body) in [
        (COMMIT, &[0; 31][..]),
        (WITHDRAW, &[0; 3]),
        (ABOUT, &[0; 3]),
        (ACCEPT, &[0; 12]),
        (77, b""),
    ] {
        let mut talk = Stranger::new().call(b.port, 9);
        talk.say(kind, body);
        assert_eq!(talk.hear(), None, "{kind}");
    }
    assert_well(&mut b);
}

#[test]
fn another_version_is_told_which_one_this_is() {
    let b = Device::start("Bob");
    let mut tcp = stranger::connect(b.port);
    // The first message of the handshake, from a Pond of version 2: any key, and its number.
    let mut first = noise(32);
    first.push(2);
    stranger::write(&mut tcp, &first);
    assert_eq!(stranger::read(&mut tcp), Some(vec![1]));
    assert_eq!(stranger::read(&mut tcp), None);
}

#[test]
fn a_pond_of_another_version_is_named_as_the_reason() {
    let mut a = Device::start("Ann");
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let port = listener.local_addr().unwrap().port();
    let someone = Stranger::new();
    let id = someone.id;
    let (switch, switched) = std::sync::mpsc::channel();
    std::thread::spawn(move || {
        let mut talk = someone.answer(&listener).unwrap();
        talk.hello(port);
        talk.hear_until(HELLO).unwrap();
        // It is updated while nobody looks.
        switch.send(()).unwrap();
        for mut tcp in listener.incoming().flatten() {
            let _ = stranger::read(&mut tcp);
            stranger::write(&mut tcp, &[2]);
        }
    });
    a.command(Command::Visit {
        address: format!("127.0.0.1:{port}"),
    });
    a.wait_peer(id);
    switched.recv().unwrap();
    let path = a.file("x", "x");
    let transfer = a.send(id, &[path]);
    assert_eq!(a.wait_end(transfer), Outcome::Failed(Failure::Version));
}

#[test]
fn whoever_else_answers_at_an_address_gets_nothing() {
    let mut a = Device::start("Ann");
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let port = listener.local_addr().unwrap().port();
    let (real, false_one) = (Stranger::new(), Stranger::new());
    let id = real.id;
    let (switch, switched) = std::sync::mpsc::channel();
    let server = std::thread::spawn(move || {
        // First the real one says hello, and from then on another key answers.
        let mut talk = real.answer(&listener).unwrap();
        talk.hello(port);
        talk.hear_until(HELLO).unwrap();
        switch.send(()).unwrap();
        let mut heard = Vec::new();
        for _ in 0..2 {
            if let Some(mut talk) = false_one.answer(&listener) {
                heard.push(talk.hear());
            }
        }
        heard
    });
    a.command(Command::Visit {
        address: format!("127.0.0.1:{port}"),
    });
    a.wait_peer(id);
    switched.recv().unwrap();
    let path = a.file("secret", "x");
    let transfer = a.send(id, &[path]);
    assert_eq!(a.wait_end(transfer), Outcome::Failed(Failure::WrongDevice));
    // Not even a hello was said to it, and it is taken off the pond.
    a.wait_gone(id);
    drop(a);
    assert_eq!(server.join().unwrap(), [None, None]);
}

#[test]
fn a_receiver_cant_claim_what_it_doesnt_have() {
    let claims: [(&str, u8, &[u8]); 7] = [
        ("arrived before anything was sent", END, &[0]),
        (
            "a place beyond the end",
            ACCEPT,
            &[0, 0, 0, 2, 0, 0, 0, 0, 0, 0, 0, 0],
        ),
        (
            "more of a file than there is",
            ACCEPT,
            &[0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 9],
        ),
        ("half an answer", ACCEPT, &[0; 5]),
        ("words of its own", ASKING, &[200, 200]),
        ("that we have met", ASKING, &[]),
        ("files", DATA, b"x"),
    ];
    for (what, kind, body) in claims {
        let mut a = Device::start("Ann");
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let port = listener.local_addr().unwrap().port();
        let someone = Stranger::new();
        let id = someone.id;
        let body = body.to_vec();
        std::thread::spawn(move || {
            loop {
                let Some(mut talk) = someone.answer(&listener) else {
                    return;
                };
                if talk.take_offer(port).is_some() {
                    talk.say(kind, &body);
                    while talk.hear().is_some() {}
                }
            }
        });
        a.command(Command::Visit {
            address: format!("127.0.0.1:{port}"),
        });
        a.wait_peer(id);
        let path = a.file("x", "x");
        let transfer = a.send(id, &[path]);
        let outcome = a.wait_end(transfer);
        assert!(
            matches!(
                outcome,
                Outcome::Failed(Failure::Other(_) | Failure::WrongDevice)
            ),
            "{what}: {outcome:?}"
        );
        a.story(transfer);
    }
}

/// Whoever holds a question open at the real receiver, and poses as it here, knows the words that
/// it needs. It must not get new ones until they fit.
#[test]
fn a_receiver_cant_go_on_until_it_likes_the_words() {
    let mut a = Device::start("Ann");
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let port = listener.local_addr().unwrap().port();
    let someone = Stranger::new();
    let id = someone.id;
    let (guess, guesses) = std::sync::mpsc::channel();
    std::thread::spawn(move || {
        loop {
            if let Some(mut talk) = someone.answer(&listener)
                && talk.take_offer(port).is_some()
            {
                guess.send(talk.pair.unwrap()).unwrap();
            }
        }
    });
    a.command(Command::Visit {
        address: format!("127.0.0.1:{port}"),
    });
    a.wait_peer(id);
    let path = a.file("x", "x");
    let transfer = a.send(id, &[path]);
    assert_eq!(a.wait_end(transfer), Outcome::Failed(Failure::Lost));
    assert_eq!(guesses.try_iter().count(), 4);
    let is_words = |event: &Event| matches!(event, Event::Words { .. });
    assert!(!a.story(transfer).iter().any(is_words));
}

#[test]
fn a_yes_without_an_exchange_of_nonces_gets_no_file() {
    let mut a = Device::start("Ann");
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let port = listener.local_addr().unwrap().port();
    let someone = Stranger::new();
    let id = someone.id;
    std::thread::spawn(move || {
        while let Some(mut talk) = someone.answer(&listener) {
            talk.hello(port);
            if talk.hear_until(OFFERED).is_some() {
                talk.say(ACCEPT, &[0; 12]);
                while talk.hear().is_some() {}
            }
        }
    });
    a.command(Command::Visit {
        address: format!("127.0.0.1:{port}"),
    });
    a.wait_peer(id);
    let path = a.file("x", "x");
    let transfer = a.send(id, &[path]);
    assert_eq!(a.wait_end(transfer), Outcome::Failed(Failure::WrongDevice));
}

#[test]
fn a_receiver_that_hangs_up_on_every_offer_is_given_up() {
    let mut a = Device::tuned(
        "Ann",
        pond_core::Tuning {
            unasked: Duration::from_secs(1),
            ..tuning()
        },
    );
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let port = listener.local_addr().unwrap().port();
    let someone = Stranger::new();
    let id = someone.id;
    std::thread::spawn(move || {
        loop {
            if let Some(mut talk) = someone.answer(&listener) {
                talk.hello(port);
                talk.hear_until(OFFERED);
            }
        }
    });
    a.command(Command::Visit {
        address: format!("127.0.0.1:{port}"),
    });
    a.wait_peer(id);
    let path = a.file("x", "x");
    let transfer = a.send(id, &[path]);
    assert_eq!(a.wait_end(transfer), Outcome::Failed(Failure::Lost));
}

#[test]
fn whoever_vanishes_with_a_question_takes_it_along_in_the_end() {
    let mut b = Device::tuned(
        "Bob",
        pond_core::Tuning {
            unasked: Duration::from_millis(500),
            ..tuning()
        },
    );
    let id = new_id();
    let talk = Stranger::new().offer(b.port, id, &[(FILE, 0, 1, b"x")]);
    b.wait_offer();
    talk.tcp.shutdown(Shutdown::Both).unwrap();
    assert_eq!(b.wait_end(id), Outcome::Failed(Failure::Lost));
}

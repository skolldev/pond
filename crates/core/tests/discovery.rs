//! Finding each other by real multicast, on the loopback interface, where no firewall and no
//! network is in the way.

mod common;

use std::net::TcpListener;
use std::time::{Duration, Instant};

use common::{Device, befriend, meet, stranger, tuning};
use mdns_sd::{IfKind, ServiceDaemon, ServiceInfo};
use pond_core::{Command, Config, Engine, Event, Outcome, PeerId, Tuning};

fn start(name: &str) -> Device {
    let dir = tempfile::tempdir().unwrap();
    std::fs::create_dir(dir.path().join("folder")).unwrap();
    let port = common::free_port();
    let tuning = Tuning {
        loopback: true,
        ..tuning()
    };
    Device::discovering_in(dir, name, port, tuning)
}

#[test]
fn devices_find_each_other_without_being_told_and_notice_goodbyes() {
    let mut a = start("Ann");
    let mut b = start("Bob");
    assert_eq!(a.wait_peer(b.me.id).name, "Bob");
    assert_eq!(b.wait_peer(a.me.id).name, "Ann");
    let mut c = start("Cid");
    for device in [&mut a, &mut b] {
        device.wait_peer(c.me.id);
    }
    c.wait_peer(a.me.id);
    let path = c.file("x", "x");
    let id = c.send(a.me.id, &[path]);
    a.wait_offer();
    a.answer(id, pond_core::Answer::Accept);
    assert!(matches!(c.wait_end(id), Outcome::Arrived { .. }));

    let gone = b.me.id;
    let started = Instant::now();
    let dir = b.leave();
    a.wait_gone(gone);
    c.wait_gone(gone);
    assert!(
        started.elapsed() < Duration::from_secs(2),
        "{:?}",
        started.elapsed()
    );
    // Back on another port, as after a restart while the old one was still closing.
    let port = common::free_port();
    let b = Device::discovering_in(
        dir,
        "Bob",
        port,
        Tuning {
            loopback: true,
            ..tuning()
        },
    );
    a.wait_peer(b.me.id);
    let path = a.file("y", "y");
    let id = a.send(b.me.id, &[path]);
    let mut b = b;
    b.wait_offer();
    b.answer(id, pond_core::Answer::Accept);
    assert!(matches!(a.wait_end(id), Outcome::Arrived { .. }));
}

fn announcer() -> ServiceDaemon {
    let daemon = ServiceDaemon::new().unwrap();
    daemon.disable_interface(IfKind::All).unwrap();
    daemon.enable_interface(IfKind::LoopbackV4).unwrap();
    daemon
}

/// Says that a device is at `port` on this computer, which anybody can say.
fn announce(daemon: &ServiceDaemon, id: PeerId, version: &str, name: &str, port: u16) {
    let hex: String = id.0.iter().map(|byte| format!("{byte:02x}")).collect();
    let about = [("v", version), ("id", hex.as_str()), ("name", name)];
    let service = ServiceInfo::new(
        "_pond._tcp.local.",
        &hex[..16],
        &format!("{}.local.", &hex[..16]),
        "127.0.0.1",
        port,
        &about[..],
    );
    let mut service = service.unwrap();
    service.set_requires_probe(false);
    daemon.register(service).unwrap();
}

#[test]
fn a_forged_record_shows_nobody_and_a_pond_of_another_version_only_as_a_stranger() {
    let mut b = start("Bob");
    let mut a = Device::start("Ann");
    meet(&mut a, &mut b);
    befriend(&mut a, &mut b);
    let friend = a.me.id;
    a.leave();
    b.wait_gone(friend);
    // Somebody says that she is here, with another version. Nobody answers there.
    let daemon = announcer();
    announce(&daemon, friend, "2", "Mallory", common::free_port());
    // A Pond of another version, which answers as `docs/protocol.md` says.
    let newer = TcpListener::bind("127.0.0.1:0").unwrap();
    let port = newer.local_addr().unwrap().port();
    let (stop, stopped) = std::sync::mpsc::channel::<()>();
    std::thread::spawn(move || {
        for mut tcp in newer.incoming().flatten() {
            if stopped.try_recv() != Err(std::sync::mpsc::TryRecvError::Empty) {
                return;
            }
            let _ = stranger::read(&mut tcp);
            stranger::write(&mut tcp, &[2]);
        }
    });
    let someone = PeerId([7; 32]);
    let before = b.seen().len();
    announce(&daemon, someone, "2", "Newer", port);
    let peer = b.wait_peer(someone);
    assert_eq!(
        (peer.name.as_str(), peer.known, peer.always_accept),
        ("Newer", false, false)
    );
    // It stays while it answers, and no longer.
    std::thread::sleep(Duration::from_millis(3500));
    let is_about = |event: &Event, id| match event {
        Event::Peer(peer) => peer.id == id,
        Event::Gone(gone) => *gone == id,
        _ => false,
    };
    let since = &b.seen()[before..];
    assert!(!since.iter().any(|event| is_about(event, friend)));
    let told = since.iter().filter(|event| is_about(event, someone));
    assert_eq!(told.count(), 1);
    drop(stop);
    b.wait_gone(someone);
    let _ = daemon.shutdown();
}

#[test]
fn an_address_that_leads_nowhere_doesnt_hold_up_the_next() {
    let mut a = start("Ann");
    // Bob is found by what the test announces for him: first a place where nobody ever answers.
    let b = Device::start("Bob");
    let nowhere = TcpListener::bind("127.0.0.1:0").unwrap();
    let daemon = announcer();
    let announce = |port| announce(&daemon, b.me.id, "1", "Bob", port);
    announce(nowhere.local_addr().unwrap().port());
    // Ann calls there, and waits for an answer.
    let _call = nowhere.accept().unwrap();
    let started = Instant::now();
    announce(b.port);
    a.wait_peer(b.me.id);
    // Seen red: waiting for the greeting under way, which takes some seconds to give up.
    let took = started.elapsed();
    assert!(took < Duration::from_millis(1500), "{took:?}");
    let _ = daemon.shutdown();
}

#[test]
fn one_home_takes_one_engine() {
    let a = start("Ann");
    let second = Engine::start(Config {
        home: a.dir.path().join("home"),
        folder: a.folder(),
        name: None,
        port: Some(0),
        discovery: false,
    });
    assert!(second.is_err());
    a.command(Command::Leave);
    while let Ok(event) = a.link.events.recv_blocking() {
        assert!(!matches!(event, Event::Trouble(_)), "{event:?}");
    }
}

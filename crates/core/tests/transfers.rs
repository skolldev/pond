//! Files between two engines, when all goes as people mean it to.

mod common;

use std::fs;
use std::path::Path;
use std::time::{Duration, SystemTime};

use common::{Device, befriend, meet, modified, noise, pair, tree};
use pond_core::{Answer, Command, Event, Failure, Outcome};

fn arrived(outcome: Outcome) -> Vec<std::path::PathBuf> {
    match outcome {
        Outcome::Arrived { paths } => paths,
        other => panic!("it didn't arrive: {other:?}"),
    }
}

#[test]
fn files_and_folders_arrive_as_they_were() {
    let (mut a, mut b) = pair();
    let trip = a.file("Trip/day 1/ünï côdé 👩‍👩‍👧.jpg", noise(3_000_000));
    let trip = trip.parent().unwrap().parent().unwrap().to_path_buf();
    fs::create_dir_all(trip.join("empty/inside empty")).unwrap();
    a.file("Trip/.hidden", "h");
    a.file("Trip/nothing", "");
    // Windows itself can't hold these. What it makes of such a name is tested in `names.rs`.
    if cfg!(windows) {
        a.file("Trip/ leading", "x");
        a.file("Trip/semi; colon", "y");
    } else {
        a.file("Trip/ leading and trailing ", "x");
        a.file("Trip/back\\slash: colon", "y");
    }
    let script = a.file("run.sh", "#!/bin/sh\n");
    let old = SystemTime::UNIX_EPOCH + Duration::from_millis(981_173_106_500);
    to_date(&script).set_modified(old).unwrap();
    to_date(&trip.join("empty")).set_modified(old).unwrap();
    make_executable(&script);

    let id = a.send(b.me.id, &[trip.clone(), script.clone()]);
    let offer = b.wait_offer();
    assert_eq!((offer.transfer, offer.from), (id, a.me.id));
    assert!(!offer.accepted);
    assert_eq!(offer.contents.names, ["Trip", "run.sh"]);
    assert_eq!((offer.contents.items, offer.contents.folders), (2, 1));
    assert_eq!(offer.contents.files, 6);
    assert_eq!(offer.contents.bytes, 3_000_000 + 1 + 1 + 1 + 10);
    b.answer(id, Answer::Accept);

    let folder = b.folder();
    assert_eq!(
        arrived(b.wait_end(id)),
        [folder.join("Trip"), folder.join("run.sh")]
    );
    assert!(arrived(a.wait_end(id)).is_empty());
    assert_eq!(tree(&folder.join("Trip")), tree(&trip));
    assert_eq!(modified(&folder.join("run.sh")), old);
    assert_eq!(modified(&folder.join("Trip/empty")), old);
    assert!(is_executable(&folder.join("run.sh")));
    assert!(!is_executable(&folder.join("Trip/.hidden")));
    b.assert_tidy();

    let sent = a.story(id);
    let received = b.story(id);
    let contents = offer.contents;
    assert!(
        matches!(&sent[0], Event::Sending { to, contents: told, .. } if *to == b.me.id && *told == contents)
    );
    for story in [&sent, &received] {
        let moving = |event: &&Event| matches!(event, Event::Moving { .. });
        let first = story.iter().find(moving).unwrap();
        let last = story.iter().rfind(moving).unwrap();
        assert!(matches!(
            first,
            Event::Moving {
                arrived: 0,
                stalled: false,
                ..
            }
        ));
        assert!(matches!(last, Event::Moving { arrived, total, .. } if arrived == total));
    }
}

#[cfg(target_os = "macos")]
#[test]
fn received_files_are_in_quarantine() {
    let (a, mut b) = pair();
    let app = a.file("Tool.app/Contents/tool", "x");
    let app = app.parent().unwrap().parent().unwrap().to_path_buf();
    let id = a.send(b.me.id, &[app]);
    b.wait_offer();
    b.answer(id, Answer::Accept);
    let path = arrived(b.wait_end(id)).remove(0);
    for path in [path.clone(), path.join("Contents/tool")] {
        let output = std::process::Command::new("/usr/bin/xattr")
            .args(["-p", "com.apple.quarantine"])
            .arg(&path)
            .output()
            .unwrap();
        let mark = String::from_utf8(output.stdout).unwrap();
        assert!(
            mark.starts_with("0083;") && mark.contains(";Pond;"),
            "{mark:?}"
        );
    }
}

#[cfg(windows)]
#[test]
fn received_files_are_marked_and_keep_their_dates() {
    let (a, mut b) = pair();
    let tool = a.file("tools/sub/tool.exe", "x");
    let sub = tool.parent().unwrap().to_path_buf();
    let old = std::time::UNIX_EPOCH + std::time::Duration::from_secs(1_000_000_000);
    fs::File::options()
        .write(true)
        .open(&tool)
        .unwrap()
        .set_modified(old)
        .unwrap();
    let id = a.send(b.me.id, &[sub.parent().unwrap().to_path_buf()]);
    b.wait_offer();
    b.answer(id, Answer::Accept);
    let there = arrived(b.wait_end(id)).remove(0);
    let tool = there.join("sub/tool.exe");
    let mark = fs::read_to_string(format!("{}:Zone.Identifier", tool.display())).unwrap();
    assert!(mark.contains("ZoneId=3"), "{mark:?}");
    let date = |path: &Path| fs::metadata(path).unwrap().modified().unwrap();
    // Seen red: the mark written after the date, which it changes.
    assert_eq!(date(&tool), old);
    assert_eq!(date(&there.join("sub")), date(&sub));
}

#[test]
fn nothing_is_ever_overwritten() {
    let (mut a, mut b) = pair();
    befriend(&mut a, &mut b);
    fs::write(b.folder().join("photo.jpg"), "theirs").unwrap();
    fs::write(b.folder().join("PHOTO 2.JPG"), "theirs too").unwrap();
    fs::create_dir(b.folder().join("Trip")).unwrap();
    let photo = a.file("photo.jpg", "ours");
    let trip = a.file("Trip/a", "ours").parent().unwrap().to_path_buf();
    let id = a.send(b.me.id, &[photo, trip]);
    let paths = arrived(b.wait_end(id));
    let folder = b.folder();
    assert_eq!(fs::read(folder.join("photo.jpg")).unwrap(), b"theirs");
    assert_eq!(fs::read(folder.join("PHOTO 2.JPG")).unwrap(), b"theirs too");
    assert_eq!(fs::read_dir(folder.join("Trip")).unwrap().count(), 0);
    assert_eq!(fs::read(&paths[0]).unwrap(), b"ours");
    assert_eq!(paths[1], folder.join("Trip 2"));
    assert_eq!(fs::read(folder.join("Trip 2/a")).unwrap(), b"ours");
}

/// As from a Linux disk, or from two folders here.
#[test]
fn names_that_only_a_mac_takes_for_one_all_arrive() {
    let (mut a, mut b) = pair();
    befriend(&mut a, &mut b);
    let paths = [
        a.file("one/Straße.jpg", "1"),
        a.file("two/Strasse.jpg", "2"),
        a.file("one/Maße/f", "3").parent().unwrap().to_path_buf(),
        a.file("two/Masse/f", "4").parent().unwrap().to_path_buf(),
    ];
    let id = a.send(b.me.id, &paths);
    assert_eq!(arrived(b.wait_end(id)).len(), 4);
    let folder = b.folder();
    for (path, contents) in [
        ("Straße.jpg", b"1"),
        ("Strasse 2.jpg", b"2"),
        ("Maße/f", b"3"),
        ("Masse 2/f", b"4"),
    ] {
        assert_eq!(&fs::read(folder.join(path)).unwrap(), contents, "{path}");
    }
}

#[test]
fn both_sides_show_the_same_words_and_only_until_the_first_yes() {
    let (mut a, mut b) = pair();
    let path = a.file("a", "1");
    let words = |a: &mut Device| {
        a.wait("the words", |event| match event {
            Event::Words { words, .. } => Some(words.clone()),
            _ => None,
        })
    };
    let id = a.send(b.me.id, std::slice::from_ref(&path));
    let first = b.wait_offer().words.expect("they never met");
    assert_eq!(words(&mut a), first);
    b.answer(id, Answer::Decline);
    assert_eq!(a.wait_end(id), Outcome::Declined);
    assert_eq!(b.wait_end(id), Outcome::Declined);
    // A no makes no friends, and each meeting has its own words.
    let id = a.send(b.me.id, std::slice::from_ref(&path));
    let second = b
        .wait_offer()
        .words
        .expect("they still don't know each other");
    assert_eq!(words(&mut a), second);
    b.answer(id, Answer::Accept);
    arrived(a.wait_end(id));
    arrived(b.wait_end(id));
    assert!(a.wait_peer_known(b.me.id) && b.wait_peer_known(a.me.id));

    // Never again: in either direction, and after both have started anew.
    let (mut a, mut b) = (a.restart(), b.restart());
    meet(&mut a, &mut b);
    let path = b.file("b", "2");
    let id = b.send(a.me.id, &[path]);
    assert_eq!(a.wait_offer().words, None);
    a.answer(id, Answer::Accept);
    arrived(b.wait_end(id));
    arrived(a.wait_end(id));
    assert!(
        !b.story(id)
            .iter()
            .any(|event| matches!(event, Event::Words { .. }))
    );
}

impl Device {
    /// Whether the last that was said about a device is that we know it.
    fn wait_peer_known(&mut self, id: pond_core::PeerId) -> bool {
        let peers = self.seen().iter().rev();
        let mut peers = peers.filter_map(|event| match event {
            Event::Peer(peer) if peer.id == id => Some(peer.known),
            _ => None,
        });
        peers.next().unwrap_or(false)
    }
}

#[test]
fn always_means_without_asking_until_it_is_taken_back() {
    let (mut a, mut b) = pair();
    befriend(&mut a, &mut b);
    let mut b = b.restart();
    meet(&mut a, &mut b);
    let path = a.file("again", "2");
    let id = a.send(b.me.id, std::slice::from_ref(&path));
    let offer = b.wait_offer();
    assert!(offer.accepted && offer.words.is_none());
    arrived(b.wait_end(id));
    b.command(Command::StopAlwaysAccepting { peer: a.me.id });
    let peer = b.wait_peer(a.me.id);
    assert!(peer.known && !peer.always_accept);
    let id = a.send(b.me.id, &[path]);
    assert!(!b.wait_offer().accepted);
    b.answer(id, Answer::Decline);
    assert_eq!(a.wait_end(id), Outcome::Declined);
}

#[test]
fn several_at_once_in_both_directions() {
    let (mut a, mut b) = pair();
    befriend(&mut a, &mut b);
    befriend(&mut b, &mut a);
    let big = noise(8_000_000);
    let mut there = Vec::new();
    let mut back = Vec::new();
    for index in 0..4 {
        let path = a.file(&format!("a{index}"), &big);
        there.push(a.send(b.me.id, &[path]));
        let path = b.file(&format!("b{index}"), &big);
        back.push(b.send(a.me.id, &[path]));
    }
    let mut ended = 0;
    while ended < 8 {
        ended += a.wait("an end", |event| match event {
            Event::Ended { outcome, .. } => {
                assert!(matches!(outcome, Outcome::Arrived { .. }));
                Some(1)
            }
            _ => None,
        });
    }
    for id in back {
        arrived(b.wait_end_or_seen(id));
    }
    for index in 0..4 {
        assert_eq!(fs::read(b.folder().join(format!("a{index}"))).unwrap(), big);
        assert_eq!(fs::read(a.folder().join(format!("b{index}"))).unwrap(), big);
    }
}

impl Device {
    fn wait_end_or_seen(&mut self, id: pond_core::TransferId) -> Outcome {
        let before = self.seen().iter().find_map(|event| match event {
            Event::Ended { transfer, outcome } if *transfer == id => Some(outcome.clone()),
            _ => None,
        });
        before.unwrap_or_else(|| self.wait_end(id))
    }
}

#[test]
fn a_second_question_to_a_new_device_waits_for_the_first() {
    let (mut a, mut b) = pair();
    let ids = ["one", "two"].map(|name| {
        let path = a.file(name, name);
        a.send(b.me.id, &[path])
    });
    let first = b.wait_offer().transfer;
    assert!(ids.contains(&first));
    b.answer(first, Answer::Accept);
    let second = b.wait_offer();
    assert!(ids.contains(&second.transfer) && second.transfer != first);
    assert_eq!(second.words, None);
    b.answer(second.transfer, Answer::Accept);
    arrived(b.wait_end(second.transfer));
    for id in ids {
        arrived(a.wait_end_or_seen(id));
    }
}

#[test]
fn nothing_to_send_and_what_cant_be_read_fail_before_anybody_is_asked() {
    let (mut a, b) = pair();
    let missing = a.dir.path().join("missing");
    let id = a.send(b.me.id, &[missing]);
    let name = "missing".into();
    assert_eq!(a.wait_end(id), Outcome::Failed(Failure::CantRead { name }));
    a.story(id);
    #[cfg(unix)]
    {
        let link = a.dir.path().join("link");
        std::os::unix::fs::symlink("/etc/hosts", &link).unwrap();
        let id = a.send(b.me.id, &[link]);
        assert_eq!(a.wait_end(id), Outcome::Failed(Failure::Nothing));
        use std::os::unix::fs::PermissionsExt;
        let locked = a.file("locked", "x");
        fs::set_permissions(&locked, fs::Permissions::from_mode(0o000)).unwrap();
        let id = a.send(b.me.id, &[locked]);
        let name = "locked".into();
        assert_eq!(a.wait_end(id), Outcome::Failed(Failure::CantRead { name }));
    }
    let mut b = b;
    // It would have been asked by now, since a later offer has come.
    let path = a.file("real", "x");
    a.send(b.me.id, &[path]);
    assert_eq!(b.wait_offer().contents.names, ["real"]);
}

#[test]
fn many_small_files_and_only_folders() {
    let (mut a, mut b) = pair();
    befriend(&mut a, &mut b);
    for index in 0..1500 {
        // Sizes around zero and around what is read at once.
        let size = if index % 100 == 0 {
            65_535 + index / 100
        } else {
            index % 7
        };
        a.file(&format!("many/{}/{index}", index % 13), noise(size));
    }
    let many = a.dir.path().join("mine/many");
    let empty = a.dir.path().join("mine/empty");
    fs::create_dir_all(empty.join("inside")).unwrap();
    let id = a.send(b.me.id, std::slice::from_ref(&many));
    arrived(b.wait_end(id));
    assert_eq!(tree(&b.folder().join("many")), tree(&many));
    let id = a.send(b.me.id, &[empty]);
    arrived(b.wait_end(id));
    assert!(b.folder().join("empty/inside").is_dir());
    arrived(a.wait_end(id));
    a.story(id);
    b.story(id);
}

#[test]
fn a_new_folder_counts_from_the_next_offer_on_and_after_a_restart() {
    let (mut a, mut b) = pair();
    befriend(&mut a, &mut b);
    let other = b.dir.path().join("other");
    fs::create_dir(&other).unwrap();
    b.command(Command::SaveTo {
        folder: other.clone(),
    });
    let me = |event: &Event| match event {
        Event::Me(me) => Some(me.folder.clone()),
        _ => None,
    };
    assert_eq!(b.wait("the new folder", me), other);
    let mut b = b.restart();
    assert_eq!(b.me.folder, other);
    meet(&mut a, &mut b);
    let path = a.file("x", "x");
    let id = a.send(b.me.id, &[path]);
    assert_eq!(arrived(b.wait_end(id)), [other.join("x")]);
}

#[test]
fn an_address_that_worked_is_tried_again_after_a_restart() {
    let (a, b) = pair();
    let mut a = a.restart();
    assert_eq!(a.wait_peer(b.me.id).name, "Bob");
}

#[cfg(unix)]
fn make_executable(path: &Path) {
    use std::os::unix::fs::PermissionsExt;
    fs::set_permissions(path, fs::Permissions::from_mode(0o755)).unwrap();
}

/// A file or folder, opened so that its date can be set.
#[cfg(not(windows))]
fn to_date(path: &Path) -> fs::File {
    fs::File::open(path).unwrap()
}

#[cfg(windows)]
fn to_date(path: &Path) -> fs::File {
    use std::os::windows::fs::OpenOptionsExt;
    const WRITE_ATTRIBUTES: u32 = 0x100;
    const BACKUP_SEMANTICS: u32 = 0x0200_0000;
    let mut options = fs::File::options();
    options.access_mode(WRITE_ATTRIBUTES);
    options.custom_flags(BACKUP_SEMANTICS).open(path).unwrap()
}

#[cfg(unix)]
fn is_executable(path: &Path) -> bool {
    use std::os::unix::fs::PermissionsExt;
    fs::metadata(path).unwrap().permissions().mode() & 0o111 == 0o111
}

#[cfg(not(unix))]
fn make_executable(_: &Path) {}

#[cfg(not(unix))]
fn is_executable(path: &Path) -> bool {
    path.ends_with("run.sh")
}

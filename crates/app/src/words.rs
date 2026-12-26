//! What Pond says. Plain and short, about people and files.

use std::io;
use std::path::Path;
use std::time::Duration;

use pond_core::api::{Contents, Direction, Failure, Outcome, Trouble};

/// A size as Finder shows it: `48 MB`.
pub fn size(bytes: u64) -> String {
    let (value, unit) = in_unit(bytes, bytes);
    format!("{value} {unit}")
}

/// `48 of 112 MB`: both in the unit of the whole, so that the line keeps its shape.
pub fn progress(arrived: u64, total: u64) -> String {
    let (whole, unit) = in_unit(total, total);
    let (part, _) = in_unit(arrived.min(total), total);
    format!("{part} of {whole} {unit}")
}

fn in_unit(bytes: u64, whole: u64) -> (String, &'static str) {
    const UNITS: [(&str, f64); 4] = [("KB", 1e3), ("MB", 1e6), ("GB", 1e9), ("TB", 1e12)];
    if whole < 1000 {
        return (bytes.to_string(), if whole == 1 { "byte" } else { "bytes" });
    }
    // 999.6 KB would round to "1000 KB".
    let (unit, size) = UNITS
        .into_iter()
        .rev()
        .find(|(_, size)| whole as f64 >= size * 0.9995)
        .unwrap_or(UNITS[0]);
    let value = bytes as f64 / size;
    // One decimal where it tells something, and the same for the part as for the whole.
    let value = if whole as f64 / size < 9.95 && unit != "KB" {
        format!("{value:.1}")
    } else {
        format!("{value:.0}")
    };
    (value, unit)
}

/// `6 seconds left`. Rougher the further away it is, so that it doesn't flicker. On a small pad there
/// is only room for a `brief` one, `6 s left`.
pub fn left(left: Duration, brief: bool) -> String {
    let seconds = left.as_secs_f64().ceil() as u64;
    let of = |n: u64, unit: &str, short: &str| match (brief, n) {
        (true, _) => format!("{n} {short} left"),
        (false, 1) => format!("1 {unit} left"),
        (false, _) => format!("{n} {unit}s left"),
    };
    match seconds {
        0..=1 => of(1, "second", "s"),
        2..=10 => of(seconds, "second", "s"),
        11..=55 => of(seconds.div_ceil(5) * 5, "second", "s"),
        56..=3569 => of(
            ((seconds as f64 / 60.).round() as u64).max(1),
            "minute",
            "min",
        ),
        _ => of((seconds as f64 / 3600.).round() as u64, "hour", "h"),
    }
}

/// Who somebody is in a sentence: "Mira" for "Mira’s MacBook Air", and any other name as it is.
pub fn person(name: &str) -> &str {
    for mark in ["’s ", "'s "] {
        if let Some((who, device)) = name.split_once(mark)
            && !who.trim().is_empty()
            && !device.trim().is_empty()
        {
            return who.trim();
        }
    }
    name
}

/// What is sent, for a sentence: `12 photos`, `harbour.mov`, `the folder Iceland`.
pub fn what(contents: &Contents) -> String {
    if contents.items <= 1 {
        let name = contents.names.first().map_or("a file", String::as_str);
        let name = shorten(name, 34);
        return if contents.folders > 0 {
            format!("the folder {name}")
        } else {
            name
        };
    }
    // Only what is known is claimed: the first few names say nothing of the rest.
    let all_known = contents.names.len() == contents.items && contents.folders == 0;
    let every = |kinds: &[&str]| {
        all_known
            && contents
                .names
                .iter()
                .all(|name| kinds.contains(&extension(name).as_str()))
    };
    let kind = if every(&[
        "jpg", "jpeg", "png", "heic", "heif", "raw", "dng", "webp", "tiff",
    ]) {
        "photos"
    } else if every(&["mov", "mp4", "m4v", "mkv", "avi", "webm"]) {
        "videos"
    } else if every(&["mp3", "m4a", "wav", "flac", "aac", "aiff"]) {
        "songs"
    } else if contents.folders == contents.items {
        "folders"
    } else if contents.folders > 0 {
        "items"
    } else {
        "files"
    };
    format!("{} {kind}", count(contents.items))
}

/// The line under it: `48 MB`, and how many files if folders hide that.
pub fn how_much(contents: &Contents) -> String {
    let size = size(contents.bytes);
    match (contents.folders, contents.files) {
        (0, _) => size,
        (_, 1) => format!("1 file, {size}"),
        (_, files) => format!("{} files, {size}", count(files)),
    }
}

/// `1,284`.
pub fn count(n: usize) -> String {
    let digits = n.to_string();
    let mut out = String::new();
    for (at, digit) in digits.chars().enumerate() {
        if at > 0 && (digits.len() - at).is_multiple_of(3) {
            out.push(',');
        }
        out.push(digit);
    }
    out
}

/// What is written on a sheet: the kind of the file, short, or nothing.
pub fn extension(name: &str) -> String {
    Path::new(name)
        .extension()
        .and_then(|extension| extension.to_str())
        .filter(|extension| extension.chars().count() <= 5)
        .map(str::to_lowercase)
        .unwrap_or_default()
}

/// `name` in at most `most` characters, without its middle, because the end tells what it is: the
/// kind of the file, and a little before it.
pub fn shorten(name: &str, most: usize) -> String {
    let letters: Vec<char> = name.chars().collect();
    if letters.len() <= most {
        return name.to_owned();
    }
    let kind = extension(name).chars().count();
    let tail = (kind + 1 + most / 10).min(most / 2);
    let head = most.saturating_sub(tail + 1);
    let start: String = letters[..head].iter().collect();
    let end: String = letters[letters.len() - tail..].iter().collect();
    format!("{}…{}", start.trim_end(), end.trim_start())
}

/// The same in the two or three words that a pad has room for, while its sheet still drifts home.
pub fn ended_briefly(outcome: &Outcome, direction: Direction) -> Option<&'static str> {
    let sending = direction == Direction::Sending;
    Some(match outcome {
        Outcome::Arrived { .. } | Outcome::Cancelled { by_us: true } => return None,
        Outcome::Cancelled { by_us: false } => "Stopped it",
        Outcome::Failed(Failure::Lost) => "Went away",
        // Whatever else keeps us from receiving is not theirs to wear.
        _ if !sending => return None,
        Outcome::Declined => "Said no",
        Outcome::Failed(Failure::NoRoom { .. }) => "Not enough room",
        Outcome::Failed(_) => "Didn’t work",
    })
}

/// What a transfer that didn't make it says: what happened, and what to do about it.
pub fn ended(outcome: &Outcome, direction: Direction, name: &str) -> Option<(String, String)> {
    let who = person(name);
    let sending = direction == Direction::Sending;
    let failure = match outcome {
        Outcome::Arrived { .. } | Outcome::Cancelled { by_us: true } => return None,
        // The one who said no knows.
        Outcome::Declined if !sending => return None,
        Outcome::Declined => return Some((format!("{who} said no"), "Nothing was sent.".into())),
        Outcome::Cancelled { by_us: false } => {
            return Some((format!("{who} stopped it"), "Nothing was kept.".into()));
        }
        Outcome::Failed(failure) => failure,
    };
    Some(match failure {
        Failure::Lost if sending => (
            format!("{who} went away before it was finished"),
            "Send it again when they are back.".into(),
        ),
        Failure::Lost => (
            format!("{who} went away before it was finished"),
            "Nothing was kept. Ask them to send it again.".into(),
        ),
        Failure::NoRoom { needed, .. } => (
            if sending {
                format!("Not enough room on {name}")
            } else {
                "Not enough room on this computer".into()
            },
            format!("It needs {}.", size(*needed)),
        ),
        Failure::CantRead { name: file } if sending => (
            format!("{} can’t be read", shorten(file, 34)),
            // Windows lets a program keep a file to itself, and that is the most likely reason.
            if cfg!(windows) {
                "Check that it is still there, and close whatever has it open.".into()
            } else {
                "Check that it is still there and that you may open it.".into()
            },
        ),
        Failure::CantRead { .. } => (
            format!("{who} couldn’t read a file"),
            "Nothing was kept. Ask them to send it again.".into(),
        ),
        Failure::CantWrite if sending => (
            format!("{who} couldn’t save it"),
            "Ask them to choose another folder in Pond.".into(),
        ),
        Failure::CantWrite => (
            "It couldn’t be saved".into(),
            "Choose another folder for received files.".into(),
        ),
        Failure::Changed { name: file } => (
            format!("{} changed on the way", shorten(file, 34)),
            if sending {
                "Send it again once nothing is writing to it.".into()
            } else {
                "Nothing was kept. Ask them to send it again.".into()
            },
        ),
        Failure::Nothing => (
            "There was nothing to send".into(),
            "Links to other places aren’t followed.".into(),
        ),
        Failure::WrongDevice => (
            format!("That wasn’t {who}"),
            "Another device answered in their place, so nothing was sent.".into(),
        ),
        Failure::Version => (
            format!("{who} has another version of Pond"),
            "Both need the same one.".into(),
        ),
        Failure::Other(_) => (
            "Something went wrong".into(),
            if sending {
                "Nothing was delivered. Try it again.".into()
            } else {
                "Nothing was kept. Ask them to send it again.".into()
            },
        ),
    })
}

/// What keeps the others away, and what to do about it. `None` when nothing does.
pub fn trouble(trouble: &Trouble) -> Option<(&'static str, &'static str)> {
    let on_a_mac = cfg!(target_os = "macos");
    Some(match trouble {
        Trouble::Fine => return None,
        Trouble::Offline => (
            "This computer isn’t on a network",
            "Join Wi-Fi or plug in a cable, and others will appear.",
        ),
        Trouble::CantLook if on_a_mac => (
            "Pond isn’t allowed to look for others",
            "Allow Pond under Privacy & Security, Local\u{a0}Network.",
        ),
        Trouble::CantLook => (
            "Pond can’t look for others",
            "Something on this computer keeps it from asking the network.",
        ),
        Trouble::Walled if on_a_mac => (
            "Others can’t reach this computer",
            "Its firewall is in the way. Allow Pond under Network,\u{a0}Firewall.",
        ),
        Trouble::Walled if cfg!(windows) => (
            "Others can’t reach this computer",
            "Windows Firewall is in the way. Choose Allow an app through firewall, and tick\u{a0}Pond.",
        ),
        Trouble::Walled => (
            "Others can’t reach this computer",
            "Its firewall is in the way. Let Pond through in the firewall’s settings.",
        ),
    })
}

/// What the button is called that opens the page of [`remedy`].
pub const REMEDY: &str = if cfg!(windows) {
    "Open Windows Security"
} else {
    "Open System Settings"
};

/// Where files are copied from.
pub const FILES: &str = if cfg!(target_os = "macos") {
    "Finder"
} else if cfg!(windows) {
    "File Explorer"
} else {
    "your files"
};

/// The page of the system's settings where that is done, if there is one.
pub fn remedy(trouble: &Trouble) -> Option<&'static str> {
    if cfg!(windows) {
        return (*trouble == Trouble::Walled).then_some("windowsdefender://network/");
    }
    if !cfg!(target_os = "macos") {
        return None;
    }
    match trouble {
        Trouble::CantLook => {
            Some("x-apple.systempreferences:com.apple.preference.security?Privacy_LocalNetwork")
        }
        Trouble::Walled => {
            Some("x-apple.systempreferences:com.apple.Network-Settings.extension?Firewall")
        }
        Trouble::Offline | Trouble::Fine => None,
    }
}

/// Why Pond couldn't start, and what to do about it. `home` is where it keeps its things.
pub fn no_start(error: &io::Error, home: &Path) -> String {
    use io::ErrorKind as Kind;
    match error.kind() {
        Kind::AddrInUse => "It is open already. Use that window, or quit it first.".into(),
        Kind::PermissionDenied | Kind::ReadOnlyFilesystem => format!(
            "It may not write to its own folder, {}. Allow that, and open Pond again.",
            home.display()
        ),
        Kind::StorageFull => "The disk is full. Make some room, and open Pond again.".into(),
        Kind::NotADirectory | Kind::AlreadyExists => format!(
            "There is a file where its own folder should be, {}. Move it away, and open Pond again.",
            home.display()
        ),
        _ => format!("Open it again. If that doesn’t help, this is why: {error}."),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn contents(names: &[&str], items: usize, folders: usize, files: usize) -> Contents {
        Contents {
            names: names.iter().map(|name| (*name).to_owned()).collect(),
            items,
            files,
            folders,
            bytes: 48_000_000,
        }
    }

    #[test]
    fn sizes_read_as_finder_shows_them() {
        for (bytes, text) in [
            (0, "0 bytes"),
            (1, "1 byte"),
            (999, "999 bytes"),
            (1000, "1 KB"),
            (999_600, "1.0 MB"),
            (4_200_000_000, "4.2 GB"),
            (48_300_000, "48 MB"),
            (999_700_000, "1.0 GB"),
            (2_000_000_000_000, "2.0 TB"),
        ] {
            assert_eq!(size(bytes), text);
        }
    }

    #[test]
    fn progress_keeps_the_unit_of_the_whole() {
        assert_eq!(progress(48_000_000, 112_000_000), "48 of 112 MB");
        assert_eq!(progress(300_000_000, 4_200_000_000), "0.3 of 4.2 GB");
        assert_eq!(progress(0, 700), "0 of 700 bytes");
        // More than the whole can't have arrived.
        assert_eq!(progress(9, 7), "7 of 7 bytes");
    }

    #[test]
    fn the_time_left_gets_rougher_with_distance() {
        for (seconds, text) in [
            (0, "1 second left"),
            (6, "6 seconds left"),
            (13, "15 seconds left"),
            (56, "1 minute left"),
            (200, "3 minutes left"),
            (7300, "2 hours left"),
        ] {
            assert_eq!(left(Duration::from_secs(seconds), false), text);
        }
        assert_eq!(left(Duration::from_secs(28), true), "30 s left");
    }

    #[test]
    fn people_are_called_by_their_name() {
        assert_eq!(person("Mira’s MacBook Air"), "Mira");
        assert_eq!(person("Jonas's ThinkPad"), "Jonas");
        assert_eq!(person("studio"), "studio");
        assert_eq!(person("’s thing"), "’s thing");
    }

    #[test]
    fn what_is_sent_claims_only_what_is_known() {
        let photos = ["a.jpg", "b.HEIC", "c.png"];
        assert_eq!(what(&contents(&photos, 3, 0, 3)), "3 photos");
        // Seen red: judging twelve by the three that are named.
        assert_eq!(what(&contents(&photos, 12, 0, 12)), "12 files");
        assert_eq!(what(&contents(&["a.jpg", "b.pdf"], 2, 0, 2)), "2 files");
        assert_eq!(what(&contents(&["harbour.mov"], 1, 0, 1)), "harbour.mov");
        let folder = contents(&["Iceland"], 1, 1, 4217);
        assert_eq!(what(&folder), "the folder Iceland");
        assert_eq!(how_much(&folder), "4,217 files, 48 MB");
        assert_eq!(what(&contents(&["a", "b.txt"], 2, 1, 9)), "2 items");
    }

    #[test]
    fn a_long_name_keeps_its_end() {
        let short = shorten("Quarterly report, final version 3 (reviewed).pdf", 24);
        assert_eq!(short.chars().count(), 24);
        assert!(short.starts_with("Quarterly") && short.ends_with(").pdf"));
        assert_eq!(shorten("ä.txt", 24), "ä.txt");
        assert_eq!(extension("Archive.TAR"), "tar");
        assert_eq!(extension("My.long extension"), "");
    }

    #[test]
    fn a_start_that_fails_is_told_in_plain_words() {
        let home = tempfile::tempdir().unwrap();
        let place = home.path().join("home");
        let start = |home: &Path| {
            let config = pond_core::Config {
                home: home.into(),
                folder: home.into(),
                name: None,
                port: Some(0),
                discovery: false,
            };
            pond_core::Engine::start(config)
        };
        let _first = start(&place).unwrap();
        let told = |home: &Path| no_start(&start(home).err().unwrap(), home);
        assert!(told(&place).starts_with("It is open already."));
        let file = home.path().join("file");
        std::fs::write(&file, "").unwrap();
        for place in [&file, &file.join("under")] {
            assert!(
                told(place).starts_with("There is a file where"),
                "{}",
                told(place)
            );
        }
    }

    #[test]
    fn a_failure_says_what_happened_and_what_to_do() {
        let no_room = Outcome::Failed(Failure::NoRoom {
            needed: 4_200_000_000,
            free: 1,
        });
        assert_eq!(
            ended(&no_room, Direction::Sending, "Mira’s Mac"),
            Some((
                "Not enough room on Mira’s Mac".into(),
                "It needs 4.2 GB.".into()
            ))
        );
        assert_eq!(
            ended(&Outcome::Declined, Direction::Receiving, "Mira"),
            None
        );
        assert!(ended(&Outcome::Declined, Direction::Sending, "Mira").is_some());
        let held = Outcome::Failed(Failure::CantRead {
            name: "report.docx".into(),
        });
        let (title, advice) = ended(&held, Direction::Sending, "Mira").unwrap();
        assert_eq!(title, "report.docx can’t be read");
        assert_eq!(advice.contains("has it open"), cfg!(windows));
        let by_us = Outcome::Cancelled { by_us: true };
        assert_eq!(ended(&by_us, Direction::Sending, "Mira"), None);
    }
}

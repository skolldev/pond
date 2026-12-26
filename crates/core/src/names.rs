//! Names that others gave to files and devices, made safe to show and to write.

use unicode_normalization::UnicodeNormalization;

/// The longest name a file can have on the file systems we write to, in bytes.
const LONGEST: usize = 255;
/// The longest name an offer may hold. Some systems count characters where others count bytes, so
/// a name can be longer than [`LONGEST`] and honest. It is shortened, not refused.
pub const LONGEST_ON_WIRE: usize = 1024;
/// The longest name of a device, in characters.
const LONGEST_DEVICE: usize = 60;
/// So many spaces in a row only push the end of a name out of sight.
const SPACES: usize = 8;

/// Folders that are one thing to a Mac user, and stop working when their ending changes.
const BUNDLES: [&str; 14] = [
    "app",
    "bundle",
    "framework",
    "key",
    "numbers",
    "pages",
    "photoslibrary",
    "pkg",
    "playground",
    "plugin",
    "rtfd",
    "xcassets",
    "xcodeproj",
    "xcworkspace",
];

/// Without characters that can't be seen but change what is: control characters, and those that
/// turn the direction of writing round, so that `gpj.exe` reads as `exe.jpg`.
pub fn clean(raw: &str) -> String {
    let mut cleaned = String::with_capacity(raw.len());
    let mut spaces = 0;
    let mut flag = 0;
    for (at, letter) in raw.char_indices() {
        if letter == '\u{1f3f4}' {
            flag = at + letter.len_utf8() + rest_of_flag(&raw[at + letter.len_utf8()..]);
        }
        if is_hidden(letter) && at >= flag {
            continue;
        }
        if is_blank(letter) {
            spaces += 1;
            if spaces == SPACES {
                cleaned.truncate(cleaned.trim_end_matches(is_blank).len());
                cleaned.push(' ');
            }
            if spaces >= SPACES {
                continue;
            }
        } else {
            spaces = 0;
        }
        cleaned.push(letter);
    }
    cleaned
}

/// Looks like a space, whatever it is.
fn is_blank(letter: char) -> bool {
    // Braille without a dot.
    letter.is_whitespace() || letter == '\u{2800}'
}

/// The flags of England, Scotland and Wales are a black flag and letters that can't be seen. How
/// many bytes those have, if `after` the black flag they are there. Any others only hide something.
fn rest_of_flag(after: &str) -> usize {
    ["gbeng", "gbsct", "gbwls"]
        .iter()
        .find_map(|region| {
            let tag = |letter: u8| char::from_u32(0xe0000 + u32::from(letter));
            let rest: String = region.bytes().chain([0x7f]).filter_map(tag).collect();
            after.starts_with(&rest).then_some(rest.len())
        })
        .unwrap_or(0)
}

fn is_hidden(letter: char) -> bool {
    letter.is_control()
        || matches!(
            letter,
            '\u{ad}' | '\u{34f}' | '\u{61c}' | '\u{115f}' | '\u{1160}' | '\u{17b4}' | '\u{17b5}'
                | '\u{180e}' | '\u{200b}' | '\u{200e}' | '\u{200f}' | '\u{2028}'..='\u{202e}'
                | '\u{2060}'..='\u{206f}' | '\u{3164}' | '\u{feff}' | '\u{ffa0}'
                | '\u{fff9}'..='\u{fffb}' | '\u{e0000}'..='\u{e007f}'
        )
}

/// What a device is called on screen. Never empty.
pub fn device(raw: &str) -> String {
    let name = clean(raw);
    let name = name.trim_matches(is_blank).chars();
    let name: String = name.take(LONGEST_DEVICE).collect();
    let name = name.trim_end_matches(is_blank);
    if name.is_empty() {
        "Somebody".into()
    } else {
        name.into()
    }
}

/// The name to write a received item under, or `None` if no honest sender would use it.
pub fn landing(raw: &str) -> Option<String> {
    if raw.len() > LONGEST_ON_WIRE || !is_inside(raw) {
        return None;
    }
    let cleaned = clean(raw);
    // Cleaning can uncover what was hidden: `.`, an override, `.`.
    if !is_inside(&cleaned) {
        return None;
    }
    let name = if cfg!(windows) {
        for_windows(&cleaned)
    } else {
        cleaned
    };
    let (stem, ending) = parted(&name, false);
    Some(shortened(stem, ending))
}

/// Whether a name stays in the folder that it is written to.
fn is_inside(name: &str) -> bool {
    !name.is_empty() && name != "." && name != ".." && !name.contains(['/', '\0'])
}

/// Windows can't hold these, and takes some of them for a path or a device.
fn for_windows(name: &str) -> String {
    let mut name: String = name
        .chars()
        .map(|letter| match letter {
            '<' | '>' | ':' | '"' | '/' | '\\' | '|' | '?' | '*' => '_',
            letter => letter,
        })
        .collect();
    if name.ends_with(['.', ' ']) {
        name.pop();
        name.push('_');
    }
    let stem = name.split('.').next().unwrap_or_default().trim_end();
    let is_device = ["CON", "PRN", "AUX", "NUL"]
        .iter()
        .any(|device| stem.eq_ignore_ascii_case(device))
        || stem.get(..3).is_some_and(|start| {
            (start.eq_ignore_ascii_case("COM") || start.eq_ignore_ascii_case("LPT"))
                && stem.chars().count() == 4
                && stem.ends_with(|last: char| last.is_ascii_digit() || "¹²³".contains(last))
        });
    if is_device {
        name.insert(0, '_');
    }
    name
}

/// `photo.jpg` as `photo 2.jpg`, and a folder `v1.2` as `v1.2 2`.
pub fn numbered(name: &str, number: usize, folder: bool) -> String {
    let (stem, ending) = parted(name, folder);
    shortened(stem, &format!(" {number}{ending}"))
}

/// A name without its ending, and the ending with its dot. An ending is kept because it decides
/// what opens the file.
fn parted(name: &str, folder: bool) -> (&str, &str) {
    let Some(dot) = name.rfind('.').filter(|dot| *dot > 0) else {
        return (name, "");
    };
    let ending = name[dot + 1..].to_lowercase();
    let counts = if folder {
        BUNDLES.contains(&ending.as_str())
    } else {
        (1..=16).contains(&ending.len()) && !ending.contains(char::is_whitespace)
    };
    if !counts {
        return (name, "");
    }
    let bare = &name[..dot];
    let tar = bare.len() > 4 && bare.to_lowercase().ends_with(".tar");
    name.split_at(if tar { dot - 4 } else { dot })
}

/// `stem` and `tail` in as many bytes as a name can have, with all of the tail.
fn shortened(stem: &str, tail: &str) -> String {
    let mut end = stem.len().min(LONGEST.saturating_sub(tail.len()));
    while !stem.is_char_boundary(end) {
        end -= 1;
    }
    format!("{}{tail}", &stem[..end])
}

/// Two names that some file system takes for one have the same folded name.
///
/// Small letters alone are not enough: to a Mac `ß` is `ss`, and `ς` is `σ`. Capitals bring those
/// together. The Turkish `ı` has the capital of `i` and is still a letter of its own.
pub fn folded(name: &str) -> String {
    if name.is_ascii() {
        return name.to_ascii_lowercase();
    }
    let small = name.nfd().flat_map(char::to_lowercase);
    let mut folded = String::with_capacity(name.len());
    for letter in small {
        if letter == 'ı' {
            folded.push(letter);
        } else {
            folded.extend(letter.to_uppercase().flat_map(char::to_lowercase));
        }
    }
    folded.nfd().collect()
}

/// Names that could become the same one when they are [`numbered`] have the same series, folded.
/// Long names are cut to make room for the number, so many that differ at their end share one.
pub fn series(name: &str, folder: bool) -> String {
    const HIGHEST: usize = 999_999;
    folded(&numbered(name, HIGHEST, folder))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_name_that_leaves_its_folder_is_refused_also_when_the_dots_are_hidden() {
        for raw in [
            "",
            ".",
            "..",
            "/",
            "/etc/passwd",
            "a/b",
            "a\0b",
            ".\u{202e}.",
            "\u{200b}..",
            "\u{7}",
        ] {
            assert_eq!(landing(raw), None, "{raw:?}");
        }
        assert_eq!(landing(&"n".repeat(LONGEST_ON_WIRE + 1)), None);
        // Windows takes dots off the end of a name.
        let dots = if cfg!(windows) { ".._" } else { "..." };
        assert_eq!(landing("..."), Some(dots.into()));
        assert_eq!(landing(".git"), Some(".git".into()));
    }

    #[test]
    fn what_disguises_a_name_is_taken_out_and_what_people_write_stays() {
        assert_eq!(clean("photo\u{202e}gpj.exe"), "photogpj.exe");
        assert_eq!(clean("a\u{1b}[2J\n.txt"), "a[2J.txt");
        assert_eq!(
            clean(&format!("bill.pdf{}.app", " ".repeat(200))),
            "bill.pdf .app"
        );
        for honest in [
            "Ünï  côdé.txt",
            "👩‍👩‍👧.png",
            "می‌خواهم",
            "10.32.05\u{202f}AM.png",
            "🏴\u{e0067}\u{e0062}\u{e0073}\u{e0063}\u{e0074}\u{e007f}.png",
            "⠓⠑⠇⠇⠕⠀⠽⠕⠥.brf",
        ] {
            assert_eq!(clean(honest), honest);
        }
        assert_eq!(
            clean(&format!("bill.pdf{}.app", "\u{2800} ".repeat(30))),
            "bill.pdf .app"
        );
        for hidden in [
            "\u{34f}",
            "\u{17b4}",
            "\u{17b5}",
            "\u{e0041}",
            "🏴\u{e0067}",
        ] {
            assert_eq!(clean(&format!("a{hidden}b")).chars().last(), Some('b'));
            assert!(!clean(hidden).contains(is_hidden), "{hidden:?}");
        }
        assert_eq!(device(" \u{202e}\n "), "Somebody");
        assert_eq!(device("\u{2800}\u{2800}"), "Somebody");
        assert_eq!(device(&"é".repeat(500)).chars().count(), LONGEST_DEVICE);
    }

    #[test]
    fn a_number_goes_before_the_ending() {
        assert_eq!(numbered("photo.jpg", 2, false), "photo 2.jpg");
        assert_eq!(numbered("site.tar.gz", 3, false), "site 3.tar.gz");
        assert_eq!(numbered(".env", 2, false), ".env 2");
        assert_eq!(numbered("Dr. No and me", 2, false), "Dr. No and me 2");
        assert_eq!(numbered("v1.2", 2, true), "v1.2 2");
        assert_eq!(numbered("Pond.app", 2, true), "Pond 2.app");
    }

    #[test]
    fn a_long_name_is_cut_between_letters_and_keeps_its_ending() {
        let long = format!("{}.jpeg", "池".repeat(255));
        let name = landing(&long).unwrap();
        assert!(name.len() <= LONGEST && name.ends_with("池.jpeg"), "{name}");
        let second = numbered(&name, 12, false);
        assert!(second.len() <= LONGEST && second.ends_with("池 12.jpeg"));
    }

    #[test]
    fn windows_gets_names_it_can_hold() {
        assert_eq!(for_windows("C:\\a?.txt"), "C__a_.txt");
        assert_eq!(for_windows("nul.txt"), "_nul.txt");
        assert_eq!(for_windows("com1"), "_com1");
        assert_eq!(for_windows("COM¹.log"), "_COM¹.log");
        assert_eq!(for_windows("company.txt"), "company.txt");
        assert_eq!(for_windows("ends. "), "ends._");
    }

    #[test]
    fn names_that_a_mac_takes_for_one_fold_to_one() {
        assert_eq!(folded("Café.TXT"), folded("cafe\u{301}.txt"));
        assert_ne!(folded("a"), folded("b"));
        // Each of these was tried on an APFS disk.
        for (one, other) in [
            ("Straße", "STRASSE"),
            ("STRAẞE", "strasse"),
            ("λόγος", "λόγοσ"),
            ("ſ", "s"),
            ("ﬁn", "fin"),
            ("µm", "μm"),
        ] {
            assert_eq!(folded(one), folded(other));
        }
        assert_ne!(folded("kır"), folded("kir"));
    }
}

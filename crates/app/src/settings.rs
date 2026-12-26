//! What the window itself remembers: whether it may make a sound, and where it was. Who we are and
//! where files go is the engine's to keep.

use std::path::{Path, PathBuf};

use gpui::{Bounds, Pixels, point, px, size};

/// Pond's own directory: `POND_HOME`, or the usual place for an app's data. `None` means that
/// nothing is remembered.
pub fn home() -> Option<PathBuf> {
    if let Some(home) = std::env::var_os("POND_HOME") {
        return Some(home.into());
    }
    let user = PathBuf::from(std::env::var_os(if cfg!(windows) {
        "APPDATA"
    } else {
        "HOME"
    })?);
    Some(if cfg!(target_os = "macos") {
        user.join("Library/Application Support/Pond")
    } else if cfg!(windows) {
        user.join("Pond")
    } else {
        user.join(".local/share/pond")
    })
}

#[derive(Clone, Debug, PartialEq)]
pub struct Settings {
    pub sound: bool,
    /// This computer has sent something before, so its user knows how.
    pub has_sent: bool,
    pub window: Option<Bounds<Pixels>>,
    file: Option<PathBuf>,
}

impl Settings {
    /// Reads what was kept in `home`. Anything missing or damaged is as at first.
    pub fn load(home: Option<&Path>) -> Self {
        let file = home.map(|home| home.join("window.txt"));
        let text = file
            .as_ref()
            .and_then(|file| std::fs::read_to_string(file).ok())
            .unwrap_or_default();
        let value = |key: &str| {
            text.lines()
                .filter_map(|line| line.split_once('='))
                .find(|(name, _)| name.trim() == key)
                .map(|(_, value)| value.trim())
        };
        let window = value("window").and_then(|value| {
            let numbers: Vec<f32> = value.split(' ').filter_map(|n| n.parse().ok()).collect();
            let [x, y, w, h] = numbers[..] else {
                return None;
            };
            let sane = numbers.iter().all(|n| n.is_finite() && n.abs() < 20_000.);
            (sane && w >= 1. && h >= 1.)
                .then(|| Bounds::new(point(px(x), px(y)), size(px(w), px(h))))
        });
        Self {
            sound: value("sound") != Some("off"),
            has_sent: value("sent") == Some("yes"),
            window,
            file,
        }
    }

    /// Keeps them for the next time. It isn't worth a word to the user if that fails.
    pub fn save(&self) {
        let Some(file) = &self.file else { return };
        let mut text = format!("sound = {}\n", if self.sound { "on" } else { "off" });
        if self.has_sent {
            text.push_str("sent = yes\n");
        }
        if let Some(at) = self.window {
            let numbers = [at.origin.x, at.origin.y, at.size.width, at.size.height];
            let numbers = numbers.map(|n| f32::from(n).round().to_string());
            text.push_str(&format!("window = {}\n", numbers.join(" ")));
        }
        // Written beside it and moved over it, so that it is never half written.
        let beside = file.with_extension("new");
        let _ = file.parent().map(std::fs::create_dir_all);
        if std::fs::write(&beside, text).is_ok() {
            let _ = std::fs::rename(&beside, file);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn what_is_saved_is_there_next_time() {
        let home = tempfile::tempdir().unwrap();
        let mut settings = Settings::load(Some(home.path()));
        assert!(settings.sound && !settings.has_sent && settings.window.is_none());
        settings.sound = false;
        settings.has_sent = true;
        settings.window = Some(Bounds::new(
            point(px(-40.), px(12.)),
            size(px(860.), px(600.)),
        ));
        settings.save();
        assert_eq!(Settings::load(Some(home.path())), settings);
    }

    #[test]
    fn a_damaged_file_is_as_none() {
        let home = tempfile::tempdir().unwrap();
        let file = home.path().join("window.txt");
        for text in [
            "window = 1 2",
            "window = 0 0 NaN 5",
            "\u{0}=\u{fffd}",
            "window = a b c d",
        ] {
            std::fs::write(&file, text).unwrap();
            let settings = Settings::load(Some(home.path()));
            assert!(settings.sound && settings.window.is_none(), "{text:?}");
        }
    }
}

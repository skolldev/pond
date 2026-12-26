//! What the user can ask for by key and by menu.

use gpui::{App, KeyBinding, Menu, MenuItem, OsAction, SystemMenuType, actions};

use crate::field;

actions!(
    pond,
    [
        /// Picks files, and sends them to whoever has the focus.
        SendFiles,
        /// Files, or text in a text field.
        Paste,
        OpenSettings,
        CloseWindow,
        ShowWindow,
        Minimize,
        Zoom,
        Hide,
        HideOthers,
        ShowAll,
        Quit,
        /// Puts away what is open: a sheet, or files that wait for somebody.
        PutAway,
        Next,
        Previous,
        GoLeft,
        GoRight,
        GoUp,
        GoDown,
    ]
);

/// The key that shortcuts are made with: Cmd on a Mac, and Ctrl elsewhere.
#[cfg(target_os = "macos")]
macro_rules! main_key {
    ($key:literal) => {
        concat!("cmd-", $key)
    };
}
#[cfg(not(target_os = "macos"))]
macro_rules! main_key {
    ($key:literal) => {
        concat!("ctrl-", $key)
    };
}
pub(crate) use main_key;

pub fn bind_keys(cx: &mut App) {
    const POND: Option<&str> = Some("Pond");
    // In a text field these keys belong to the text.
    const OUTSIDE_TEXT: Option<&str> = Some("Pond && !Field");
    cx.bind_keys([
        KeyBinding::new(main_key!("o"), SendFiles, None),
        KeyBinding::new(main_key!("v"), Paste, None),
        KeyBinding::new(main_key!(","), OpenSettings, None),
        KeyBinding::new(main_key!("w"), CloseWindow, None),
        KeyBinding::new(main_key!("q"), Quit, None),
        KeyBinding::new("escape", PutAway, POND),
        KeyBinding::new("tab", Next, POND),
        KeyBinding::new("shift-tab", Previous, POND),
        KeyBinding::new("left", GoLeft, OUTSIDE_TEXT),
        KeyBinding::new("right", GoRight, OUTSIDE_TEXT),
        KeyBinding::new("up", GoUp, OUTSIDE_TEXT),
        KeyBinding::new("down", GoDown, OUTSIDE_TEXT),
    ]);
    #[cfg(target_os = "macos")]
    cx.bind_keys([
        KeyBinding::new("cmd-0", ShowWindow, None),
        KeyBinding::new("cmd-m", Minimize, None),
        KeyBinding::new("cmd-h", Hide, None),
        KeyBinding::new("cmd-alt-h", HideOthers, None),
    ]);
    field::bind_keys(cx);
}

pub fn menus() -> Vec<Menu> {
    vec![
        Menu::new("Pond").items([
            MenuItem::action("Settings…", OpenSettings),
            MenuItem::separator(),
            MenuItem::os_submenu("Services", SystemMenuType::Services),
            MenuItem::separator(),
            MenuItem::action("Hide Pond", Hide),
            MenuItem::action("Hide Others", HideOthers),
            MenuItem::action("Show All", ShowAll),
            MenuItem::separator(),
            MenuItem::action("Quit Pond", Quit),
        ]),
        Menu::new("File").items([
            MenuItem::action("Send Files…", SendFiles),
            MenuItem::separator(),
            MenuItem::action("Close Window", CloseWindow),
        ]),
        Menu::new("Edit").items([
            MenuItem::os_action("Cut", field::Cut, OsAction::Cut),
            MenuItem::os_action("Copy", field::Copy, OsAction::Copy),
            MenuItem::os_action("Paste", Paste, OsAction::Paste),
            MenuItem::os_action("Select All", field::SelectAll, OsAction::SelectAll),
        ]),
        Menu::new("Window").items([
            MenuItem::action("Minimize", Minimize),
            MenuItem::action("Zoom", Zoom),
            MenuItem::separator(),
            MenuItem::action("Show Pond", ShowWindow),
        ]),
    ]
}

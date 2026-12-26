//! Pond: hand a file to someone nearby.
//!
//! The window knows the engine only by the two channels of a [`Link`]: it sends commands, and hears
//! events. `POND_DEMO=<scene>` runs a scripted engine instead of the real one, see `demo.rs`, and
//! `POND_DRIVE=1` lets a script use the window, see `drive.rs`.

// A release build is a windowed program: it opens no console of its own.
#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

mod actions;
mod afloat;
#[cfg(target_os = "macos")]
mod awake;
#[cfg(windows)]
mod caption;
mod cards;
mod clock;
mod crossing;
mod demo;
#[cfg(feature = "pictures")]
mod drive;
mod field;
mod flow;
mod icons;
mod layout;
mod motion;
mod paper;
mod pond;
mod route;
mod scene;
mod settings;
mod sound;
mod surface;
mod tag;
#[cfg(target_os = "macos")]
mod terminate;
#[cfg(test)]
mod tests;
mod theme;
mod view;
#[cfg(windows)]
mod windows;
mod words;

use std::path::PathBuf;
use std::time::{Duration, Instant};

use gpui::{
    App, AppContext, Bounds, Entity, Pixels, QuitMode, TitlebarOptions, Window, WindowBounds,
    WindowHandle, WindowKind, WindowOptions, point, px, size,
};
use pond_core::api::Link;

use actions::{Hide, HideOthers, OpenSettings, Quit, ShowAll, ShowWindow};
use settings::Settings;
use view::PondView;

/// The smallest window that still holds twelve pads.
const LEAST: (f32, f32) = (520., 440.);
const USUAL: (f32, f32) = (860., 600.);
/// Whether Pond goes on without a window. On a Mac the Dock still shows it then. Elsewhere nothing
/// would, so closing the window is quitting.
pub const STAYS: bool = cfg!(target_os = "macos");
/// Longer than the engine ever takes to stop. It is there so that Pond can always be quit.
const PATIENCE: Duration = Duration::from_secs(25);

fn main() {
    let scene = demo::Scene::from_env();
    let home = settings::home().filter(|_| scene.is_none());
    let app = gpui_platform::application()
        .with_assets(icons::Icons)
        .with_quit_mode(QuitMode::Explicit);
    app.on_reopen(|cx| {
        if let Some(view) = cx.try_global::<Shown>().map(|shown| shown.0.clone()) {
            show(&view, cx);
        }
    });
    app.run(move |cx: &mut App| {
        cx.set_app_identity("app.pond.Pond", "Pond");
        actions::bind_keys(cx);
        cx.set_menus(actions::menus());
        motion::follow_system(cx);

        #[cfg(feature = "pictures")]
        if driven() {
            drive::start(scene, Settings::load(home.as_deref()), cx);
            return;
        }
        let link = match scene {
            Some(scene) => Ok(demo::start(scene)),
            None => engine(),
        };
        let view = view_of(link, Settings::load(home.as_deref()), cx);
        view.update(cx, |view, cx| view.listen(cx));
        start(&view, cx);
    });
}

/// Starts the real engine: finding others, and being found. `Err` is what to tell the user.
///
/// `POND_HOME` and `POND_FOLDER` keep a trial run away from the user's own key and downloads, and
/// `POND_NAME` and `POND_PORT` tell two on one computer apart.
fn engine() -> Result<Link, String> {
    let nowhere = || "This user has no home folder where Pond could keep its things.".to_owned();
    let home = settings::home().ok_or_else(nowhere)?;
    let folder = std::env::var_os("POND_FOLDER").map(PathBuf::from);
    let user = std::env::var_os(if cfg!(windows) { "USERPROFILE" } else { "HOME" });
    let downloads = user.map(|user| PathBuf::from(user).join("Downloads"));
    let port = std::env::var("POND_PORT").ok();
    pond_core::Engine::start(pond_core::Config {
        home: home.clone(),
        folder: folder.or(downloads).ok_or_else(nowhere)?,
        name: std::env::var("POND_NAME").ok(),
        port: port.and_then(|port| port.parse().ok()),
        discovery: true,
    })
    .map_err(|error| {
        #[cfg(windows)]
        if error.kind() == std::io::ErrorKind::AddrInUse && windows::show_the_other() {
            std::process::exit(0);
        }
        words::no_start(&error, &home)
    })
}

/// The view of whatever `link` leads to, or one that says why there is nothing.
fn view_of(link: Result<Link, String>, settings: Settings, cx: &mut App) -> Entity<PondView> {
    let (link, broken) = match link {
        Ok(link) => (link, None),
        Err(why) => {
            // Nobody at the other end, and so the window is all there is.
            let (commands, _) = async_channel::unbounded();
            let (_, events) = async_channel::unbounded();
            (Link { commands, events }, Some(why))
        }
    };
    let view = cx.new(|cx| PondView::new(link, settings, cx));
    view.update(cx, |view, _| view.broken = broken);
    view
}

/// The one view, which stays when its window is closed.
struct Shown(Entity<PondView>);

impl gpui::Global for Shown {}

/// Wires the view up with the app, and opens its window.
fn start(view: &Entity<PondView>, cx: &mut App) {
    cx.set_global(Shown(view.clone()));
    let quit = view.clone();
    cx.on_action(move |_: &Quit, cx| ask_to_quit(&quit, cx));
    let shown = view.clone();
    cx.on_action(move |_: &ShowWindow, cx| show(&shown, cx));
    let settings = view.clone();
    // Reached only when no window takes it.
    cx.on_action(move |_: &OpenSettings, cx| {
        settings.update(cx, |view, _| view.settings_open = true);
        show(&settings, cx);
    });
    cx.on_action(|_: &Hide, cx| cx.hide());
    cx.on_action(|_: &HideOthers, cx| cx.hide_other_apps());
    cx.on_action(|_: &ShowAll, cx| cx.unhide_other_apps());

    if !driven() {
        let answered = view.clone();
        cx.on_system_notification_response(move |response, cx| {
            let action = response.action_id.as_deref();
            answered.update(cx, |view, cx| {
                view.answered_outside(&response.tag, action, cx);
            });
            if action.is_none() {
                show(&answered, cx);
            }
        });
    }
    #[cfg(windows)]
    {
        let mut awake = windows::Awake::default();
        cx.observe(view, move |view, cx| {
            awake.keep(view.read(cx).pond.is_busy());
        })
        .detach();
    }
    #[cfg(target_os = "macos")]
    {
        let mut awake = awake::Awake::new();
        cx.observe(view, move |view, cx| {
            let pond = &view.read(cx).pond;
            awake.keep(pond.is_busy());
            terminate::note(pond.under_way() > 0);
        })
        .detach();
    }
    #[cfg(target_os = "macos")]
    if let Some(wishes) = terminate::wishes() {
        let quit = view.clone();
        cx.spawn(async move |cx| {
            while wishes.recv().await.is_ok() {
                cx.update(|cx| ask_to_quit(&quit, cx));
            }
        })
        .detach();
    }
    show(view, cx);
}

/// Brings the window to the front, and opens it again if it was closed.
fn show(view: &Entity<PondView>, cx: &mut App) {
    if let Some(window) = view.read(cx).window() {
        let _ = window.update(cx, |_, window, _| window.activate_window());
        cx.activate(true);
        return;
    }
    let bounds = view.read(cx).settings.window;
    let opening = open(view.clone(), bounds, cx);
    cx.spawn(async move |_| {
        // Pond without a window could only be quit, so a failure to open it is fatal.
        opening.await.expect("open the window");
    })
    .detach();
    if !unasked() {
        cx.activate(true);
    }
}

fn open(
    view: Entity<PondView>,
    bounds: Option<Bounds<Pixels>>,
    cx: &mut App,
) -> gpui::Task<gpui::Result<WindowHandle<PondView>>> {
    // Where it was the last time, if that is still on a screen.
    let screen_of = |bounds: &Bounds<Pixels>| {
        let title = point(bounds.center().x, bounds.top() + px(10.));
        let displays = cx.displays();
        let display = displays.iter().find(|it| it.bounds().contains(&title));
        display.map(|display| display.id())
    };
    let screen = bounds.as_ref().and_then(screen_of);
    let bounds = bounds
        .filter(|_| screen.is_some())
        .unwrap_or_else(|| Bounds::centered(None, size(px(USUAL.0), px(USUAL.1)), cx));
    let options = WindowOptions {
        window_bounds: Some(WindowBounds::Windowed(bounds)),
        titlebar: Some(TitlebarOptions {
            title: Some("Pond".into()),
            appears_transparent: true,
            traffic_light_position: Some(point(px(16.), px(16.))),
        }),
        // Without it, Windows opens every window on the main screen.
        display_id: screen.filter(|_| cfg!(windows)),
        window_min_size: Some(size(px(LEAST.0), px(LEAST.1))),
        focus: !unasked(),
        show: !driven(),
        kind: if aside() {
            WindowKind::PopUp
        } else {
            WindowKind::Normal
        },
        ..Default::default()
    };
    cx.open_window(options, move |window: &mut Window, cx| {
        // Windows makes it on the main screen, and changes its size on the way to one of another
        // scale.
        #[cfg(windows)]
        if window.bounds().size != bounds.size {
            window.resize(bounds.size);
        }
        view.update(cx, |view, cx| view.opened(window, cx));
        let closing = view.clone();
        window.on_window_should_close(cx, move |window, cx| {
            if STAYS {
                closing.update(cx, |view, cx| view.closed(window, cx));
            } else {
                cx.defer(|cx| cx.dispatch_action(&Quit));
            }
            STAYS
        });
        view
    })
}

/// Quits, unless something is on its way: then the window asks.
fn ask_to_quit(view: &Entity<PondView>, cx: &mut App) {
    let leaves = view.update(cx, |view, cx| {
        let leaves = view.quit(cx);
        if leaves {
            leave(view, cx);
        }
        leaves
    });
    if !leaves {
        #[cfg(target_os = "macos")]
        terminate::stay();
        show(view, cx);
    }
}

/// Says goodbye to the others and goes. The window closes at once. The engine is most often done
/// within a moment, but if files that came are just getting their names, they get them first.
fn leave(view: &mut PondView, cx: &mut gpui::Context<PondView>) {
    if !view.leave() {
        return;
    }
    if let Some(window) = view.window() {
        cx.defer(move |cx| {
            let _ = window.update(cx, |view, window, cx| {
                view.closed(window, cx);
                window.remove_window();
            });
        });
    }
    let gone = view.gone();
    cx.spawn(async move |_, cx| {
        let clock = Instant::now();
        // The events are heard until their end by whoever listens, so this only looks.
        while !gone() && clock.elapsed() < PATIENCE {
            let moment = cx.background_executor().timer(Duration::from_millis(20));
            moment.await;
        }
        // Outside of any borrow of the app, for the system may end it right here.
        #[cfg(target_os = "macos")]
        if terminate::go() {
            return;
        }
        cx.update(|cx| cx.quit());
    })
    .detach();
}

/// Whether a script uses the window, which then opens unseen and never takes the focus.
fn driven() -> bool {
    cfg!(feature = "pictures") && std::env::var_os("POND_DRIVE").is_some()
}

/// Whether the window must not take the focus.
fn unasked() -> bool {
    driven() || aside()
}

/// `POND_ASIDE=1` shows the window over the others without taking the focus. Only a window that can
/// be seen draws, so this is how it is measured without being in the way.
fn aside() -> bool {
    std::env::var_os("POND_ASIDE").is_some()
}

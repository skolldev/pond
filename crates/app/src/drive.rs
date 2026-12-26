//! Lets a script use the real window: `POND_DRIVE=1` reads one command a line from stdin and gives
//! the window the same events the platform would. `scripts/drive.py` sends them and takes the
//! pictures. The window is never shown and never takes the focus. Positions are in logical pixels
//! from its upper left.
//!
//! `click X Y`, `move X Y`, `key KEYSTROKE`, `type TEXT`, `size W H`, `wait MS`, `file-drag X Y
//! PATH...` (paths are separated by `|`), `file-drop X Y`, `picture FILE`, `cost MS`, `quit`.
//!
//! With `POND_DEMO` time stands still between commands, and `wait` steps through it a frame at a
//! time: the same script always gives the same pictures, however fast the computer is. With the real
//! engine, `wait` waits.
//!
//! `cost MS` waits too, and prints what its frames cost to work out. `state` prints what the window
//! knows as `name=value` pairs, so that a script can wait for something instead of for a while.

use std::path::PathBuf;
use std::time::{Duration, Instant};

use gpui::{
    ActivationPolicy, App, AppContext, AsyncApp, Entity, ExternalPaths, FileDropEvent, KeyUpEvent,
    Keystroke, MouseButton, MouseDownEvent, MouseMoveEvent, MouseUpEvent, Pixels, PlatformInput,
    Point, Window, WindowAppearance, WindowHandle, point, px, size,
};

use crate::clock;
use crate::demo::{Demo, Scene};
use crate::settings::Settings;
use crate::view::PondView;

const FRAME: Duration = Duration::from_micros(16_667);

pub fn start(scene: Option<Scene>, settings: Settings, cx: &mut App) {
    cx.set_activation_policy(ActivationPolicy::Accessory);
    match std::env::var("POND_MOOD").as_deref() {
        Ok("day") => cx.set_window_appearance(Some(WindowAppearance::Light)),
        Ok("night") => cx.set_window_appearance(Some(WindowAppearance::Dark)),
        _ => {}
    }
    let (demo, link) = match scene {
        Some(scene) => {
            clock::stop();
            let (demo, link) = Demo::new(scene);
            (Some(demo), Ok(link))
        }
        None => (None, crate::engine()),
    };
    let view = crate::view_of(link, settings, cx);
    crate::start(&view, cx);
    if demo.is_none() {
        view.update(cx, |view, cx| view.listen(cx));
    }
    let (send, commands) = async_channel::unbounded();
    std::thread::spawn(move || {
        for line in std::io::stdin().lines().map_while(Result::ok) {
            let _ = send.send_blocking(line);
        }
        // The end of stdin quits, so Pond never outlives a script.
        let _ = send.send_blocking("quit".to_owned());
    });
    cx.spawn(async move |cx| {
        let window = loop {
            if let Some(window) = cx.update(|cx| view.read(cx).window()) {
                break window;
            }
            cx.background_executor().timer(FRAME).await;
        };
        let mut driver = Driver { demo, view, window };
        while let Ok(line) = commands.recv().await {
            driver.run(&line, cx).await;
            // The script waits for this, so that a command never races the one before.
            println!("drive: ok");
        }
    })
    .detach();
}

struct Driver {
    demo: Option<Demo>,
    view: Entity<PondView>,
    window: WindowHandle<PondView>,
}

impl Driver {
    async fn run(&mut self, line: &str, cx: &mut AsyncApp) {
        let (command, rest) = line.split_once(' ').unwrap_or((line, ""));
        let number = || rest.parse::<u64>().unwrap_or_default();
        match command {
            "wait" => {
                self.wait(Duration::from_millis(number()), cx).await;
            }
            "cost" => {
                let mut costs = self.wait(Duration::from_millis(number()), cx).await;
                costs.sort();
                let ms = |part: f64| {
                    let at = ((costs.len() - 1) as f64 * part) as usize;
                    costs[at].as_secs_f64() * 1000.
                };
                println!(
                    "cost: {} frames, median {:.2} ms, 95% {:.2} ms, worst {:.2} ms",
                    costs.len(),
                    ms(0.5),
                    ms(0.95),
                    ms(1.)
                );
            }
            "state" => {
                // What the engine has said by now, however long ago the last frame was.
                self.hear(cx);
                let state = self.view.read_with(cx, |view, _| state(view));
                println!("state: {state}");
            }
            "size" => {
                let _ = self.window.update(cx, |_, window, _| {
                    let to = numbers(rest);
                    window.resize(size(to.x, to.y));
                });
                // The platform says when it has another size.
                cx.background_executor()
                    .timer(Duration::from_millis(120))
                    .await;
                self.frame(cx);
            }
            // The others hear a goodbye, as from anybody who quits.
            "quit" if self.demo.is_none() => {
                self.view.update(cx, crate::leave);
            }
            "quit" => {
                #[cfg(target_os = "macos")]
                crate::terminate::go();
                cx.update(|cx| cx.quit());
            }
            _ => {
                let done = cx.update_window(self.window.into(), |_, window, cx| {
                    run(command, rest, window, cx);
                });
                if let Err(e) = done {
                    eprintln!("drive: {e}");
                }
                self.hear(cx);
                self.frame(cx);
            }
        }
    }

    /// Lets time pass, frame by frame, and says what each cost.
    async fn wait(&mut self, time: Duration, cx: &mut AsyncApp) -> Vec<Duration> {
        let mut costs = Vec::new();
        let frames = (time.as_secs_f64() / FRAME.as_secs_f64()).round().max(1.) as usize;
        for _ in 0..frames {
            if self.demo.is_some() {
                clock::step(FRAME);
            } else {
                cx.background_executor().timer(FRAME).await;
            }
            self.hear(cx);
            costs.push(self.frame(cx));
        }
        costs
    }

    fn hear(&mut self, cx: &mut AsyncApp) {
        if let Some(demo) = &mut self.demo {
            demo.advance(clock::now());
        }
        self.view.update(cx, |view, cx| view.hear_all(cx));
    }

    /// Draws the frame that an unseen window is never asked for.
    fn frame(&self, cx: &mut AsyncApp) -> Duration {
        let start = Instant::now();
        let _ = cx.update_window(self.window.into(), |_, window, cx| {
            window.simulate_next_frame(cx);
            window.refresh();
            window.draw(cx).clear(cx);
        });
        start.elapsed()
    }
}

fn state(view: &PondView) -> String {
    let pond = &view.pond;
    let words = pond.transfers().iter().find_map(|t| t.words.clone());
    let peers = pond.peers().iter().filter(|peer| pond.reachable(peer.id));
    // Who is there and where, for a script on a network with other Ponds.
    let pads = view.pads.iter().filter(|pad| pond.reachable(pad.id));
    let pads: Vec<_> = pads
        .map(|pad| {
            let spot = pad.goal().spot;
            let name = pond.name(pad.id).replace(' ', "-");
            format!("{name}@{:.0},{:.0}", spot.x, spot.y)
        })
        .collect();
    // Who gets what is held now, if it is let go.
    let aim = view.held.as_ref().and_then(|held| held.target);
    let aim = aim.map(|id| pond.name(id).replace(' ', "-"));
    let arrived: u64 = pond.transfers().iter().map(|t| t.arrived).sum();
    [
        ("peers", peers.count().to_string()),
        ("pads", pads.join("|")),
        ("aim", aim.unwrap_or_default()),
        ("transfers", pond.transfers().len().to_string()),
        ("asked", pond.questions().count().to_string()),
        ("busy", pond.is_busy().to_string()),
        ("arrived", arrived.to_string()),
        ("received", pond.received().len().to_string()),
        ("words", words.unwrap_or_default().replace(' ', "-")),
    ]
    .map(|(name, value)| format!("{name}={value}"))
    .join(" ")
}

fn numbers(text: &str) -> Point<Pixels> {
    let mut numbers = text.split(' ').filter_map(|n| n.parse::<f32>().ok());
    let mut next = || px(numbers.next().unwrap_or_default());
    point(next(), next())
}

fn run(command: &str, rest: &str, window: &mut Window, cx: &mut App) {
    let at = numbers(rest);
    let left = MouseButton::Left;
    let up = MouseUpEvent {
        button: left,
        position: at,
        click_count: 1,
        ..Default::default()
    };
    match command {
        "move" => move_to(at, window, cx),
        "click" => {
            move_to(at, window, cx);
            let down = MouseDownEvent {
                button: left,
                position: at,
                click_count: 1,
                ..Default::default()
            };
            window.dispatch_event(PlatformInput::MouseDown(down), cx);
            window.dispatch_event(PlatformInput::MouseUp(up), cx);
        }
        // It wants a `&'static str`, and a script presses few keys.
        "key" => match Keystroke::parse(Box::leak(rest.to_owned().into_boxed_str())) {
            Ok(keystroke) => {
                window.dispatch_event(
                    PlatformInput::KeyDown(gpui::KeyDownEvent {
                        keystroke: keystroke.clone(),
                        is_held: false,
                        prefer_character_input: false,
                    }),
                    cx,
                );
                // A focused button is pressed when its key is let go.
                window.dispatch_event(PlatformInput::KeyUp(KeyUpEvent { keystroke }), cx);
            }
            Err(e) => eprintln!("drive: {e}"),
        },
        "type" => {
            for character in rest.chars() {
                let keystroke = Keystroke {
                    key: character.to_lowercase().to_string(),
                    key_char: Some(character.to_string()),
                    ..Default::default()
                };
                window.dispatch_keystroke(keystroke, cx);
            }
        }
        "file-drag" => {
            let paths = rest.splitn(3, ' ').nth(2).unwrap_or("harbour.mov");
            let paths = ExternalPaths(paths.split('|').map(PathBuf::from).collect());
            let entered = FileDropEvent::Entered {
                position: at,
                paths,
            };
            window.dispatch_event(PlatformInput::FileDrop(entered), cx);
        }
        // What GPUI makes of a drop, without what it does first: bringing Pond to the front.
        "file-drop" => {
            window.dispatch_event(
                PlatformInput::FileDrop(FileDropEvent::Pending { position: at }),
                cx,
            );
            window.dispatch_event(PlatformInput::MouseUp(up), cx);
        }
        "picture" => {
            window.refresh();
            window.draw(cx).clear(cx);
            let written = window
                .render_to_image()
                .and_then(|picture| Ok(picture.save(rest)?));
            if let Err(e) = written {
                eprintln!("drive: no picture: {e}");
            }
        }
        _ => eprintln!("drive: unknown command {command}"),
    }
}

fn move_to(to: Point<Pixels>, window: &mut Window, cx: &mut App) {
    let moved = MouseMoveEvent {
        position: to,
        ..Default::default()
    };
    window.dispatch_event(PlatformInput::MouseMove(moved), cx);
}

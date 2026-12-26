//! The window as a user has it: events, keys and files go in, and commands and what is shown come
//! out. The engine's end of the link is in the test's hands, and time goes on only when it says so.

use std::path::PathBuf;
use std::time::Duration;

use gpui::{
    Entity, ExternalPaths, FileDropEvent, KeyUpEvent, Keystroke, Modifiers, MouseButton,
    MouseDownEvent, MouseMoveEvent, MouseUpEvent, PlatformInput, TestAppContext, VisualTestContext,
    point, px, size,
};
#[cfg(any(target_os = "macos", windows))]
use pond_core::api::Trouble;
use pond_core::api::{
    Answer, Command, Contents, DeviceKind, Event, Failure, Link, Me, Outcome, Peer, PeerId,
    TransferId,
};

use crate::layout::Spot;
use crate::settings::Settings;
use crate::view::PondView;
use crate::{actions, clock};

const FILE: TransferId = TransferId([9; 16]);

fn id(n: u8) -> PeerId {
    PeerId(std::array::from_fn(|at| {
        n.wrapping_mul(37).wrapping_add((at * 11) as u8)
    }))
}

struct Bench<'a> {
    commands: async_channel::Receiver<Command>,
    events: async_channel::Sender<Event>,
    view: Entity<PondView>,
    cx: &'a mut VisualTestContext,
}

impl<'a> Bench<'a> {
    /// A pond with `peers` others on it, at rest.
    fn new(peers: u8, cx: &'a mut TestAppContext) -> Self {
        clock::stop();
        let (command, commands) = async_channel::unbounded();
        let (events, heard) = async_channel::unbounded();
        let link = Link {
            commands: command,
            events: heard,
        };
        cx.update(actions::bind_keys);
        let (view, cx) = cx.add_window_view(|window, cx| {
            let mut view = PondView::new(link, Settings::load(None), cx);
            view.opened(window, cx);
            view
        });
        cx.simulate_resize(size(px(860.), px(600.)));
        let mut bench = Self {
            commands,
            events,
            view,
            cx,
        };
        bench.say(Event::Me(Me {
            id: id(99),
            name: "Sam’s MacBook Pro".into(),
            kind: DeviceKind::Laptop,
            folder: "/nowhere".into(),
            addresses: Vec::new(),
        }));
        for n in 0..peers {
            bench.say(Event::Peer(Peer {
                id: id(n),
                name: format!("Peer {n}"),
                kind: DeviceKind::Desktop,
                known: true,
                always_accept: false,
            }));
        }
        bench.wait(9000);
        bench
    }

    fn say(&mut self, event: Event) {
        self.events.try_send(event).unwrap();
        self.wait(0);
    }

    /// Lets time pass, and says how many frames the window asked for.
    fn wait(&mut self, ms: u64) -> usize {
        let mut asked = 0;
        for _ in 0..(ms / 16).max(1) {
            clock::step(Duration::from_millis(16));
            self.view.update(self.cx, |view, cx| view.hear_all(cx));
            asked += self.cx.update(|window, cx| {
                let asked = window.simulate_next_frame(cx);
                window.draw(cx).clear(cx);
                asked
            });
            self.cx.run_until_parked();
        }
        asked
    }

    fn key(&mut self, keys: &'static str) {
        for key in keys.split(' ') {
            let keystroke = Keystroke::parse(key).unwrap();
            self.cx.simulate_keystrokes(key);
            // A focused button is pressed when its key is let go.
            self.event(PlatformInput::KeyUp(KeyUpEvent { keystroke }));
        }
        self.wait(400);
    }

    fn event(&mut self, event: PlatformInput) {
        self.cx.update(|window, cx| {
            window.dispatch_event(event, cx);
        });
        self.wait(100);
    }

    fn drop_file(&mut self, x: f32, y: f32) {
        let position = point(px(x), px(y));
        let paths = ExternalPaths(["/nowhere/harbour.mov".into()].into_iter().collect());
        self.event(PlatformInput::FileDrop(FileDropEvent::Entered {
            position,
            paths,
        }));
        self.event(PlatformInput::MouseUp(MouseUpEvent {
            button: MouseButton::Left,
            position,
            modifiers: Modifiers::default(),
            click_count: 1,
        }));
    }

    fn point(&mut self, x: f32, y: f32) {
        self.event(PlatformInput::MouseMove(MouseMoveEvent {
            position: point(px(x), px(y)),
            ..Default::default()
        }));
    }

    /// The pointer goes to `to` as a hand would, a few pixels a frame.
    fn glide(&mut self, to: Spot) {
        let from = self.cx.update(|window, _| window.mouse_position());
        let from = Spot::new(from.x.into(), from.y.into());
        let steps = (from.distance(to) / 9.).ceil().max(1.);
        for step in 1..=steps as usize {
            let at = from.toward(to, step as f32 / steps);
            let moved = MouseMoveEvent {
                position: point(px(at.x), px(at.y)),
                ..Default::default()
            };
            self.cx.update(|window, cx| {
                window.dispatch_event(PlatformInput::MouseMove(moved), cx);
            });
            self.wait(16);
        }
    }

    /// Presses the button where the pointer is.
    fn click(&mut self) {
        let position = self.cx.update(|window, _| window.mouse_position());
        self.event(PlatformInput::MouseDown(MouseDownEvent {
            button: MouseButton::Left,
            position,
            click_count: 1,
            ..Default::default()
        }));
        self.event(PlatformInput::MouseUp(MouseUpEvent {
            button: MouseButton::Left,
            position,
            click_count: 1,
            ..Default::default()
        }));
    }

    fn middle_of(&mut self, what: &'static str) -> Spot {
        let bounds = self.cx.debug_bounds(what);
        let middle = bounds.unwrap_or_else(|| panic!("no {what}")).center();
        Spot::new(middle.x.into(), middle.y.into())
    }

    /// Where each sheet is on the water.
    fn sheets(&self) -> Vec<(TransferId, Spot)> {
        self.see(|view| {
            let sheets = view.sheets.iter();
            sheets
                .map(|sheet| {
                    let transfer = view.pond.transfer(sheet.id).unwrap();
                    (sheet.id, sheet.spot(&view.way(transfer, sheet)))
                })
                .collect()
        })
    }

    /// Lets go of a file over the first pad, and waits until it is up beside yours.
    fn send(&mut self) -> TransferId {
        let to = self.see(|view| view.pads[0].goal().spot);
        self.drop_file(to.x, to.y);
        self.wait(700);
        self.commands();
        self.see(|view| view.sheets.last().unwrap().id)
    }

    fn see<T>(&self, look: impl FnOnce(&PondView) -> T) -> T {
        self.view.read_with(self.cx, |view, _| look(view))
    }

    /// Where the only sheet is, how much of it there is to see, and the same of where it sinks.
    fn sheet(&self) -> Vec<(Spot, f32)> {
        self.see(|view| {
            let sheet = &view.sheets[0];
            let way = view.way(view.pond.transfer(sheet.id).unwrap(), sheet);
            let up = sheet.is_up().then(|| (sheet.spot(&way), sheet.strength()));
            up.into_iter().chain(sheet.sinking()).collect()
        })
    }

    /// Something comes from `from` without a question, and is there at once.
    fn receive(&mut self, transfer: TransferId, from: PeerId) {
        self.say(Event::Offered {
            transfer,
            from,
            contents: Contents::default(),
            words: None,
            accepted: true,
        });
        self.say(Event::Ended {
            transfer,
            outcome: Outcome::Arrived {
                paths: vec!["/nowhere/harbour.mov".into()],
            },
        });
        self.wait(1500);
    }

    fn offer(&mut self) {
        self.say(Event::Offered {
            transfer: FILE,
            from: id(0),
            contents: Contents {
                names: vec!["harbour.mov".into()],
                items: 1,
                files: 1,
                folders: 0,
                bytes: 100,
            },
            words: None,
            accepted: false,
        });
        self.wait(500);
    }

    fn commands(&self) -> Vec<Command> {
        std::iter::from_fn(|| self.commands.try_recv().ok()).collect()
    }

    fn sent_to(&self) -> Vec<(PeerId, Vec<PathBuf>)> {
        let sent = self
            .commands()
            .into_iter()
            .filter_map(|command| match command {
                Command::Send { to, paths, .. } => Some((to, paths)),
                _ => None,
            });
        sent.collect()
    }
}

#[gpui::test]
fn a_still_pond_draws_no_frames(cx: &mut TestAppContext) {
    let mut bench = Bench::new(3, cx);
    assert_eq!(bench.wait(3000), 0);
    // The control: something that happens does ask for frames, and then they end.
    bench.say(Event::Gone(id(1)));
    assert!(bench.wait(1000) > 10);
    bench.wait(8000);
    assert_eq!(bench.wait(3000), 0);
}

#[gpui::test]
fn a_file_dropped_right_after_a_key_press_is_sent(cx: &mut TestAppContext) {
    let mut bench = Bench::new(1, cx);
    bench.key("tab");
    // Seen red: taking it with `on_drop`, which GPUI doesn't call between a key and a move.
    bench.drop_file(60., 520.);
    let paths = vec![PathBuf::from("/nowhere/harbour.mov")];
    assert_eq!(bench.sent_to(), [(id(0), paths)]);
}

#[gpui::test]
fn no_sheet_reaches_into_the_title_bar_of_the_smallest_window(cx: &mut TestAppContext) {
    let mut bench = Bench::new(7, cx);
    bench.cx.simulate_resize(size(px(520.), px(440.)));
    // With all that it can tell: an address, and somebody who is trusted.
    let mut me = bench.see(|view| view.pond.me.clone()).unwrap();
    me.addresses = vec!["192.168.1.24:47800".parse().unwrap()];
    bench.say(Event::Me(me));
    bench.say(Event::Peer(Peer {
        id: id(1),
        name: "Peer 1".into(),
        kind: DeviceKind::Desktop,
        known: true,
        always_accept: true,
    }));
    bench
        .view
        .update(bench.cx, |view, cx| view.toggle_settings(cx));
    bench.wait(600);
    let card = bench.cx.debug_bounds("card").unwrap();
    // Seen red: a sheet that is higher than its room, half over the button that minimizes.
    assert!(card.top() >= px(40.), "{card:?}");
    assert!(card.bottom() <= px(440.), "{card:?}");
}

#[gpui::test]
fn who_gets_a_held_file_is_right_also_when_the_pads_make_room(cx: &mut TestAppContext) {
    let mut bench = Bench::new(1, cx);
    let position = point(px(30.), px(590.));
    let paths = ExternalPaths(["/nowhere/harbour.mov".into()].into_iter().collect());
    let held = FileDropEvent::Entered { position, paths };
    bench.event(PlatformInput::FileDrop(held));
    let target = |bench: &Bench| bench.see(|view| view.held.as_ref().unwrap().target);
    assert_eq!(target(&bench), Some(id(0)), "the whole pond is the target");
    bench.say(Event::Peer(Peer {
        id: id(1),
        name: "Peer 1".into(),
        kind: DeviceKind::Desktop,
        known: true,
        always_accept: false,
    }));
    bench.wait(500);
    // Seen red: the first pad still lifted, but letting go there asked who it is for.
    assert_eq!(target(&bench), None);
}

/// Windows picks either files or folders in one dialog, and folders would win.
#[gpui::test]
fn a_click_on_somebody_picks_files_to_send(cx: &mut TestAppContext) {
    let mut bench = Bench::new(1, cx);
    let file = PathBuf::from("/nowhere/harbour.mov");
    let to = bench.see(|view| view.pads[0].goal().spot);
    bench.point(to.x, to.y);
    bench.click();
    let picked = file.clone();
    bench.cx.simulate_path_prompt_response(|options| {
        assert!(options.files && options.multiple);
        // Seen red: a dialog that took nothing but folders.
        assert_eq!(options.directories, !cfg!(windows));
        Some(vec![picked])
    });
    bench.wait(100);
    assert_eq!(bench.sent_to(), [(id(0), vec![file])]);
}

#[gpui::test]
fn on_open_water_it_asks_who_gets_it(cx: &mut TestAppContext) {
    let mut bench = Bench::new(3, cx);
    bench.drop_file(30., 590.);
    assert!(bench.sent_to().is_empty());
    assert!(
        bench
            .view
            .read_with(bench.cx, |view, _| view.waiting.is_some())
    );
    // Esc takes it back, and nobody gets anything.
    bench.key("escape");
    assert!(
        bench
            .view
            .read_with(bench.cx, |view, _| view.waiting.is_none())
    );
    assert!(bench.sent_to().is_empty());
    bench.drop_file(30., 590.);
    bench.key("tab enter");
    assert_eq!(bench.sent_to().len(), 1);
    assert!(
        bench
            .view
            .read_with(bench.cx, |view, _| view.waiting.is_none())
    );
}

#[gpui::test]
fn an_offer_is_never_accepted_by_a_key_meant_for_something_else(cx: &mut TestAppContext) {
    let mut bench = Bench::new(2, cx);
    bench.key("tab");
    bench.offer();
    bench.key("enter");
    bench.key("space");
    assert!(bench.commands().is_empty());
    // The tick, then past Decline to Accept.
    bench.key("tab space");
    bench.key("tab tab enter");
    let accepted = Command::Answer {
        transfer: FILE,
        answer: Answer::AcceptAlways,
    };
    assert_eq!(bench.commands(), [accepted]);
}

#[gpui::test]
fn the_second_click_of_a_double_click_answers_nothing_else(cx: &mut TestAppContext) {
    let mut bench = Bench::new(2, cx);
    let next = TransferId([8; 16]);
    bench.offer();
    bench.say(Event::Offered {
        transfer: next,
        from: id(1),
        contents: Contents::default(),
        words: None,
        accepted: false,
    });
    let accept = |bench: &mut Bench, id| {
        bench.view.update(bench.cx, |view, cx| {
            view.answer_card(id, Answer::Accept, cx);
        });
        bench.wait(100);
        bench.commands().len()
    };
    assert_eq!(accept(&mut bench, FILE), 1);
    // Seen red: taking any click on the sheet that is there.
    assert_eq!(accept(&mut bench, next), 0);
    bench.wait(400);
    assert_eq!(accept(&mut bench, next), 1);
}

#[gpui::test]
fn a_file_that_is_there_at_once_still_crosses_and_lands(cx: &mut TestAppContext) {
    let mut bench = Bench::new(1, cx);
    let peer = Event::Peer(
        bench
            .view
            .read_with(bench.cx, |view, _| view.pond.peers()[0].clone()),
    );
    let moving = |arrived, stalled| Event::Moving {
        transfer: FILE,
        arrived,
        total: 100,
        speed: 0,
        left: None,
        stalled,
    };
    // All of it before a single frame, and the sender goes and comes back meanwhile.
    for event in [
        Event::Offered {
            transfer: FILE,
            from: id(0),
            contents: Contents::default(),
            words: None,
            accepted: true,
        },
        moving(0, false),
        moving(30, true),
        Event::Gone(id(0)),
        moving(100, false),
        Event::Ended {
            transfer: FILE,
            outcome: Outcome::Arrived {
                paths: vec!["/nowhere/harbour.mov".into()],
            },
        },
        peer,
    ] {
        bench.events.try_send(event).unwrap();
    }
    bench.wait(300);
    let stand = |bench: &Bench| {
        bench.view.read_with(bench.cx, |view, _| {
            assert_eq!(view.pads.iter().filter(|pad| !pad.sinking).count(), 1);
            (view.sheets.len(), view.rests.len())
        })
    };
    assert_eq!(stand(&bench), (1, 0), "it is on its way");
    bench.wait(2500);
    assert_eq!(stand(&bench), (0, 1), "and then at the shore");
}

#[gpui::test]
fn a_new_address_doesnt_undo_what_is_being_typed(cx: &mut TestAppContext) {
    let mut bench = Bench::new(1, cx);
    let me = |name: &str| {
        Event::Me(Me {
            id: id(99),
            name: name.into(),
            kind: DeviceKind::Laptop,
            folder: "/nowhere".into(),
            addresses: vec![([10, 0, 0, 7], 47800).into()],
        })
    };
    let name = bench.view.read_with(bench.cx, |view, _| view.name.clone());
    name.update(bench.cx, |field, cx| field.set_text("Sa", cx));
    bench.say(me("Sam’s MacBook Pro"));
    let text = |bench: &Bench| name.read_with(bench.cx, |field, _| field.text().to_owned());
    assert_eq!(text(&bench), "Sa");
    bench.say(me("Sam’s new Mac"));
    assert_eq!(text(&bench), "Sam’s new Mac");
}

#[gpui::test]
fn who_asks_can_be_seen_beside_or_over_the_question(cx: &mut TestAppContext) {
    for peers in [1, 2, 3] {
        let mut bench = Bench::new(peers, cx);
        bench.offer();
        let pad = bench
            .view
            .read_with(bench.cx, |view, _| view.pads[0].goal());
        let card = bench.cx.debug_bounds("card").expect("a question");
        let (left, right): (f32, f32) = (card.left().into(), card.right().into());
        let is_beside = left >= pad.spot.x + pad.radius || right <= pad.spot.x - pad.radius;
        let is_under = f32::from(card.top()) >= pad.spot.y + pad.radius;
        // Seen red: the sheet always in the middle.
        assert!(is_beside || is_under, "{peers}: {card:?} over {pad:?}");
        assert!(card.bottom() <= px(600.), "{peers}: {card:?}");
    }
}

#[gpui::test]
fn without_a_window_files_still_come(cx: &mut TestAppContext) {
    let bench = Bench::new(1, cx);
    let view = bench.view.clone();
    bench.cx.update(|window, cx| {
        view.update(cx, |view, cx| view.closed(window, cx));
        window.remove_window();
    });
    let mut hear = |event| {
        bench.events.try_send(event).unwrap();
        bench.view.update(bench.cx, |view, cx| view.hear_all(cx));
    };
    hear(Event::Offered {
        transfer: FILE,
        from: id(0),
        contents: Contents::default(),
        words: None,
        accepted: true,
    });
    hear(Event::Ended {
        transfer: FILE,
        outcome: Outcome::Arrived {
            paths: vec!["/nowhere/harbour.mov".into()],
        },
    });
    bench.view.read_with(bench.cx, |view, _| {
        assert!(view.pond.transfers().is_empty());
        assert_eq!(view.pond.received().len(), 1);
        assert_eq!(view.rests.len(), 1);
    });
}

#[gpui::test]
fn quitting_asks_only_when_something_would_break_off(cx: &mut TestAppContext) {
    let mut bench = Bench::new(1, cx);
    let quits = |bench: &mut Bench| bench.view.update(bench.cx, |view, cx| view.quit(cx));
    assert!(quits(&mut bench));
    bench.drop_file(430., 200.);
    assert!(!quits(&mut bench));
    bench.wait(300);
    assert!(
        bench
            .view
            .read_with(bench.cx, |view, _| view.card.is_some())
    );
    let asks = |bench: &Bench| bench.view.read_with(bench.cx, |view, _| view.wants_to_quit);
    bench.key("escape");
    assert!(!asks(&bench));
    // It ends by itself while the question is open.
    assert!(!quits(&mut bench) && asks(&bench));
    let transfer = bench
        .view
        .read_with(bench.cx, |view, _| view.pond.transfers()[0].id);
    bench.say(Event::Ended {
        transfer,
        outcome: Outcome::Arrived { paths: Vec::new() },
    });
    assert!(!asks(&bench));
}

#[gpui::test]
fn with_less_motion_the_water_stays_still(cx: &mut TestAppContext) {
    let mut bench = Bench::new(2, cx);
    let still = |bench: &Bench| {
        bench
            .view
            .read_with(bench.cx, |view, _| view.surface.water.is_still())
    };
    bench.cx.update(|_, cx| cx.set_reduce_motion(true));
    bench.offer();
    bench.say(Event::Gone(id(1)));
    assert!(still(&bench));
    // The control.
    bench.cx.update(|_, cx| cx.set_reduce_motion(false));
    bench.drop_file(430., 200.);
    assert!(!still(&bench));
}

#[gpui::test]
fn a_screen_reader_is_told_who_is_here_and_what_is_asked(cx: &mut TestAppContext) {
    let mut bench = Bench::new(2, cx);
    bench.cx.simulate_accessibility_activation();
    bench.cx.run_until_parked();
    let told = |bench: &mut Bench| {
        bench.wait(100);
        bench
            .cx
            .update(|window, _| window.debug_a11y_tree_json())
            .expect("what a screen reader is told")
    };
    let tree = told(&mut bench);
    for name in ["Peer 0", "Peer 1", "You, Sam’s MacBook Pro"] {
        assert!(tree.contains(name), "{name} is missing in {tree}");
    }
    bench.offer();
    let tree = told(&mut bench);
    for words in [
        "Peer 0 wants to send you harbour.mov",
        "Accept",
        "Decline",
        "Always accept from Peer 0",
        "Peer 0. Is asking you",
        "harbour.mov, on its way from Peer 0",
    ] {
        assert!(tree.contains(words), "{words} is missing in {tree}");
    }
}

#[gpui::test]
fn the_shore_never_holds_more_on_a_side_than_there_is_room_for(cx: &mut TestAppContext) {
    let mut bench = Bench::new(4, cx);
    let check = |bench: &Bench, width: f32, height: f32| {
        bench.see(|view| {
            let shown: Vec<_> = view.rests.iter().filter(|rest| !rest.hidden).collect();
            for left in [true, false] {
                let side = shown.iter().filter(|rest| rest.left == left).count();
                assert!(side <= view.room_at_shore(), "{side} at one side");
            }
            for rest in &shown {
                let at = rest.goal();
                assert!(at.x > 45. && at.x < width - 45. && at.y < height, "{at:?}");
            }
            assert_eq!(shown.last().map(|r| r.id), view.rests.last().map(|r| r.id));
            shown.len()
        })
    };
    for n in 0..12u8 {
        let place = bench.see(|view| view.pads[usize::from(n / 3 % 4)].id);
        let count =
            |bench: &Bench, left| bench.see(|v| v.rests.iter().filter(|r| r.left == left).count());
        let before = (count(&bench, true), count(&bench, false));
        bench.receive(TransferId([n + 1; 16]), place);
        // Seen red: choosing the side before the oldest is taken away, from the 8th on.
        let shown = check(&bench, 860., 600.);
        assert_eq!(shown, usize::from(n + 1).min(6));
        if before.0 < 3 && before.1 < 3 {
            let (at, left) = bench.see(|view| {
                let ends = view.ends(place, false, crate::afloat::Pad::goal);
                (ends.them.spot, view.rests.last().unwrap().left)
            });
            assert!(
                (at.x - 430.).abs() < 60. || left == (at.x < 430.),
                "{n}: it crossed your name"
            );
        }
    }
    // Seen red: files that stay where the window was.
    bench.cx.simulate_resize(size(px(520.), px(440.)));
    bench.wait(100);
    assert_eq!(check(&bench, 520., 440.), 2);
    bench.cx.simulate_resize(size(px(860.), px(600.)));
    bench.wait(100);
    assert_eq!(check(&bench, 860., 600.), 6);
}

#[gpui::test]
fn why_it_failed_is_told_when_its_sheet_is_home(cx: &mut TestAppContext) {
    let mut bench = Bench::new(2, cx);
    let to = bench.see(|view| view.pads[0].goal().spot);
    bench.drop_file(to.x, to.y);
    let transfer = bench.see(|view| view.pond.transfers()[0].id);
    let moving = |arrived| Event::Moving {
        transfer,
        arrived,
        total: 100,
        speed: 10,
        left: None,
        stalled: false,
    };
    bench.say(moving(50));
    bench.wait(3000);
    let failure = Failure::NoRoom { needed: 9, free: 1 };
    bench.say(Event::Ended {
        transfer,
        outcome: Outcome::Failed(failure),
    });
    let mut frames = 0;
    while bench.see(|view| !view.sheets.is_empty()) {
        // Seen red: saying it at once, over the sheet that turns round.
        assert!(bench.see(|view| view.slip.now().is_none()));
        assert_eq!(
            bench.see(|view| view.pads[0].said.0.clone()),
            "Not enough room"
        );
        bench.wait(16);
        frames += 1;
        assert!(frames < 150, "it never comes home");
    }
    assert!(frames > 30, "it drifts");
    bench.wait(500);
    let told = bench.see(|view| {
        view.slip
            .now()
            .map(|(slip, open)| (slip.title.clone(), open))
    });
    assert_eq!(told, Some(("Not enough room on Peer 0".into(), 1.)));
}

#[gpui::test]
fn a_dropped_file_sinks_where_it_fell_and_comes_up_at_your_pad(cx: &mut TestAppContext) {
    for still in [false, true] {
        let mut bench = Bench::new(2, cx);
        bench.cx.update(|_, cx| cx.set_reduce_motion(still));
        let to = bench.see(|view| view.pads[0].goal().spot);
        bench.drop_file(to.x, to.y);
        let mut seen = bench.sheet();
        for _ in 0..60 {
            bench.wait(16);
            seen.extend(bench.sheet());
        }
        let home = seen.last().unwrap().0;
        assert!(home.distance(to) > 150.);
        for (at, open) in seen.iter().filter(|(_, open)| *open > 0.01) {
            // Seen red: sliding back over the water, as what is refused does.
            let is_there = at.distance(to) < 1. || at.distance(home) < 1.;
            assert!(is_there, "{at:?} between {to:?} and {home:?}, {open}");
        }
        bench.cx.update(|_, cx| cx.set_reduce_motion(false));
    }
}

#[gpui::test]
fn the_slip_that_stops_a_file_comes_only_when_it_is_meant(cx: &mut TestAppContext) {
    let mut bench = Bench::new(2, cx);
    let to = bench.see(|view| view.pads[0].goal().spot);
    bench.point(to.x, to.y);
    bench.drop_file(to.x, to.y);
    for _ in 0..40 {
        // Seen red: over the name of who got it, as soon as it is let go.
        assert_eq!(bench.cx.debug_bounds("tag"), None);
        bench.wait(16);
    }
    let home = bench.sheet()[0].0;
    bench.point(home.x, home.y);
    let uncounted = bench.cx.debug_bounds("tag").expect("a way to stop it");
    let transfer = bench.see(|view| view.pond.transfers()[0].id);
    bench.say(Event::Sending {
        transfer,
        to: id(0),
        contents: Contents {
            names: vec!["harbour.mov".into()],
            items: 1,
            files: 1,
            folders: 0,
            bytes: 100,
        },
    });
    // Its size is told once it is known, and "0 bytes" never.
    let counted = bench.cx.debug_bounds("tag").unwrap();
    assert!(counted.size.height > uncounted.size.height);
    bench.point(5., 100.);
    bench.wait(300);
    assert_eq!(bench.cx.debug_bounds("tag"), None);
}

#[gpui::test]
fn a_file_can_be_stopped_with_the_pointer(cx: &mut TestAppContext) {
    let mut bench = Bench::new(2, cx);
    let transfer = bench.send();
    let home = bench.sheet()[0].0;
    // Straight there, or in a curve that leaves the sheet over its top.
    for over in [None, Some(Spot::new(home.x + 24., home.y - 50.))] {
        bench.point(home.x, home.y);
        bench.wait(300);
        let stop = bench.middle_of("stop");
        if let Some(over) = over {
            bench.glide(over);
            // Seen red: a slip that begins to go on the way.
            assert_eq!(bench.see(|view| view.sheets[0].tag.strength()), 1.);
        }
        bench.glide(stop);
        // Seen red: a slip that goes as soon as the pointer leaves the sheet for it.
        bench.wait(1000);
        assert_eq!(bench.middle_of("stop"), stop);
        bench.click();
        assert_eq!(bench.commands(), [Command::Cancel { transfer }]);
        bench.point(5., 100.);
        bench.wait(300);
        assert_eq!(
            bench.cx.debug_bounds("tag"),
            None,
            "it goes with the pointer"
        );
        bench.wait(9000);
        assert_eq!(bench.wait(500), 0, "a slip that is gone asks for no frames");
    }
}

#[gpui::test]
fn stop_holds_still_for_the_pointer_while_its_sheet_goes_on(cx: &mut TestAppContext) {
    let mut bench = Bench::new(2, cx);
    let transfer = bench.send();
    let home = bench.sheet()[0].0;
    bench.point(home.x, home.y);
    let stop = bench.middle_of("stop");
    bench.glide(stop);
    bench.say(Event::Moving {
        transfer,
        arrived: 50,
        total: 100,
        speed: 10,
        left: None,
        stalled: false,
    });
    bench.wait(1200);
    let sheet = bench.sheet()[0].0;
    assert!(sheet.distance(home) > 40.);
    // Seen red: a button that runs away from under the pointer.
    assert_eq!(bench.middle_of("stop"), stop);
    // Back on the sheet, the slip is beside it again.
    bench.point(sheet.x, sheet.y);
    bench.wait(600);
    let beside = bench.middle_of("tag");
    assert!((beside.x - sheet.x).abs() < 125., "{beside:?} at {sheet:?}");
    assert!((beside.y - sheet.y).abs() < 12., "{beside:?} at {sheet:?}");
}

#[gpui::test]
fn in_a_pile_the_slip_lies_over_the_others_on_the_side_with_fewer(cx: &mut TestAppContext) {
    let mut bench = Bench::new(3, cx);
    for _ in 0..10 {
        bench.send();
    }
    let sheets = bench.sheets();
    let (left, right) = sheets
        .iter()
        .fold((900f32, 0f32), |(l, r), (_, at)| (l.min(at.x), r.max(at.x)));
    let mut crossed = 0;
    for (id, at) in &sheets {
        bench.point(5., 100.);
        bench.wait(400);
        bench.point(at.x, at.y);
        bench.wait(300);
        let shown = |bench: &Bench| bench.see(|view| view.tagged.as_ref().map(|t| t.id));
        // Only the topmost of a pile can be pointed at.
        if shown(&bench) != Some(*id) {
            continue;
        }
        let slip = bench.cx.debug_bounds("tag").expect("a way to stop it");
        let (left_edge, top) = (f32::from(slip.left()), f32::from(slip.top()));
        let (right_edge, bottom) = (f32::from(slip.right()), f32::from(slip.bottom()));
        // Where the slip lies on another sheet.
        let covered: Vec<Spot> = sheets
            .iter()
            .map(|(_, other)| {
                let x = other.x.clamp(left_edge + 8., right_edge - 8.);
                (*other, Spot::new(x, other.y.clamp(top + 3., bottom - 3.)))
            })
            .filter(|(other, on)| (other.x - on.x).abs() < 20. && (other.y - on.y).abs() < 25.)
            .map(|(_, on)| on)
            .collect();
        if at.x == left || at.x == right {
            // Seen red: always to the right, over all the others.
            assert!(covered.is_empty(), "{at:?}");
        }
        for on in covered {
            bench.glide(on);
            bench.wait(500);
            // Seen red: the sheet that lies there brings up its own slip.
            assert_eq!(shown(&bench), Some(*id));
            // Seen red: what lies under the slip feels the pointer through it.
            assert!(bench.see(|view| view.sheets.iter().all(|s| s.hovered.is_none())));
            crossed += 1;
        }
        let stop = bench.middle_of("stop");
        bench.glide(stop);
        bench.wait(500);
        bench.click();
        assert_eq!(bench.commands(), [Command::Cancel { transfer: *id }]);
    }
    assert!(crossed > 0, "no slip had to lie over another sheet");
}

#[gpui::test]
fn keys_still_work_after_a_file_was_stopped_with_them(cx: &mut TestAppContext) {
    let mut bench = Bench::new(2, cx);
    let transfer = bench.send();
    let (sheet, stop) = bench.see(|view| {
        let sheet = &view.sheets[0];
        (sheet.focus.clone(), sheet.stop.clone())
    });
    bench.cx.update(|window, cx| window.focus(&sheet, cx));
    bench.wait(100);
    bench.key("tab");
    assert!(bench.cx.update(|window, _| stop.is_focused(window)));
    bench.key("enter");
    assert_eq!(bench.commands(), [Command::Cancel { transfer }]);
    bench.say(Event::Ended {
        transfer,
        outcome: Outcome::Cancelled { by_us: true },
    });
    bench.wait(3000);
    assert!(bench.see(|view| view.sheets.is_empty()));
    // Seen red: the focus on a button that isn't there any more, where no key is heard.
    bench.key(crate::actions::main_key!(","));
    assert!(bench.see(|view| view.settings_open));
}

#[gpui::test]
fn a_sheet_that_comes_by_under_a_pointer_at_rest_shows_no_slip(cx: &mut TestAppContext) {
    let mut bench = Bench::new(1, cx);
    let from = id(0);
    let middle = bench.see(|view| {
        let ends = view.ends(from, false, crate::afloat::Pad::goal);
        ends.way(ends.choose(&[], &[], &[])).at(0.5)
    });
    bench.point(middle.x, middle.y);
    bench.wait(1000);
    bench.say(Event::Offered {
        transfer: FILE,
        from,
        contents: Contents::default(),
        words: None,
        accepted: true,
    });
    bench.say(Event::Moving {
        transfer: FILE,
        arrived: 98,
        total: 100,
        speed: 10,
        left: None,
        stalled: false,
    });
    let mut was_under = false;
    for _ in 0..120 {
        was_under |= bench.see(|view| view.sheets[0].hovered.is_some());
        assert_eq!(bench.cx.debug_bounds("tag"), None);
        bench.wait(16);
    }
    assert!(was_under && bench.see(|view| view.sheets[0].hovered.is_none()));
}

#[gpui::test]
fn what_waits_lies_beside_the_question_who_it_is_for(cx: &mut TestAppContext) {
    let mut bench = Bench::new(3, cx);
    // Right where the question will be.
    let at = bench.see(|view| crate::layout::words_over_you(view.size.0, view.size.1));
    bench.drop_file(at.x, at.y);
    assert!(bench.sent_to().is_empty());
    bench.wait(1500);
    let slip = bench.cx.debug_bounds("slip").expect("the question");
    let lies = bench.see(|view| view.waiting.as_ref().unwrap().at());
    let over = f32::from(slip.top()) - (lies.y + 25.);
    let under = lies.y - 25. - f32::from(slip.bottom());
    let left = f32::from(slip.left()) - (lies.x + 20.);
    let right = lies.x - 20. - f32::from(slip.right());
    // Seen red: the file under the paper.
    let clear = over.max(under).max(left).max(right);
    assert!(clear > 4., "{lies:?} at {slip:?}");
    for pad in bench.see(|view| view.pads.iter().map(|p| p.goal()).collect::<Vec<_>>()) {
        assert!(lies.distance(pad.spot) > pad.radius + 20.);
    }
}

#[gpui::test]
fn with_less_motion_a_sheet_is_never_seen_to_jump(cx: &mut TestAppContext) {
    let mut bench = Bench::new(2, cx);
    bench.cx.update(|_, cx| cx.set_reduce_motion(true));
    bench.say(Event::Offered {
        transfer: FILE,
        from: id(0),
        contents: Contents::default(),
        words: None,
        accepted: true,
    });
    bench.wait(600);
    bench.say(Event::Moving {
        transfer: FILE,
        arrived: 40,
        total: 100,
        speed: 10,
        left: None,
        stalled: false,
    });
    let mut seen = vec![bench.sheet()[0]];
    for frame in 0..80 {
        if frame == 40 {
            bench
                .events
                .try_send(Event::Ended {
                    transfer: FILE,
                    outcome: Outcome::Arrived {
                        paths: vec!["/nowhere/harbour.mov".into()],
                    },
                })
                .unwrap();
        }
        bench.wait(16);
        if bench.see(|view| !view.sheets.is_empty()) {
            seen.push(bench.sheet()[0]);
        }
    }
    let mut places = 1;
    for pair in seen.windows(2) {
        if pair[0].0.distance(pair[1].0) > 5. {
            places += 1;
            // Seen red: in the middle of the way at once, in full strength.
            assert!(pair[0].1 < 0.15 && pair[1].1 < 0.15, "{pair:?}");
        }
    }
    assert!(places >= 2);
    bench.wait(600);
    assert_eq!(bench.see(|view| view.rests[0].strength()), 1.);
}

#[gpui::test]
fn when_the_other_pond_was_restarted_the_sheet_is_home_until_the_next_yes(cx: &mut TestAppContext) {
    let mut bench = Bench::new(1, cx);
    for less_motion in [false, true] {
        bench.cx.update(|_, cx| cx.set_reduce_motion(less_motion));
        let file = bench.send();
        let asks = || Event::Sending {
            transfer: file,
            to: id(0),
            contents: Contents {
                bytes: 100,
                ..Default::default()
            },
        };
        let home = bench.sheet()[0].0;
        bench.say(asks());
        let moving = |arrived| Event::Moving {
            transfer: file,
            arrived,
            total: 100,
            speed: 10,
            left: None,
            stalled: false,
        };
        bench.say(moving(60));
        bench.wait(3000);
        assert!(bench.sheet()[0].0.distance(home) > 50.);
        bench.say(asks());
        let mut last = bench.sheet()[0];
        for _ in 0..200 {
            bench.wait(16);
            let now = bench.sheet()[0];
            // It drifts, or with less motion can't be seen while it changes places.
            assert!(now.0.distance(last.0) < 8. || (last.1 < 0.15 && now.1 < 0.15));
            last = now;
        }
        assert!(last.0.distance(home) < 1., "less motion: {less_motion}");
        assert_eq!(last.1, 1.);
        bench.say(moving(30));
        bench.wait(3000);
        assert!(bench.sheet()[0].0.distance(home) > 20., "and out again");
        bench.say(Event::Ended {
            transfer: file,
            outcome: Outcome::Arrived { paths: Vec::new() },
        });
        bench.wait(6000);
    }
}

#[gpui::test]
fn the_water_says_how_to_send_until_it_was_done_once(cx: &mut TestAppContext) {
    let mut bench = Bench::new(3, cx);
    let hint = |bench: &Bench| bench.see(|view| view.hint.now().map(|(text, _)| text.clone()));
    let how = "Drop a file on somebody, or click them to choose one";
    assert_eq!(hint(&bench).as_deref(), Some(how));
    let position = point(px(30.), px(400.));
    let paths = ExternalPaths(["/nowhere/harbour.mov".into()].into_iter().collect());
    let entered = FileDropEvent::Entered { position, paths };
    bench.event(PlatformInput::FileDrop(entered));
    bench.wait(500);
    assert_eq!(hint(&bench).as_deref(), Some("Hold it over somebody"));
    let to = bench.see(|view| view.pads[0].goal().spot);
    bench.drop_file(to.x, to.y);
    bench.wait(500);
    assert_eq!(hint(&bench), None);
    let transfer = bench.see(|view| view.pond.transfers()[0].id);
    bench.say(Event::Ended {
        transfer,
        outcome: Outcome::Arrived { paths: Vec::new() },
    });
    bench.wait(4000);
    assert_eq!(hint(&bench), None, "now they know");
    // And a pad says what it is good for to whoever points at it, on the leaf and not beside it.
    let pad = bench.see(|view| view.pads[1].goal());
    let says = |bench: &Bench| bench.see(|view| view.pads[1].saying().0 > 0.5);
    let corner = pad.radius * 0.9;
    bench.point(pad.spot.x - corner, pad.spot.y - corner);
    bench.wait(200);
    assert!(!says(&bench));
    bench.point(pad.spot.x, pad.spot.y);
    bench.wait(200);
    assert!(says(&bench));
    assert_eq!(
        bench.see(|view| view.pads[1].said.0.clone()),
        "Click to send a file"
    );
}

#[gpui::test]
fn how_to_send_isnt_told_again_until_what_came_has_landed(cx: &mut TestAppContext) {
    for still in [false, true] {
        let mut bench = Bench::new(3, cx);
        bench.cx.update(|_, cx| cx.set_reduce_motion(still));
        let hint = |bench: &Bench| bench.see(|view| view.hint.now().is_some());
        assert!(hint(&bench));
        bench.say(Event::Offered {
            transfer: FILE,
            from: id(0),
            contents: Contents::default(),
            words: None,
            accepted: true,
        });
        // Until the words have gone.
        bench.wait(300);
        bench.say(Event::Ended {
            transfer: FILE,
            outcome: Outcome::Arrived {
                paths: vec!["/nowhere/harbour.mov".into()],
            },
        });
        while bench.see(|view| !view.sheets.is_empty()) {
            bench.wait(16);
        }
        for _ in 0..80 {
            // Seen red: the words under the sheet that lands, and under its rings.
            assert!(!hint(&bench));
            bench.wait(16);
        }
        // It comes back by itself, also when no frame is drawn any more until then.
        let comes = bench.see(|view| view.alarm.as_ref().map(|(at, _)| *at));
        assert!(comes.is_some_and(|at| at < clock::now() + Duration::from_millis(400)));
        bench.wait(1000);
        assert!(hint(&bench));
        bench.cx.update(|_, cx| cx.set_reduce_motion(false));
    }
}

#[cfg(target_os = "macos")]
#[gpui::test]
fn what_keeps_the_others_away_can_be_changed_with_one_button(cx: &mut TestAppContext) {
    let mut bench = Bench::new(0, cx);
    bench.say(Event::Trouble(Trouble::Offline));
    bench.wait(500);
    bench.key("tab tab enter");
    assert_eq!(
        bench.cx.opened_url(),
        None,
        "there is no button for a cable"
    );
    bench.key("escape escape");
    for (trouble, page) in [
        (Trouble::CantLook, "Privacy_LocalNetwork"),
        (Trouble::Walled, "Firewall"),
    ] {
        bench.say(Event::Trouble(trouble));
        bench.wait(500);
        let focus = bench.see(|view| view.handles.remedy.clone());
        bench.cx.update(|window, cx| window.focus(&focus, cx));
        bench.key("enter");
        let opened = bench.cx.opened_url().unwrap_or_default();
        assert!(opened.starts_with("x-apple.systempreferences:"), "{opened}");
        assert!(opened.ends_with(page), "{opened}");
    }
}

#[cfg(windows)]
#[gpui::test]
fn the_firewall_can_be_opened_with_one_button(cx: &mut TestAppContext) {
    let mut bench = Bench::new(0, cx);
    bench.say(Event::Trouble(Trouble::Walled));
    bench.wait(500);
    let focus = bench.see(|view| view.handles.remedy.clone());
    bench.cx.update(|window, cx| window.focus(&focus, cx));
    bench.key("enter");
    let opened = bench.cx.opened_url();
    assert_eq!(opened.as_deref(), Some("windowsdefender://network/"));
}

#[cfg(windows)]
#[gpui::test]
fn the_buttons_of_the_window_are_in_its_corner_and_over_everything(cx: &mut TestAppContext) {
    let mut bench = Bench::new(12, cx);
    bench.cx.simulate_resize(size(px(520.), px(440.)));
    bench.offer();
    let mut right = px(520.);
    for name in ["Close", "Maximize", "Minimize"] {
        let bounds = bench.cx.debug_bounds(name).unwrap();
        assert_eq!((bounds.right(), bounds.top()), (right, px(0.)), "{name}");
        assert_eq!(bounds.size, size(px(46.), px(32.)), "{name}");
        right = bounds.left();
    }
    let handle = bench.cx.debug_bounds("caption").unwrap();
    assert_eq!(handle.size, size(px(520.), px(32.)));
}

/// Nothing would show that Pond is still there, so its window is all there is.
#[cfg(not(target_os = "macos"))]
#[gpui::test]
fn closing_the_window_is_quitting_and_asks_like_it(cx: &mut TestAppContext) {
    let mut bench = Bench::new(1, cx);
    let view = bench.view.clone();
    bench.cx.update(|_, cx| {
        cx.on_action(move |_: &actions::Quit, cx| {
            view.update(cx, |view, cx| view.quit(cx));
        });
    });
    bench.drop_file(430., 200.);
    bench.wait(300);
    bench.key("ctrl-w");
    assert!(bench.see(|view| view.wants_to_quit && view.window().is_some()));
}

#[gpui::test]
fn the_switch_ends_where_the_column_does_and_its_knob_glides(cx: &mut TestAppContext) {
    let mut bench = Bench::new(1, cx);
    bench
        .view
        .update(bench.cx, |view, cx| view.toggle_settings(cx));
    bench.wait(600);
    let card = bench.cx.debug_bounds("card").unwrap();
    let switch = bench.cx.debug_bounds("switch").unwrap();
    // Seen red: a line of words that pushes it out.
    assert_eq!(switch.right(), card.right() - px(22.));
    let knob = |bench: &mut Bench| f32::from(bench.cx.debug_bounds("knob").unwrap().left());
    let on = knob(&mut bench);
    bench
        .view
        .update(bench.cx, |view, cx| view.toggle_sound(cx));
    bench.wait(32);
    let between = knob(&mut bench);
    bench.wait(400);
    let off = knob(&mut bench);
    assert_eq!(on - off, 16.);
    assert!(
        between < on - 1. && between > off + 1.,
        "{on}, {between}, {off}"
    );
}

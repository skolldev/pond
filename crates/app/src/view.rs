//! The window: what it holds, what it does when something happens, and how a frame's worth of time
//! passes on it. What it looks like is in `scene.rs` and `cards.rs`.

use std::path::PathBuf;
use std::time::Duration;

use gpui::{
    App, AppContext, Bounds, ClipboardEntry, Context, Entity, FocusHandle, Focusable,
    PathPromptOptions, Pixels, SystemNotification, SystemNotificationAction, Task, Window,
    WindowHandle,
};
use pond_core::api::{Answer, Command, Direction, Event, Link, Outcome, PeerId, TransferId};
use pond_water::{Look, Mood};

use crate::afloat::{Pad, Rest, Sheet};
use crate::cards::{Ask, Card};
use crate::clock::{self, Moment};
use crate::field::{Field, FieldEvent};
use crate::flow::Afloat;
use crate::layout::{self, Place, Spot};
use crate::motion::{AFLOAT, OPEN, QUICK, Spring, Told};
use crate::pond::{Happening, Pond, Stage};
use crate::route::{Other, Route};
use crate::settings::Settings;
use crate::sound::{Drop, Sounds};
use crate::surface::Surface;
use crate::tag::Tagged;
use crate::words;

/// How long a message stays by itself.
pub const NOTE_STAYS: Duration = Duration::from_secs(12);
/// The longest that word of a failure waits for its sheet to come home.
const HOME_BY: Duration = Duration::from_millis(2400);

/// Files held over the water from outside.
pub struct Held {
    paths: Vec<PathBuf>,
    pub at: Spot,
    /// Who gets them if they are let go now.
    pub target: Option<PeerId>,
}

/// Files that lie on the water and wait for the user to say who gets them.
pub struct Waiting {
    pub paths: Vec<PathBuf>,
    pub x: Spring,
    pub y: Spring,
}

impl Waiting {
    fn new(paths: Vec<PathBuf>, at: Spot) -> Self {
        Self {
            paths,
            x: Spring::at(at.x, AFLOAT),
            y: Spring::at(at.y, AFLOAT),
        }
    }

    pub fn at(&self) -> Spot {
        Spot::new(self.x.value(), self.y.value())
    }

    pub fn goal(&self) -> Spot {
        Spot::new(self.x.goal(), self.y.goal())
    }
}

/// One message on a slip of paper: what happened, and what to do about it.
#[derive(Clone, Debug, PartialEq)]
pub struct Note {
    pub title: String,
    pub detail: String,
    /// What can be sent again.
    pub again: Option<(PeerId, Vec<PathBuf>)>,
    pub until: Moment,
}

/// What stands on the slip over your own pad.
#[derive(Clone, Debug, PartialEq)]
pub struct Slip {
    pub title: String,
    pub detail: String,
    pub again: Option<(PeerId, Vec<PathBuf>)>,
}

/// What has the keyboard's attention besides pads and sheets.
pub struct Handles {
    /// The water itself, where the focus is when it is nowhere else.
    pub root: FocusHandle,
    pub card: FocusHandle,
    pub accept: FocusHandle,
    pub decline: FocusHandle,
    pub always: FocusHandle,
    pub folder: FocusHandle,
    pub sound: FocusHandle,
    pub visit: FocusHandle,
    pub copy: FocusHandle,
    pub again: FocusHandle,
    pub put_away: FocusHandle,
    pub remedy: FocusHandle,
}

pub struct PondView {
    link: Link,
    pub pond: Pond,
    pub settings: Settings,
    sounds: Sounds,
    pub surface: Surface,
    pub mood: Mood,
    pub size: (f32, f32),
    pub pads: Vec<Pad>,
    pub mine: Option<Pad>,
    pub sheets: Vec<Sheet>,
    /// Which of them shows the slip that stops it.
    pub tagged: Option<Tagged>,
    pub rests: Vec<Rest>,
    pub held: Option<Held>,
    pub waiting: Option<Waiting>,
    pub hovered: Option<PeerId>,
    pub hovers_mine: bool,
    pub card: Option<Card>,
    /// The card before this one, which is still going.
    pub going: Option<Card>,
    pub settings_open: bool,
    pub wants_to_quit: bool,
    leaving: bool,
    pub always: bool,
    pub copied: Option<Moment>,
    /// The address that is being tried.
    pub visiting: Option<String>,
    /// That nobody was at the address that was tried.
    pub unanswered: Option<String>,
    /// Why the engine didn't start, if it didn't.
    pub broken: Option<String>,
    pub note: Option<Note>,
    /// Why a file didn't make it, until its sheet is home, or until then at the latest.
    pub homing: Option<(TransferId, Note, Moment)>,
    pub slip: Told<Slip>,
    /// What can be done here, written on the water.
    pub hint: Told<String>,
    /// When what crossed the water has landed, and its rings have gone by.
    pub quiet_from: Moment,
    /// Where the knob of the switch for sound is, from 0 to 1.
    pub knob: Spring,
    /// When the pointer last moved.
    pub moved: Moment,
    /// Where it is.
    pub pointer: Spot,
    /// How much there is to see of what the open water says while nobody is here.
    pub welcome: Spring,
    pub handles: Handles,
    pub name: Entity<Field>,
    pub address: Entity<Field>,
    /// When the last frame was, if it asked for this one.
    pub last: Option<Moment>,
    pub looked: Moment,
    pub new_since: Option<Moment>,
    pub alarm: Option<(Moment, Task<()>)>,
    window: Option<WindowHandle<PondView>>,
    pub shadows_of: Vec<[i32; 5]>,
    pub files_were: Vec<Afloat>,
}

impl Focusable for PondView {
    fn focus_handle(&self, _: &App) -> FocusHandle {
        self.handles.root.clone()
    }
}

impl PondView {
    pub fn new(link: Link, settings: Settings, cx: &mut Context<Self>) -> Self {
        let name = cx.new(|cx| Field::new("Name of this computer", "A name others will know", cx));
        let address = cx.new(|cx| Field::new("Address of another computer", "192.168.1.20", cx));
        cx.subscribe(&name, |this, _, event, cx| match event {
            FieldEvent::Submitted | FieldEvent::Left => this.rename(cx),
        })
        .detach();
        cx.subscribe(&address, |this, _, event, cx| {
            if matches!(event, FieldEvent::Submitted) {
                this.visit(cx);
            }
        })
        .detach();
        let handle = || cx.focus_handle();
        let handles = Handles {
            root: handle(),
            card: handle(),
            accept: handle(),
            decline: handle(),
            always: handle(),
            folder: handle(),
            sound: handle(),
            visit: handle(),
            copy: handle(),
            again: handle(),
            put_away: handle(),
            remedy: handle(),
        };
        let knob = Spring::at(if settings.sound { 1. } else { 0. }, QUICK);
        Self {
            link,
            pond: Pond::default(),
            settings,
            sounds: Sounds::default(),
            surface: Surface::new(1., 1., Mood::Day),
            mood: Mood::Day,
            size: (0., 0.),
            pads: Vec::new(),
            mine: None,
            sheets: Vec::new(),
            tagged: None,
            rests: Vec::new(),
            held: None,
            waiting: None,
            hovered: None,
            hovers_mine: false,
            card: None,
            going: None,
            settings_open: false,
            wants_to_quit: false,
            leaving: false,
            always: false,
            copied: None,
            visiting: None,
            unanswered: None,
            broken: None,
            note: None,
            homing: None,
            slip: Told::default(),
            hint: Told::default(),
            quiet_from: Moment::ZERO,
            knob,
            moved: Moment::ZERO,
            pointer: Spot::default(),
            welcome: Spring::at(0., OPEN),
            handles,
            name,
            address,
            last: None,
            looked: clock::now(),
            new_since: None,
            alarm: None,
            window: None,
            shadows_of: Vec::new(),
            files_were: Vec::new(),
        }
    }

    /// Hears the engine from now on, with or without a window.
    pub fn listen(&self, cx: &mut Context<Self>) {
        let events = self.link.events.clone();
        cx.spawn(async move |this, cx| {
            while let Ok(event) = events.recv().await {
                if this.update(cx, |this, cx| this.hear(event, cx)).is_err() {
                    break;
                }
            }
        })
        .detach();
    }

    /// Hears what there is now, for a script whose time stands still in between.
    #[cfg(any(test, feature = "pictures"))]
    pub fn hear_all(&mut self, cx: &mut Context<Self>) {
        while let Ok(event) = self.link.events.try_recv() {
            self.hear(event, cx);
        }
    }

    /// Whether the engine has stopped and said everything.
    pub fn gone(&self) -> impl Fn() -> bool + 'static {
        let events = self.link.events.clone();
        move || events.is_closed() && events.is_empty()
    }

    /// Tells the engine to stop. False if that was done before.
    pub fn leave(&mut self) -> bool {
        self.order(Command::Leave);
        !std::mem::replace(&mut self.leaving, true)
    }

    pub fn order(&self, command: Command) {
        let _ = self.link.commands.try_send(command);
    }

    /// The window is open, for the first time or again.
    pub fn opened(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.window = window.window_handle().downcast();
        self.last = None;
        window.focus(&self.handles.root, cx);
        for field in [&self.name, &self.address] {
            field.update(cx, |field, cx| field.watch_focus(window, cx));
        }
        // The keyboard may be on something that goes: a file that is there, or somebody who leaves.
        // Without this no key would be heard after that.
        cx.on_focus_lost(window, |this, window, cx| {
            window.focus(&this.handles.root, cx);
        })
        .detach();
        cx.observe_window_appearance(window, |_, _, cx| cx.notify())
            .detach();
        cx.observe_window_activation(window, |this, window, cx| {
            if window.is_window_active() {
                crate::motion::follow_system(cx);
            }
            this.last = None;
            cx.notify();
        })
        .detach();
    }

    pub fn window(&self) -> Option<WindowHandle<Self>> {
        self.window
    }

    /// The window goes, and Pond stays: whatever moved is where it belongs at once.
    pub fn closed(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        // Not those of a window that fills the screen, or that is minimized.
        self.keep_bounds(window.window_bounds().get_bounds());
        self.window = None;
        self.surface.release(window);
        for pad in self.pads.iter_mut().chain(&mut self.mine) {
            pad.release(window);
        }
        self.held = None;
        self.settings_open = false;
        self.tell_homing();
        self.settle_unseen(cx);
    }

    pub fn keep_bounds(&mut self, bounds: Bounds<Pixels>) {
        self.settings.window = Some(bounds);
        self.settings.save();
    }

    /// Whether the user looks at the window now.
    pub fn is_in_front(&self, cx: &mut App) -> bool {
        self.window
            .is_some_and(|window| window.is_active(cx).unwrap_or(false))
    }

    pub fn still(cx: &App) -> bool {
        cx.reduce_motion()
    }

    // What happens.

    fn hear(&mut self, event: Event, cx: &mut Context<Self>) {
        // It also comes when only an address is new, and then what is being typed stays.
        if let Event::Me(me) = &event
            && self.pond.me.as_ref().map(|me| &me.name) != Some(&me.name)
        {
            let name = me.name.clone();
            self.name.update(cx, |field, cx| field.set_text(name, cx));
        }
        if let Event::Peer(_) = &event
            && self.visiting.take().is_some()
        {
            // Out of the way, so that who came can be seen.
            self.settings_open = false;
            self.address.update(cx, |field, cx| field.set_text("", cx));
        }
        let happening = self.pond.hear(event);
        if self.pond.under_way() == 0 {
            // The question has answered itself, and mustn't come back with the next file.
            self.wants_to_quit = false;
        }
        match happening {
            Some(Happening::Came(id)) => self.came(id, cx),
            Some(Happening::Left(id)) => self.left(id),
            Some(Happening::Asked(id)) => {
                self.float(id, None, cx);
                self.always = false;
                self.sound(Drop::Asks);
                self.tell_of_offer(id, cx);
            }
            Some(Happening::Coming(id) | Happening::Going(id)) => self.float(id, None, cx),
            Some(Happening::Over(id)) => self.over(id, cx),
            Some(Happening::NotFound(address)) => {
                self.visiting = None;
                let title = format!("Nobody answered at {address}");
                // Told where it was asked for, if that is still open.
                if self.settings_open {
                    self.unanswered = Some(title);
                } else {
                    let detail = "Check the address, and that Pond is open there.".into();
                    self.say(title, detail, None);
                }
            }
            Some(Happening::Trouble) | None => {}
        }
        if self.window.is_none() {
            self.settle_unseen(cx);
        }
        cx.notify();
    }

    fn came(&mut self, id: PeerId, cx: &mut Context<Self>) {
        if let Some(pad) = self.pads.iter_mut().find(|pad| pad.id == id) {
            pad.rise();
            self.aim();
        } else {
            let look = Look::of(&id.0);
            // Its place is worked out with everybody else's, right after.
            let place = Place {
                spot: Spot::default(),
                radius: 0.,
            };
            self.pads.push(Pad::new(id, look, place, cx));
            self.arrange(Some(id));
        }
        if let Some(pad) = self.pads.iter().find(|pad| pad.id == id) {
            let Place { spot, radius } = pad.goal();
            self.drop(spot, radius * 0.22, 0.30, cx);
        }
    }

    pub fn left(&mut self, id: PeerId) {
        if let Some(pad) = self.pads.iter_mut().find(|pad| pad.id == id) {
            pad.sink();
        }
        if self.hovered == Some(id) {
            self.hovered = None;
        }
        self.arrange(None);
    }

    /// Gives a transfer its sheet, beside the others between the same two. It was let go at `from`,
    /// or else comes up where its way starts.
    fn float(&mut self, id: TransferId, from: Option<Spot>, cx: &mut Context<Self>) {
        let Some(transfer) = self.pond.transfer(id) else {
            return;
        };
        let with = transfer.with;
        let taken: Vec<Route> = self
            .sheets
            .iter()
            .filter(|sheet| {
                self.pond
                    .transfer(sheet.id)
                    .is_some_and(|other| other.with == with)
            })
            .map(Sheet::route)
            .collect();
        let ends = self.ends(with, transfer.sending(), Pad::goal);
        let sheets: Vec<Other> = self
            .sheets
            .iter()
            .filter_map(|sheet| {
                let transfer = self.pond.transfer(sheet.id)?;
                let ends = self.ends(transfer.with, transfer.sending(), Pad::goal);
                Some(ends.told(&ends.way(sheet.route())))
            })
            .collect();
        let route = ends.choose(&taken, &sheets, &self.others(with));
        let mut sheet = Sheet::new(id, route, cx);
        match from {
            Some(from) => sheet.fell_at(from),
            None => self.drop(ends.way(route).at(0.), 7., 0.16, cx),
        }
        self.sheets.push(sheet);
    }

    fn over(&mut self, id: TransferId, cx: &mut Context<Self>) {
        let front = self.is_in_front(cx);
        let Some(transfer) = self.pond.transfer(id) else {
            return;
        };
        let Stage::Over(outcome) = transfer.stage.clone() else {
            return;
        };
        let transfer = transfer.clone();
        let name = self.pond.name(transfer.with).to_owned();
        if let Some((title, detail)) = words::ended(&outcome, transfer.direction, &name) {
            let again = Some((transfer.with, transfer.paths.clone()))
                .filter(|(_, paths)| !paths.is_empty())
                .filter(|_| outcome != Outcome::Declined);
            let sheet = self.window.is_some() && self.sheets.iter().any(|sheet| sheet.id == id);
            if sheet {
                // First its sheet turns round and comes home. The words would lie on top of it.
                self.tell_homing();
                let until = clock::now();
                let note = Note {
                    title,
                    detail,
                    again,
                    until,
                };
                self.homing = Some((id, note, until + HOME_BY));
            } else {
                self.say(title, detail, again);
            }
        }
        let came = transfer.direction == Direction::Receiving;
        if came && matches!(outcome, Outcome::Arrived { .. }) && !front {
            let title = format!("{} is here", words::what(&transfer.contents));
            notify(
                id,
                sentence(&title),
                format!("From {}", words::person(&name)),
                Vec::new(),
                cx,
            );
        } else if came {
            cx.dismiss_system_notification(&tag(id)).detach();
        }
    }

    fn tell_of_offer(&self, id: TransferId, cx: &mut Context<Self>) {
        if self.is_in_front(cx) {
            return;
        }
        let Some(transfer) = self.pond.transfer(id) else {
            return;
        };
        let who = words::person(self.pond.name(transfer.with));
        let title = format!(
            "{who} wants to send you {}",
            words::what(&transfer.contents)
        );
        let mut detail = words::how_much(&transfer.contents);
        let mut actions = Vec::new();
        // On first contact the words have to be compared, so the answer is given in the window.
        if let Some(words) = &transfer.words {
            detail = format!("{detail}. The two words are “{words}”.");
        } else {
            for (id, label) in [("accept", "Accept"), ("decline", "Decline")] {
                actions.push(SystemNotificationAction {
                    id: id.into(),
                    label: label.into(),
                });
            }
        }
        notify(id, title, detail, actions, cx);
    }

    /// The user answered a notification, or clicked it.
    pub fn answered_outside(&mut self, tag: &str, action: Option<&str>, cx: &mut Context<Self>) {
        let answer = match action {
            Some("accept") => Answer::Accept,
            Some("decline") => Answer::Decline,
            _ => return,
        };
        let id = self
            .pond
            .questions()
            .map(|t| t.id)
            .find(|id| self::tag(*id) == tag);
        if let Some(id) = id {
            self.answer(id, answer, cx);
        }
    }

    pub fn say(&mut self, title: String, detail: String, again: Option<(PeerId, Vec<PathBuf>)>) {
        self.note = Some(Note {
            title,
            detail,
            again,
            until: clock::now() + NOTE_STAYS,
        });
    }

    /// Says now what waited for a sheet to come home.
    pub fn tell_homing(&mut self) {
        if let Some((_, note, _)) = self.homing.take() {
            self.say(note.title, note.detail, note.again);
        }
    }

    /// Whatever was told no longer matters.
    fn hush(&mut self) {
        self.note = None;
        self.homing = None;
    }

    pub fn sound(&mut self, drop: Drop) {
        if self.settings.sound && !crate::driven() {
            self.sounds.play(drop);
        }
    }

    /// Something falls into the water. With less motion the water stays still.
    pub fn drop(&mut self, at: Spot, radius: f32, strength: f32, cx: &App) {
        if !Self::still(cx) {
            self.surface.water.drop(at.x, at.y, radius, strength);
        }
    }

    // What the user does.

    /// Files are held over the window.
    pub fn hold(&mut self, at: Spot, paths: Vec<PathBuf>, cx: &mut Context<Self>) {
        if self.broken.is_some() {
            return;
        }
        let target = layout::target(at, &self.targets());
        self.held = Some(Held { paths, at, target });
        cx.notify();
    }

    /// What is held is let go. Says whether anything was.
    pub fn let_go(&mut self, at: Spot, cx: &mut Context<Self>) -> bool {
        let Some(Held { paths, .. }) = self.held.take() else {
            return false;
        };
        let target = layout::target(at, &self.targets());
        // It must be seen that they fell in there, and the rings reach everybody.
        self.drop(at, 9., 0.46, cx);
        self.give(paths, target, Some(at), cx);
        true
    }

    /// Sends `paths` to somebody, or asks who gets them.
    pub fn give(
        &mut self,
        paths: Vec<PathBuf>,
        to: Option<PeerId>,
        from: Option<Spot>,
        cx: &mut Context<Self>,
    ) {
        if paths.is_empty() || self.broken.is_some() {
            return;
        }
        self.settings_open = false;
        let Some(to) = to.filter(|to| self.pond.reachable(*to)) else {
            let (w, h) = self.size;
            let at = from.unwrap_or_else(|| Spot::new(w / 2., h * 0.5));
            let mut waiting = Waiting::new(paths, at);
            self.make_way(&mut waiting);
            self.waiting = Some(waiting);
            cx.notify();
            return;
        };
        self.waiting = None;
        self.hush();
        let mut id = [0; 16];
        if getrandom::fill(&mut id).is_err() {
            // Without the system's chance the ids can't be told apart, and that never happens.
            return;
        }
        let transfer = TransferId(id);
        self.pond.send(transfer, to, paths.clone());
        self.float(transfer, from, cx);
        if !self.settings.has_sent {
            // Now they know how.
            self.settings.has_sent = true;
            self.settings.save();
        }
        self.order(Command::Send {
            transfer,
            to,
            paths,
        });
        cx.notify();
    }

    /// The user chose a pad: it gets what waits, or else files are picked for it.
    pub fn choose(&mut self, id: PeerId, window: &mut Window, cx: &mut Context<Self>) {
        if let Some(waiting) = self.waiting.take() {
            let at = waiting.at();
            self.drop(at, 9., 0.46, cx);
            self.give(waiting.paths, Some(id), Some(at), cx);
        } else {
            self.pick(Some(id), window, cx);
        }
    }

    /// Picks files and sends them to `to`, or to the only one there is, or asks who gets them.
    pub fn pick(&mut self, to: Option<PeerId>, window: &mut Window, cx: &mut Context<Self>) {
        let to = to.or_else(|| self.only_one());
        let prompt = match to {
            Some(to) => format!("Send to {}", words::person(self.pond.name(to))),
            None => "Send".to_owned(),
        };
        let picked = cx.prompt_for_paths(PathPromptOptions {
            files: true,
            // Windows picks either files or folders in one dialog, and folders would win. They can
            // still be dragged in or pasted.
            directories: !cfg!(windows),
            multiple: true,
            prompt: Some(prompt.into()),
        });
        cx.spawn_in(window, async move |this, cx| {
            if let Ok(Ok(Some(paths))) = picked.await {
                let _ = this.update(cx, |this, cx| this.give(paths, to, None, cx));
            }
        })
        .detach();
    }

    /// Files from the clipboard go to who has the focus, or to the only one there is.
    pub fn paste(&mut self, window: &Window, cx: &mut Context<Self>) {
        let Some(item) = cx.read_from_clipboard() else {
            return;
        };
        let paths: Vec<PathBuf> = item
            .entries()
            .iter()
            .filter_map(|entry| match entry {
                ClipboardEntry::ExternalPaths(paths) => Some(paths.paths().to_vec()),
                _ => None,
            })
            .flatten()
            .collect();
        if paths.is_empty() {
            self.say(
                "There are no files to paste".into(),
                format!("Copy some in {} first.", words::FILES),
                None,
            );
            cx.notify();
            return;
        }
        let to = self.focused_pad(window).or_else(|| self.only_one());
        self.give(paths, to, None, cx);
    }

    fn only_one(&self) -> Option<PeerId> {
        match self.targets().as_slice() {
            [(id, _)] => Some(*id),
            _ => None,
        }
    }

    pub fn focused_pad(&self, window: &Window) -> Option<PeerId> {
        self.pads
            .iter()
            .find(|pad| pad.focus.is_focused(window))
            .map(|pad| pad.id)
    }

    pub fn answer(&mut self, id: TransferId, answer: Answer, cx: &mut Context<Self>) {
        self.pond.answer(id, answer);
        self.hush();
        self.always = false;
        self.order(Command::Answer {
            transfer: id,
            answer,
        });
        cx.dismiss_system_notification(&tag(id)).detach();
        cx.notify();
    }

    pub fn cancel(&mut self, id: TransferId, cx: &mut Context<Self>) {
        self.order(Command::Cancel { transfer: id });
        cx.notify();
    }

    pub fn rename(&mut self, cx: &mut Context<Self>) {
        let name = self.name.read(cx).text().to_owned();
        let Some(me) = &self.pond.me else { return };
        if name.is_empty() {
            let name = me.name.clone();
            self.name.update(cx, |field, cx| field.set_text(name, cx));
        } else if name != me.name {
            self.order(Command::Rename { name });
        }
    }

    pub fn visit(&mut self, cx: &mut Context<Self>) {
        let address = self.address.read(cx).text().to_owned();
        if address.is_empty() || self.visiting.is_some() {
            return;
        }
        self.hush();
        self.unanswered = None;
        self.visiting = Some(address.clone());
        self.order(Command::Visit { address });
        cx.notify();
    }

    pub fn choose_folder(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let picked = cx.prompt_for_paths(PathPromptOptions {
            files: false,
            directories: true,
            multiple: false,
            prompt: Some("Save here".into()),
        });
        cx.spawn_in(window, async move |this, cx| {
            if let Ok(Ok(Some(mut paths))) = picked.await
                && let Some(folder) = paths.pop()
            {
                let _ = this.update(cx, |this, _| this.order(Command::SaveTo { folder }));
            }
        })
        .detach();
    }

    pub fn toggle_sound(&mut self, cx: &mut Context<Self>) {
        self.settings.sound = !self.settings.sound;
        self.settings.save();
        // So that the user hears what was switched on.
        self.sound(Drop::Lands);
        cx.notify();
    }

    pub fn toggle_settings(&mut self, cx: &mut Context<Self>) {
        self.settings_open = !self.settings_open;
        self.unanswered = None;
        cx.notify();
    }

    /// Opens the page of the system’s settings that lets Pond through.
    pub fn open_remedy(&self, cx: &App) {
        let page = self.pond.trouble.as_ref().and_then(words::remedy);
        if let Some(page) = page.filter(|_| !crate::driven()) {
            cx.open_url(page);
        }
    }

    /// Esc: puts away the topmost thing that can be.
    pub fn put_away(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.wants_to_quit {
            self.wants_to_quit = false;
        } else if self.settings_open {
            self.settings_open = false;
        } else if self.waiting.take().is_none() && self.note.take().is_none() {
            window.focus(&self.handles.root, cx);
        }
        cx.notify();
    }

    /// Quits, or first asks if something would be broken off.
    pub fn quit(&mut self, cx: &mut Context<Self>) -> bool {
        if self.pond.under_way() == 0 {
            return true;
        }
        self.wants_to_quit = true;
        cx.notify();
        false
    }

    /// The files of `id` on the shore: opens the one, or shows the several.
    pub fn open_received(&self, id: TransferId, reveal: bool, cx: &mut Context<Self>) {
        let Some(received) = self.pond.received().iter().find(|r| r.id == id) else {
            return;
        };
        let Some(first) = received.paths.first() else {
            return;
        };
        if reveal || received.paths.len() > 1 {
            cx.reveal_path(first);
        } else {
            cx.open_with_system(first);
        }
    }

    /// What is asked now, if anything. Quitting comes first, then whoever waits for us.
    pub fn ask(&self) -> Option<Ask> {
        if self.wants_to_quit && self.pond.under_way() > 0 {
            return Some(Ask::Quit(self.pond.under_way()));
        }
        if let Some(offer) = self.pond.question() {
            return Some(Ask::Offer {
                offer: offer.clone(),
                name: self.pond.name(offer.with).to_owned(),
            });
        }
        if let Some(meeting) = self.pond.first_meeting() {
            return Some(Ask::Meeting {
                id: meeting.id,
                words: meeting.words.clone().unwrap_or_default(),
                name: self.pond.name(meeting.with).to_owned(),
            });
        }
        self.settings_open.then_some(Ask::Settings)
    }

    /// Opens the card for what is asked now, and lets the one before go.
    pub fn deal(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let ask = self.ask();
        let now = self.card.as_ref().map(|card| card.ask.key());
        if ask.as_ref().map(Ask::key) == now {
            // The same question, perhaps in other words.
            if let (Some(card), Some(ask)) = (&mut self.card, ask) {
                card.ask = ask;
            }
            return;
        }
        if let Some(mut card) = self.card.take() {
            let had_focus = self.handles.card.contains_focused(window, cx);
            card.close();
            self.going = Some(card);
            if had_focus {
                window.focus(&self.handles.root, cx);
            }
        }
        if let Some(ask) = ask {
            // Focus goes to the sheet and not to a button: a key that was meant for something else
            // must not answer.
            window.focus(&self.handles.card, cx);
            self.card = Some(Card::new(ask));
        }
    }
}

fn tag(id: TransferId) -> String {
    id.0.iter().map(|byte| format!("{byte:02x}")).collect()
}

fn sentence(text: &str) -> String {
    let mut letters = text.chars();
    // Only a word of ours starts with a capital. The name of a file stays as it is.
    match text.strip_prefix("the folder ") {
        Some(_) => {
            let first = letters.next().map(|c| c.to_uppercase().to_string());
            first.unwrap_or_default() + letters.as_str()
        }
        None => text.to_owned(),
    }
}

fn notify(
    id: TransferId,
    title: String,
    body: String,
    actions: Vec<SystemNotificationAction>,
    cx: &App,
) {
    if crate::driven() {
        return;
    }
    cx.show_system_notification(SystemNotification {
        tag: tag(id).into(),
        title: title.into(),
        body: body.into(),
        actions,
    });
}

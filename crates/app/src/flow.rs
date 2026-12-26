//! How a frame's worth of time passes on the pond: where everything belongs, how far it gets, and
//! what the water makes of it.

use std::time::Duration;

use gpui::{Context, FocusHandle, Window};
use pond_core::api::{Direction, PeerId, TransferId};
use pond_water::{Look, Mood};

use crate::afloat::{Pad, Reached, Rest, Sheet, draw_pads};
use crate::cards::{SLIP, slip_up};
use crate::clock::{self, Moment};
use crate::crossing::Way;
use crate::layout::{self, Place, Spot};
use crate::pond::Transfer;
use crate::route::Ends;
use crate::sound::Drop;
use crate::surface::Surface;
use crate::view::{NOTE_STAYS, PondView, Slip, Waiting};
use crate::words;

/// While nobody else is here: how often a ring leaves your pad.
const LOOKS_EVERY: Duration = Duration::from_millis(5200);
/// How long a file that came keeps the pink at its edge, once it can be seen.
const NEW_FOR: Duration = Duration::from_millis(1600);

/// How long after the last file the water over your own pad belongs to its landing, and to no words.
const QUIET: Duration = Duration::from_millis(1500);

/// How far the first received file lies from your pad, and how much room each takes.
const FIRST_REST: f32 = 58.;
pub const REST_ROOM: f32 = 96.;

/// Where a small sheet is, how it lies, how big it looks, and how much of it there is to see.
pub type Afloat = (Spot, f32, f32, f32);

impl PondView {
    // Where things are.

    pub fn targets(&self) -> Vec<(PeerId, Place)> {
        self.pads
            .iter()
            .filter(|pad| !pad.sinking && self.pond.reachable(pad.id))
            .map(|pad| (pad.id, pad.goal()))
            .collect()
    }

    /// Finds everybody's place again. `new` is there at once, because it wasn't anywhere before.
    pub fn arrange(&mut self, new: Option<PeerId>) {
        let (w, h) = self.size;
        if w < 1. {
            return;
        }
        let floating: Vec<usize> = (0..self.pads.len())
            .filter(|at| !self.pads[*at].sinking)
            .collect();
        let crowd: Vec<(PeerId, f32)> = floating
            .iter()
            .map(|at| (self.pads[*at].id, self.pads[*at].look.size))
            .collect();
        for (at, place) in floating.into_iter().zip(layout::places(&crowd, w, h)) {
            let pad = &mut self.pads[at];
            if new == Some(pad.id) {
                pad.jump(place);
            } else {
                pad.go(place);
            }
        }
        self.make_way_for_all();
        self.aim();
    }

    /// Whoever would get what is held now, for others may have come under it.
    pub fn aim(&mut self) {
        let targets = self.targets();
        if let Some(held) = &mut self.held {
            held.target = layout::target(held.at, &targets);
        }
    }

    /// The window has another size or another light: everything is where it belongs in it at once.
    pub fn fit(&mut self, w: f32, h: f32, mood: Mood, window: &mut Window, cx: &mut Context<Self>) {
        if !self.surface.fits(w, h, mood) {
            self.surface.release(window);
            self.surface = Surface::new(w, h, mood);
            self.shadows_of.clear();
            self.files_were.clear();
        }
        self.mood = mood;
        if self.size != (w, h) {
            self.size = (w, h);
            self.arrange(None);
            for pad in &mut self.pads {
                let place = pad.goal();
                pad.jump(place);
            }
            self.arrange_shore();
            self.rests.iter_mut().for_each(Rest::finish);
            if let Some(waiting) = &mut self.waiting {
                waiting.x.finish();
                waiting.y.finish();
            }
        }
        let place = layout::you(w, h);
        let mine = self.pond.me.as_ref().map(|me| me.id);
        if let (None, Some(id)) = (&self.mine, mine) {
            // Its notch points away under the edge, where the name isn't.
            let look = Look::of(&id.0).turned(1.25);
            self.mine = Some(Pad::new(id, look, place, cx));
        }
        if let Some(pad) = &mut self.mine
            && pad.goal() != place
        {
            pad.jump(place);
        }
    }

    /// You and somebody else, with their pad where `at` says.
    pub fn ends(&self, with: PeerId, sending: bool, at: fn(&Pad) -> Place) -> Ends {
        let (w, h) = self.size;
        Ends {
            you: layout::you(w, h),
            // Somebody who was never announced comes from beyond the far edge.
            them: self.pads.iter().find(|pad| pad.id == with).map_or(
                Place {
                    spot: Spot::new(w / 2., -30.),
                    radius: 20.,
                },
                at,
            ),
            sending,
        }
    }

    /// The way of a transfer over the water now.
    pub fn way(&self, transfer: &Transfer, sheet: &Sheet) -> Way {
        self.ends(transfer.with, transfer.sending(), Pad::place)
            .way(sheet.route())
    }

    /// Where everybody but `with` will be: a file that isn't for them goes round them.
    pub fn others(&self, with: PeerId) -> Vec<Place> {
        let others = self
            .pads
            .iter()
            .filter(|pad| pad.id != with && !pad.sinking);
        others.map(Pad::goal).collect()
    }

    /// How much a sheet at `at` lies on the pad of somebody whom it isn't for, from 0 to 1.
    pub fn trespass(&self, with: PeerId, at: Spot) -> f32 {
        let on = |pad: &Pad| {
            let Place { spot, radius } = pad.place();
            ((radius + 14. - at.distance(spot)) / 26.).clamp(0., 1.)
        };
        let others = self.pads.iter().filter(|pad| pad.id != with);
        others.map(on).fold(0., f32::max)
    }

    /// How much there is to see of a sheet at `at` where it passes over somebody whom it isn't for.
    /// Their words stand over it, and it must not look as if they got it.
    pub fn passes(&self, with: PeerId, at: Spot) -> f32 {
        1. - 0.62 * self.trespass(with, at)
    }

    /// The others have moved, so what is under way or waits keeps clear of them anew.
    fn make_way_for_all(&mut self) {
        let mut sheets = std::mem::take(&mut self.sheets);
        for sheet in &mut sheets {
            if let Some(transfer) = self.pond.transfer(sheet.id) {
                let ends = self.ends(transfer.with, transfer.sending(), Pad::goal);
                sheet.lean(ends.lean(sheet.route(), &self.others(transfer.with)));
            }
        }
        self.sheets = sheets;
        if let Some(mut waiting) = self.waiting.take() {
            self.make_way(&mut waiting);
            self.waiting = Some(waiting);
        }
    }

    /// Lets what waits drift clear of the slip that asks who gets it, and of the pads.
    pub fn make_way(&self, waiting: &mut Waiting) {
        let (w, h) = self.size;
        let you = layout::you(w, h);
        let mut taken: Vec<Place> = self.pads.iter().map(Pad::goal).collect();
        taken.push(you);
        // What came lies at the shore, each with its name under it.
        taken.extend(self.rests.iter().filter(|r| !r.hidden).map(|rest| Place {
            spot: rest.goal(),
            radius: 24.,
        }));
        let middle = Spot::new(w / 2., h - slip_up(w, h) - SLIP.1 / 2.);
        let to = layout::clear(waiting.goal(), (middle, SLIP.0, SLIP.1), &taken, w, h);
        waiting.x.go(to.x);
        waiting.y.go(to.y);
    }

    /// How many received files have room on each side of you.
    pub fn room_at_shore(&self) -> usize {
        let (w, h) = self.size;
        let beside = w / 2. - layout::you(w, h).radius - FIRST_REST - REST_ROOM * 0.5 - 6.;
        (beside / REST_ROOM + 1.).floor().max(1.) as usize
    }

    /// Finds the places at the shore again: the newest nearest to you. After the window has become
    /// narrower one may change sides, and what has no room on either isn't shown.
    fn arrange_shore(&mut self) {
        let (w, h) = self.size;
        let you = layout::you(w, h);
        let room = self.room_at_shore();
        let mut taken = [0; 2];
        for rest in self.rests.iter_mut().rev() {
            if taken[usize::from(rest.left)] >= room && taken[usize::from(!rest.left)] < room {
                rest.left = !rest.left;
            }
            let at = &mut taken[usize::from(rest.left)];
            rest.hidden = *at >= room;
            let far = you.radius + FIRST_REST + REST_ROOM * *at as f32;
            *at += 1;
            rest.go(Spot::new(
                if rest.left {
                    w / 2. - far
                } else {
                    w / 2. + far
                },
                h - 53.,
            ));
        }
    }

    /// Lays a file that came down at the shore, from `at`.
    fn lay_down(&mut self, id: TransferId, at: Spot, cx: &mut Context<Self>) {
        let room = self.room_at_shore();
        self.pond.keep_received(room * 2);
        let pond = &self.pond;
        self.rests
            .retain(|rest| pond.received().iter().any(|r| r.id == rest.id));
        // On the side where it came down. The oldest has gone, so one of the two has room.
        let count = |left: bool| self.rests.iter().filter(|r| r.left == left).count();
        let near = at.x < self.size.0 / 2.;
        let left = if count(near) < room { near } else { !near };
        self.rests
            .push(Rest::new(id, at, left, Self::still(cx), cx));
        self.arrange_shore();
        self.new_since = None;
    }

    // How time passes.

    /// Lets the time since the last frame pass, and says whether another frame is needed.
    pub fn pass(&mut self, window: &mut Window, cx: &mut Context<Self>) -> bool {
        let now = clock::now();
        // A window that was still, or hidden, doesn't owe anything a rush.
        let seconds = self
            .last
            .map_or(1. / 120., |last| (now - last).as_secs_f32())
            .clamp(0., 0.05);
        let still = Self::still(cx);
        let mut moves = false;

        for pad in &mut self.pads {
            if let Some(peer) = self.pond.peer(pad.id)
                && (pad.kind != peer.kind || pad.name != peer.name)
            {
                pad.name.clone_from(&peer.name);
                pad.kind = peer.kind;
            }
        }
        let lifts: Vec<_> = self
            .pads
            .iter()
            .map(|pad| (self.lift_of(pad.id), self.says(pad, now, window)))
            .collect();
        for (pad, ((lift, back), says)) in self.pads.iter_mut().zip(lifts) {
            pad.lift(lift, back);
            pad.say(says);
            moves |= pad.step(seconds, still);
        }
        let points_at_mine = self.mine.as_ref().is_some_and(|pad| self.points_at(pad));
        if let Some(mine) = &mut self.mine {
            let says = if self.card.is_some() {
                None
            } else if points_at_mine {
                Some("You. Click for settings")
            } else {
                has_keyboard(&mine.focus, window).then_some("You. Settings")
            };
            if let Some(me) = &self.pond.me {
                mine.kind = me.kind;
            }
            mine.say(says.map(|says| (says.to_owned(), String::new())));
            mine.lift(if points_at_mine { 0.4 } else { 0. }, 0.);
            moves |= mine.step(seconds, still);
        }
        self.pads.retain_mut(|pad| {
            let gone = pad.is_gone();
            if gone {
                pad.release(window);
            }
            !gone
        });
        if !self.pond.transfers().is_empty() {
            self.quiet_from = now + QUIET;
        }
        moves |= self.pass_sheets(seconds, now, cx);
        let mut wakes = Vec::new();
        for rest in &mut self.rests {
            moves |= rest.step(seconds, still);
            if rest.is_adrift() && !rest.hidden {
                wakes.push((rest.spot(), 0.05));
            }
        }
        if let Some(card) = &mut self.card {
            moves |= card.step(seconds, still);
        }
        if let Some(card) = &mut self.going {
            moves |= card.step(seconds, still);
            if card.is_gone() {
                self.going = None;
            }
        }

        // It waits until the last pad is gone. Files that wait bring words of their own, and may lie
        // right here.
        let is_open = self.waiting.is_none() && self.card.is_none();
        let speaks = self.broken.is_some() || (self.is_alone() && self.pads.is_empty() && is_open);
        self.welcome.go(if speaks { 1. } else { 0. });
        moves |= self.welcome.step(seconds, 0.004);
        if self.homing.as_ref().is_some_and(|(.., by)| *by <= now) {
            self.tell_homing();
        }
        let slip = self.slip_now();
        moves |= self.slip.step(slip, seconds);
        // After the slip, for it comes in the very frame in which that has gone, perhaps the last.
        let hint = self.hint_now(now);
        moves |= self.hint.step(hint, seconds);
        self.knob.go(if self.settings.sound { 1. } else { 0. });
        moves |= self.knob.step(seconds, 0.002);
        if let Some(waiting) = &mut self.waiting {
            if still {
                waiting.x.finish();
                waiting.y.finish();
            }
            moves |= waiting.x.step(seconds, 0.1) | waiting.y.step(seconds, 0.1);
        }

        if !still {
            let bob = (now.as_secs_f32() * 5. * std::f32::consts::TAU).sin();
            let part = seconds * 60.;
            for (at, depth) in wakes {
                self.surface.water.press(at.x, at.y, 8., depth * bob * part);
            }
            if let Some(held) = &self.held {
                // The surface gives way under what is held close over it.
                let at = held.at;
                self.surface.water.press(at.x, at.y, 17., 0.042 * part);
                moves = true;
            }
        }
        self.look_for_others(now, cx);
        self.cool_down(now, cx);
        self.cast_shadows(still);
        let fresh = self.surface.advance(seconds);
        // They hang at sheets that ride this water.
        moves |= self.pass_tags(seconds, now, still, window);
        moves |= !self.surface.water.is_still();
        let pads = self.pads.iter_mut().chain(&mut self.mine);
        draw_pads(pads, &self.surface, self.mood, fresh, window);
        self.last = moves.then_some(now);
        self.wake_later(now, cx);
        moves
    }

    /// Whether the pointer is on the leaf itself, with no sheet in between.
    fn points_at(&self, pad: &Pad) -> bool {
        let is_mine = self.mine.as_ref().is_some_and(|mine| mine.id == pad.id);
        let near = self.hovered == Some(pad.id) || (is_mine && self.hovers_mine);
        near && pad.covers(self.pointer) && self.sheets.iter().all(|s| s.hovered.is_none())
    }

    /// The pointer moved to `at`.
    pub fn pointed(&mut self, at: Spot, cx: &mut Context<Self>) {
        let pads = self.pads.iter().chain(&self.mine);
        let changes = pads
            .clone()
            .any(|pad| pad.covers(at) != pad.covers(self.pointer));
        self.moved = clock::now();
        self.pointer = at;
        if changes {
            cx.notify();
        }
    }

    /// How much a pad stands out, and how much it steps back.
    fn lift_of(&self, id: PeerId) -> (f32, f32) {
        let is_pointed = |pad: &Pad| pad.id == id && self.points_at(pad);
        let pointed = if self.pads.iter().any(is_pointed) {
            0.4
        } else {
            0.
        };
        match (&self.held, &self.waiting) {
            (Some(held), _) if held.target == Some(id) => (1., 0.),
            (Some(held), _) if held.target.is_some() => (0., 1.),
            (None, Some(_)) => (0.35 + pointed, 0.),
            _ => (pointed, 0.),
        }
    }

    /// What a pad says under its name now: what goes on with it, or else what it is good for, to
    /// whoever points at it.
    fn says(&self, pad: &Pad, now: Moment, window: &Window) -> Option<(String, String)> {
        let plain = |text: &str| Some((text.to_owned(), String::new()));
        if self.held.as_ref().is_some_and(|h| h.target == Some(pad.id)) {
            return plain("Let go to send");
        }
        if let Some(status) = self.pond.status(pad.id, now, pad.is_brief()) {
            return Some(status);
        }
        let points = self.points_at(pad);
        if pad.sinking || !(points || has_keyboard(&pad.focus, window)) {
            return None;
        }
        // "Click" is said only to a pointer, and where there is room for it.
        match (self.waiting.is_some(), points && !pad.is_brief()) {
            (true, true) => plain("Click to give it"),
            (true, false) => plain("Give it"),
            (false, true) => plain("Click to send a file"),
            (false, false) => plain("Send a file"),
        }
    }

    /// What stands on the slip over your own pad: who gets what waits, or what happened.
    fn slip_now(&self) -> Option<Slip> {
        if self.card.is_some() {
            return None;
        }
        if self.waiting.is_some() {
            let detail = if self.is_alone() {
                "Nobody else is here yet. It waits here until somebody comes."
            } else {
                "Choose somebody, or press Esc to take it back."
            };
            return Some(Slip {
                title: "Who is it for?".into(),
                detail: detail.into(),
                again: None,
            });
        }
        let note = self.note.as_ref()?;
        Some(Slip {
            title: note.title.clone(),
            detail: note.detail.clone(),
            again: note.again.clone(),
        })
    }

    /// What the water over your own pad says can be done: how to send, until the first time, and
    /// where to go with what is held over nobody.
    fn hint_now(&self, now: Moment) -> Option<String> {
        // The slip has this place, also while it goes.
        let is_free = self.card.is_none() && self.slip_now().is_none() && self.slip.now().is_none();
        let targets = self.targets();
        if !is_free || targets.is_empty() || self.broken.is_some() {
            return None;
        }
        let text = match (&self.held, targets.as_slice()) {
            (Some(held), _) if held.target.is_some() => return None,
            (Some(_), _) => "Hold it over somebody".to_owned(),
            _ if self.settings.has_sent || now < self.quiet_from => return None,
            // Those who come one after another are waited for.
            _ if self.pads.iter().any(|pad| pad.strength() < 0.98) => return None,
            (_, [(one, _)]) => {
                let who = words::shorten(words::person(self.pond.name(*one)), 22);
                format!("Drop a file on {who}, or click to choose one")
            }
            _ => "Drop a file on somebody, or click them to choose one".to_owned(),
        };
        let (w, h) = self.size;
        // Among many pads there may be no room for it. Then only the pads themselves tell.
        let wide = text.chars().count() as f32 * 6.7 + 16.;
        let pads: Vec<Place> = targets.into_iter().map(|(_, place)| place).collect();
        layout::is_open(layout::words_over_you(w, h), wide, 24., &pads).then_some(text)
    }

    fn pass_sheets(&mut self, seconds: f32, now: Moment, cx: &mut Context<Self>) -> bool {
        let still = Self::still(cx);
        let mut moves = false;
        let mut sheets = std::mem::take(&mut self.sheets);
        let bob = (now.as_secs_f32() * 5. * std::f32::consts::TAU).sin();
        sheets.retain_mut(|sheet| {
            let Some(transfer) = self.pond.transfer(sheet.id) else {
                return false;
            };
            let way = self.way(transfer, sheet);
            let came = transfer.direction == Direction::Receiving;
            let (moved, reached) = if still {
                sheet.step_still(transfer, seconds)
            } else {
                sheet.step(transfer, &way, seconds)
            };
            moves |= moved;
            let at = sheet.spot(&way);
            if sheet.wakes() && !still {
                let depth = 0.10 * bob * seconds * 60.;
                self.surface.water.press(at.x, at.y, 8., depth);
            }
            match reached {
                Some(Reached::Landed) => {
                    self.drop(at, 10., 0.60, cx);
                    if came {
                        self.sound(Drop::Lands);
                        self.pond.settle(sheet.id, now);
                        self.lay_down(sheet.id, at, cx);
                        return false;
                    }
                }
                Some(Reached::Surfaced) => self.drop(at, 7., 0.16, cx),
                Some(Reached::Turned) => self.drop(at, 6., 0.12, cx),
                Some(Reached::Done) => {
                    self.settle(sheet.id, now);
                    if self.homing.as_ref().is_some_and(|(id, ..)| *id == sheet.id) {
                        self.tell_homing();
                    }
                    return false;
                }
                None => {}
            }
            true
        });
        // Those that came up while the others were looked at, if any.
        sheets.append(&mut self.sheets);
        self.sheets = sheets;
        moves
    }

    pub fn settle(&mut self, id: TransferId, now: Moment) {
        let with = self.pond.transfer(id).map(|transfer| transfer.with);
        self.pond.settle(id, now);
        if let Some(with) = with
            && self.pond.peer(with).is_none()
        {
            self.left(with);
        }
    }

    /// Without a window nothing moves, so everything has already arrived where it goes.
    pub fn settle_unseen(&mut self, cx: &mut Context<Self>) {
        let now = clock::now();
        let over: Vec<TransferId> = self
            .pond
            .transfers()
            .iter()
            .filter(|transfer| transfer.is_over())
            .map(|transfer| transfer.id)
            .collect();
        for id in over {
            self.sheets.retain(|sheet| sheet.id != id);
            let received = self.pond.received().len();
            self.settle(id, now);
            if self.pond.received().len() > received {
                self.sound(Drop::Lands);
                let (w, h) = self.size;
                self.lay_down(id, Spot::new(w / 2., h), cx);
            }
        }
        for rest in &mut self.rests {
            rest.step(0., true);
        }
        self.pads.retain(|pad| !pad.sinking);
    }

    /// While nobody else is here, a soft ring leaves your pad now and then.
    fn look_for_others(&mut self, now: Moment, cx: &mut Context<Self>) {
        let alone = self.is_alone() && self.pond.trouble.is_none();
        if !alone || !(self.is_in_front(cx) || crate::driven()) {
            self.looked = self.looked.max(now.saturating_sub(LOOKS_EVERY / 2));
            return;
        }
        if now.saturating_sub(self.looked) >= LOOKS_EVERY
            && let Some(mine) = &self.mine
        {
            self.looked = now;
            let Place { spot, radius } = mine.place();
            self.drop(Spot::new(spot.x, spot.y - radius * 0.5), 14., 0.42, cx);
        }
    }

    pub fn is_alone(&self) -> bool {
        self.pond.peers().is_empty() && self.pond.me.is_some()
    }

    /// The pink at the edge of what came goes, once it was seen for a moment.
    fn cool_down(&mut self, now: Moment, cx: &mut Context<Self>) {
        if !self.rests.iter().any(Rest::is_new) {
            return;
        }
        if !(self.is_in_front(cx) || crate::driven()) {
            self.new_since = None;
            return;
        }
        let since = *self.new_since.get_or_insert(now);
        if now - since >= NEW_FOR {
            self.rests.iter_mut().for_each(Rest::cool);
        }
    }

    fn cast_shadows(&mut self, still: bool) {
        let shadow = &mut self.surface.shadow;
        // Pads mostly lie still, and so do their shadows.
        let pads = || self.pads.iter().chain(&self.mine);
        let of: Vec<[i32; 5]> = pads()
            .map(|pad| {
                let Place { spot, radius } = pad.place();
                let parts = [
                    spot.x,
                    spot.y,
                    radius * pad.scale(),
                    pad.height(),
                    pad.strength() * 24.,
                ];
                parts.map(|part| (part * 2.) as i32)
            })
            .collect();
        if of != self.shadows_of {
            shadow.clear();
            for pad in pads() {
                let Place { spot, radius } = pad.place();
                let radius = radius * pad.scale();
                let strength = pad.strength();
                shadow.leaf(&pad.look, spot.x, spot.y, radius, pad.height(), strength);
            }
            self.shadows_of = of;
            // The sheets' own shadows went with them.
            self.files_were.clear();
            self.surface.touch();
        }
        let files = self.files_afloat(still);
        if files == self.files_were {
            return;
        }
        let shadow = &mut self.surface.shadow;
        shadow.fresh();
        for (spot, turn, scale, strength) in &files {
            let (w, h) = crate::paper::FILE;
            let (w, h) = (w * scale - 4., h * scale - 4.);
            shadow.sheet(spot.x, spot.y, w, h, *turn, 4.5, strength * 0.85);
        }
        self.files_were = files;
        self.surface.touch();
    }

    fn files_afloat(&self, still: bool) -> Vec<Afloat> {
        let mut files = Vec::new();
        for sheet in &self.sheets {
            let Some(transfer) = self.pond.transfer(sheet.id) else {
                continue;
            };
            if let Some((at, open)) = sheet.sinking() {
                files.push((at, sheet.askew, size_of(open, still), open));
            }
            let at = sheet.spot(&self.way(transfer, sheet));
            let strength = sheet.strength() * self.passes(transfer.with, at);
            let scale = size_of(sheet.strength(), still);
            files.push((at, sheet.turn(), scale, strength));
        }
        for rest in self.rests.iter().filter(|rest| !rest.hidden) {
            files.push((rest.spot(), rest.askew, 1., rest.strength()));
        }
        if let Some(waiting) = &self.waiting {
            files.push((waiting.at(), -0.05, 1., 1.));
        }
        files
    }

    /// Comes back for the next thing that happens by itself, so that no frame is drawn until then.
    fn wake_later(&mut self, now: Moment, cx: &mut Context<Self>) {
        if let Some(note) = &mut self.note {
            // Under an open sheet nobody can read it, so its time hasn't begun.
            if self.card.is_some() {
                note.until = now + NOTE_STAYS;
            } else if note.until <= now {
                self.note = None;
            }
        }
        if self.copied.is_some_and(|at| at <= now) {
            self.copied = None;
        }
        let looks = (self.is_alone() && self.pond.trouble.is_none() && self.is_in_front(cx))
            .then(|| self.looked + LOOKS_EVERY);
        let cools = self
            .new_since
            .filter(|_| self.rests.iter().any(Rest::is_new))
            .map(|since| since + NEW_FOR);
        let next = [
            self.note.as_ref().map(|note| note.until),
            self.copied,
            self.homing.as_ref().map(|(.., by)| *by),
            self.pond.next_change(now),
            looks,
            cools,
            (now < self.quiet_from && !self.settings.has_sent).then_some(self.quiet_from),
        ];
        let Some(next) = next.into_iter().flatten().min() else {
            self.alarm = None;
            return;
        };
        if self.alarm.as_ref().is_some_and(|(at, _)| *at == next) && next > now {
            return;
        }
        let wait = next.saturating_sub(now) + Duration::from_millis(2);
        let timer = cx.background_executor().timer(wait);
        let task = cx.spawn(async move |this, cx| {
            timer.await;
            let _ = this.update(cx, |_, cx| cx.notify());
        });
        self.alarm = Some((next, task));
    }
}

/// How big a sheet looks while there is `open` of it to see. With less motion it only fades.
pub fn size_of(open: f32, still: bool) -> f32 {
    if still { 1. } else { 0.72 + 0.28 * open }
}

/// Whether the keyboard is on it, and used.
pub fn has_keyboard(focus: &FocusHandle, window: &Window) -> bool {
    focus.is_focused(window) && window.last_input_was_keyboard()
}

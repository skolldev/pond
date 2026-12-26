//! Everything that floats: how it moves from where it is to where it belongs. What it is about is
//! in `pond.rs`, and how it is painted in `scene.rs`.

use std::f32::consts::PI;
use std::sync::Arc;

use gpui::{App, FocusHandle, RenderImage, Window};
use pond_core::api::{DeviceKind, Outcome, PeerId, TransferId};
use pond_water::{Leaf, Look, Mood};

use crate::clock::Moment;
use crate::crossing::{Crossing, Way};
use crate::layout::{Place, Spot};
use crate::motion::{AFLOAT, OPEN, QUICK, SINK, Spring};
use crate::pond::{Stage, Transfer};
use crate::route::Route;
use crate::surface::{self, Surface};
use crate::tag::Tag;

/// Closer than this is there: a tenth of a pixel, or a thousandth of a whole.
const PIXEL: f32 = 0.1;
const PART: f32 = 0.002;

/// How much of a pad, and of its words, goes while another one would get the file.
pub const BACK_LEAF: f32 = 0.20;
pub const BACK_WORDS: f32 = 0.10;

/// What a line of words on a pad has over its size, and the room between the drawing and the name.
pub const LEADING: f32 = 3.5;
pub const UNDER_ICON: f32 = 3.;

/// A lily pad.
pub struct Pad {
    pub id: PeerId,
    pub look: Look,
    x: Spring,
    y: Spring,
    radius: Spring,
    /// From 0, under water, to 1.
    open: Spring,
    /// It would get what is held over it, or is under the pointer.
    lift: Spring,
    /// Another one would get it.
    back: Spring,
    /// What stands under the name, also while it goes.
    pub said: (String, String),
    says: Spring,
    /// How much there is to see of the drawing of the device, which makes room for two lines.
    icon: Spring,
    /// How far the name is moved up for what stands under it.
    shift: Spring,
    pub sinking: bool,
    /// Whose it is, also while it sinks and nobody is there any more.
    pub name: String,
    pub kind: DeviceKind,
    pub focus: FocusHandle,
    leaf: Blade,
    picture: Option<Arc<RenderImage>>,
}

impl Pad {
    pub fn new(id: PeerId, look: Look, place: Place, cx: &mut App) -> Self {
        let mut open = Spring::at(0., OPEN);
        open.go(1.);
        Self {
            id,
            look,
            x: Spring::at(place.spot.x, AFLOAT),
            y: Spring::at(place.spot.y, AFLOAT),
            radius: Spring::at(place.radius, AFLOAT),
            open,
            lift: Spring::at(0., QUICK),
            back: Spring::at(0., QUICK),
            said: Default::default(),
            says: Spring::at(0., QUICK),
            icon: Spring::at(1., QUICK),
            shift: Spring::at(0., QUICK),
            sinking: false,
            name: String::new(),
            kind: DeviceKind::default(),
            focus: cx.focus_handle(),
            leaf: Blade::default(),
            picture: None,
        }
    }

    pub fn go(&mut self, place: Place) {
        self.x.go(place.spot.x);
        self.y.go(place.spot.y);
        self.radius.go(place.radius);
    }

    /// Is where it belongs at once, as after the window has a new size.
    pub fn jump(&mut self, place: Place) {
        self.go(place);
        for spring in [&mut self.x, &mut self.y, &mut self.radius] {
            spring.finish();
        }
    }

    pub fn sink(&mut self) {
        self.sinking = true;
        self.open.go_as(0., SINK);
    }

    /// It comes back up in the middle of sinking.
    pub fn rise(&mut self) {
        self.sinking = false;
        self.open.go_as(1., OPEN);
    }

    pub fn is_gone(&self) -> bool {
        self.sinking && self.open.value() <= 0.02
    }

    pub fn lift(&mut self, lift: f32, back: f32) {
        self.lift.go(lift);
        self.back.go(back);
    }

    /// Where it floats on still water.
    pub fn place(&self) -> Place {
        Place {
            spot: Spot::new(self.x.value(), self.y.value()),
            radius: self.radius.value(),
        }
    }

    /// Where it will be.
    pub fn goal(&self) -> Place {
        Place {
            spot: Spot::new(self.x.goal(), self.y.goal()),
            radius: self.radius.goal(),
        }
    }

    /// How big it looks now against its size.
    pub fn scale(&self) -> f32 {
        let open = self.open.value().max(0.);
        (0.8 + 0.2 * open) * (1. + 0.075 * self.lift.value() - 0.03 * self.back.value())
    }

    pub fn strength(&self) -> f32 {
        self.open.value().clamp(0., 1.) * (1. - BACK_LEAF * self.back.value())
    }

    /// The same for its words. They are still to be read while another pad would get the file, for
    /// that is when one looks for the right one.
    pub fn words_strength(&self) -> f32 {
        self.open.value().clamp(0., 1.) * (1. - BACK_WORDS * self.back.value())
    }

    /// Whether it is a small one, which speaks smaller and shorter.
    pub fn is_small(&self) -> bool {
        self.radius.goal() < 54.
    }

    /// Whether two lines only fit on it in few words.
    pub fn is_brief(&self) -> bool {
        self.radius.goal() < 66.
    }

    /// How big its name, what it says and the drawing are.
    pub fn sizes(&self) -> (f32, f32, f32) {
        if self.is_small() {
            (12., 11., 14.)
        } else {
            (14., 12., 17.)
        }
    }

    /// What it says under its name from now on.
    pub fn say(&mut self, said: Option<(String, String)>) {
        let (_, line, icon) = self.sizes();
        let (line, icon) = (line + LEADING, icon + UNDER_ICON);
        let lines: f32 = match &said {
            None => 0.,
            Some((_, two)) if two.is_empty() => 1.,
            Some(_) => 2.,
        };
        let has_icon = lines == 0. || (lines == 1. && !self.is_brief());
        self.says.go(lines.min(1.));
        self.icon.go(if has_icon { 1. } else { 0. });
        let gone = if has_icon { 0. } else { icon };
        self.shift.go((lines * line + gone) / 2.);
        if let Some(said) = said {
            self.said = said;
        }
    }

    /// How much there is to see of what it says, how much of the drawing, and how far up both are.
    pub fn saying(&self) -> (f32, f32, f32) {
        let part = |spring: &Spring| spring.value().clamp(0., 1.);
        (part(&self.says), part(&self.icon), self.shift.value())
    }

    /// Whether `spot` is on it.
    pub fn covers(&self, spot: Spot) -> bool {
        let Place {
            spot: middle,
            radius,
        } = self.place();
        spot.distance(middle) <= radius * self.scale()
    }

    /// How high it stands over the water, for its shadow.
    pub fn height(&self) -> f32 {
        5. + 7. * self.lift.value()
    }

    pub fn step(&mut self, seconds: f32, still: bool) -> bool {
        if still {
            for spring in [
                &mut self.x,
                &mut self.y,
                &mut self.radius,
                &mut self.lift,
                &mut self.shift,
            ] {
                spring.finish();
            }
        }
        let mut moves = false;
        for spring in [&mut self.x, &mut self.y, &mut self.radius, &mut self.shift] {
            moves |= spring.step(seconds, PIXEL);
        }
        for spring in [
            &mut self.open,
            &mut self.lift,
            &mut self.back,
            &mut self.says,
            &mut self.icon,
        ] {
            moves |= spring.step(seconds, PART);
        }
        moves
    }

    /// Its picture, and how wide that is to be painted.
    pub fn picture(&self) -> Option<(Arc<RenderImage>, f32)> {
        let (leaf, size, _) = self.leaf.grown.as_ref()?;
        let radius = self.place().radius * self.scale();
        Some((self.picture.clone()?, leaf.width() * radius / *size as f32))
    }

    pub fn release(&mut self, window: &mut Window) {
        self.leaf = Blade::default();
        if let Some(old) = self.picture.take() {
            let _ = window.drop_image(old);
        }
    }
}

/// The leaf of a pad as it is drawn, apart from the rest so that another thread can do it.
#[derive(Default)]
struct Blade {
    /// With the radius it was grown for.
    grown: Option<(Leaf, i32, Mood)>,
    /// Its last picture showed it bent by a wave.
    bent: bool,
}

impl Blade {
    /// Its new picture, unless the last one still fits. The leaf grows again if it has another size
    /// now: while it goes from one to the other, the picture is stretched.
    #[expect(clippy::too_many_arguments, reason = "one frame's worth of a pad")]
    fn draw(
        &mut self,
        look: Look,
        place: Place,
        size: i32,
        scale: f32,
        mood: Mood,
        surface: &Surface,
        fresh: bool,
    ) -> Option<Vec<u8>> {
        let fits = matches!(&self.grown, Some((_, grown, of)) if (*grown, *of) == (size, mood));
        if !fits {
            let leaf = Leaf::new(look, size as f32, scale, mood);
            self.grown = Some((leaf, size, mood));
        }
        if fits && !fresh {
            return None;
        }
        let moves = surface.moves(place.spot, size as f32);
        if fits && !moves && !self.bent {
            return None;
        }
        self.bent = moves;
        let (leaf, ..) = self.grown.as_ref()?;
        let mut pixels = Vec::new();
        leaf.draw(&surface.water, place.spot.x, place.spot.y, &mut pixels);
        Some(pixels)
    }
}

/// Makes the pictures of all pads fit the water of this frame. Each takes about a millisecond, so
/// they share the processors. `fresh` says that the water has moved since the last time.
pub fn draw_pads<'a>(
    pads: impl Iterator<Item = &'a mut Pad>,
    surface: &Surface,
    mood: Mood,
    fresh: bool,
    window: &mut Window,
) {
    let scale = window.scale_factor();
    let mut pads: Vec<&mut Pad> = pads.collect();
    let drawn: Vec<Option<Vec<u8>>> = std::thread::scope(|scope| {
        let work: Vec<_> = pads
            .iter_mut()
            .map(|pad| {
                let (look, place) = (pad.look, pad.place());
                let size = (pad.radius.goal() / 4.).ceil() as i32 * 4;
                let leaf = &mut pad.leaf;
                scope.spawn(move || leaf.draw(look, place, size, scale, mood, surface, fresh))
            })
            .collect();
        work.into_iter()
            .map(|work| work.join().ok().flatten())
            .collect()
    });
    for (pad, pixels) in pads.iter_mut().zip(drawn) {
        let (Some(pixels), Some((leaf, ..))) = (pixels, &pad.leaf.grown) else {
            continue;
        };
        let picture = surface::image_of(pixels, leaf.side(), leaf.side());
        if let Some(old) = std::mem::replace(&mut pad.picture, picture) {
            let _ = window.drop_image(old);
        }
    }
}

/// How a sheet stands with its transfer.
#[derive(Clone, Copy, Debug, PartialEq)]
enum Leg {
    /// On its way, or waiting to be.
    Out,
    /// It turned round, and drifts back to who sent it.
    Back,
    /// It has come to its rest and fades there.
    Rest,
}

/// What a step of a sheet brought about.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Reached {
    /// It came up where its way starts.
    Surfaced,
    /// It is over there: the biggest drop there is.
    Landed,
    /// It turned round.
    Turned,
    /// Nothing of it is left to see.
    Done,
}

/// Where a sheet was let go, while it sinks there.
struct Fell {
    at: Spot,
    open: Spring,
    /// For how many seconds.
    since: f32,
}

/// What sank under a pad comes up at yours after this many seconds.
const UNDER: f32 = 0.12;

/// The sheet of one transfer.
pub struct Sheet {
    pub id: TransferId,
    crossing: Crossing,
    leg: Leg,
    fell: Option<Fell>,
    open: Spring,
    turn: Spring,
    /// It lies a little askew, each in its own way.
    pub askew: f32,
    route: Route,
    /// How far its way swings out now. The others may come and go while it is under way.
    lean: Spring,
    pub focus: FocusHandle,
    pub stop: FocusHandle,
    /// Since when it has been under the pointer.
    pub hovered: Option<Moment>,
    /// The slip that can stop it.
    pub tag: Tag,
}

impl Sheet {
    pub fn new(id: TransferId, route: Route, cx: &mut App) -> Self {
        let mut open = Spring::at(0., OPEN);
        open.go(1.);
        Self {
            id,
            crossing: Crossing::default(),
            leg: Leg::Out,
            fell: None,
            open,
            turn: Spring::at(0., AFLOAT),
            askew: askew(id),
            route,
            lean: Spring::at(route.lean, AFLOAT),
            focus: cx.focus_handle(),
            stop: cx.focus_handle(),
            hovered: None,
            tag: Tag::default(),
        }
    }

    /// It was let go at `spot`. It sinks there, and comes up where its way starts: what slid back
    /// from somebody over the water would look refused.
    pub fn fell_at(&mut self, spot: Spot) {
        let mut open = Spring::at(1., QUICK);
        open.go(0.);
        self.fell = Some(Fell {
            at: spot,
            open,
            since: 0.,
        });
    }

    /// Where it sinks, and how much of it is still to see there.
    pub fn sinking(&self) -> Option<(Spot, f32)> {
        let fell = self.fell.as_ref()?;
        Some((fell.at, fell.open.value().clamp(0., 1.)))
    }

    /// Whether it lies where its way starts, or further on.
    pub fn is_up(&self) -> bool {
        self.fell.as_ref().is_none_or(|fell| fell.since >= UNDER)
    }

    pub fn route(&self) -> Route {
        Route {
            lean: self.lean.value(),
            ..self.route
        }
    }

    /// The others have moved, and it keeps clear of them another way.
    pub fn lean(&mut self, route: Route) {
        self.route = route;
        self.lean.go(route.lean);
    }

    pub fn spot(&self, way: &Way) -> Spot {
        way.at(self.crossing.part())
    }

    /// Whether it makes a wake now.
    pub fn wakes(&self) -> bool {
        self.crossing.moves() && self.leg != Leg::Rest
    }

    pub fn is_out(&self) -> bool {
        self.leg == Leg::Out
    }

    pub fn strength(&self) -> f32 {
        self.open.value().clamp(0., 1.)
    }

    pub fn turn(&self) -> f32 {
        self.askew + self.turn.value()
    }

    /// How much of what is written on it can be seen: nothing while it turns round.
    pub fn label(&self) -> f32 {
        1. - (self.turn.value() / 0.6).clamp(0., 1.)
    }

    /// Lets time pass for one that was let go. `Some` while it isn't up yet, or comes up right now.
    fn sink(&mut self, seconds: f32) -> Option<(bool, Option<Reached>)> {
        let fell = self.fell.as_mut()?;
        let was_under = fell.since < UNDER;
        fell.since += seconds;
        let sinks = fell.open.step(seconds, PART);
        if fell.since < UNDER {
            return Some((true, None));
        }
        if !sinks {
            self.fell = None;
        }
        was_under.then_some((true, Some(Reached::Surfaced)))
    }

    /// Lets time pass, and says whether it still moves and what came of it.
    pub fn step(
        &mut self,
        transfer: &Transfer,
        way: &Way,
        seconds: f32,
    ) -> (bool, Option<Reached>) {
        if let Some(sinks) = self.sink(seconds) {
            return sinks;
        }
        let mut moves = self.fell.is_some();
        let mut reached = None;
        for spring in [&mut self.open, &mut self.turn, &mut self.lean] {
            moves |= spring.step(seconds, PART);
        }
        match self.leg {
            Leg::Out => match &transfer.stage {
                Stage::Over(Outcome::Arrived { .. }) => {
                    self.crossing.step(1., way, seconds);
                    moves = true;
                    if self.crossing.part() >= 1. {
                        self.leg = Leg::Rest;
                        self.open.go_as(0., SINK);
                        reached = Some(Reached::Landed);
                    }
                }
                Stage::Over(_) => {
                    self.leg = Leg::Back;
                    self.turn.go(PI);
                    moves = true;
                    reached = Some(Reached::Turned);
                }
                _ => {
                    self.crossing.step(transfer.part(), way, seconds);
                    moves |= self.crossing.moves();
                }
            },
            Leg::Back => {
                moves = true;
                let home = self.crossing.back(way, seconds);
                if home && self.turn.value() > PI * 0.96 {
                    self.leg = Leg::Rest;
                    self.open.go_as(0., SINK);
                }
            }
            Leg::Rest => {
                moves = true;
                if self.open.value() <= 0.02 {
                    reached = Some(Reached::Done);
                }
            }
        }
        (moves, reached)
    }

    /// The same for less motion: it goes from one place and comes at the next. There are three: at
    /// its start, in the middle, and there.
    pub fn step_still(&mut self, transfer: &Transfer, seconds: f32) -> (bool, Option<Reached>) {
        if let Some(sinks) = self.sink(seconds) {
            return sinks;
        }
        self.lean.finish();
        let moves = self.open.step(seconds, PART) || self.fell.is_some();
        if self.leg == Leg::Rest {
            let done = self.open.value() <= 0.02;
            return (true, done.then_some(Reached::Done));
        }
        let arrived = matches!(transfer.stage, Stage::Over(Outcome::Arrived { .. }));
        let to = match transfer.stage {
            Stage::Over(Outcome::Arrived { .. }) => 1.,
            Stage::Moving => 0.5,
            // Also when it is asked again, because the other side has to begin afresh.
            Stage::Asking => 0.,
            _ => self.crossing.part(),
        };
        if to != self.crossing.part() {
            self.open.go_as(0., SINK);
            if self.open.value() <= 0.02 {
                self.crossing = Crossing::at(to);
                self.open.go_as(1., OPEN);
                // What came to us comes up at the shore instead.
                if arrived && !transfer.sending() {
                    return (true, Some(Reached::Landed));
                }
            }
            return (true, None);
        }
        if transfer.is_over() && (!arrived || self.open.value() > 0.98) {
            self.leg = Leg::Rest;
            self.open.go_as(0., SINK);
            let reached = if arrived {
                Reached::Landed
            } else {
                Reached::Turned
            };
            return (true, Some(reached));
        }
        (moves || transfer.is_over(), None)
    }
}

/// Files that came, afloat at the shore.
pub struct Rest {
    pub id: TransferId,
    x: Spring,
    y: Spring,
    open: Spring,
    /// The pink at its edge, while it is new.
    glow: Spring,
    pub askew: f32,
    /// To your left, rather than to your right.
    pub left: bool,
    /// The window is too narrow for it now.
    pub hidden: bool,
    pub focus: FocusHandle,
    pub reveal: FocusHandle,
    pub hovered: bool,
}

impl Rest {
    /// It lies at `spot`, or with less motion comes up where it belongs.
    pub fn new(id: TransferId, spot: Spot, left: bool, still: bool, cx: &mut App) -> Self {
        let mut open = Spring::at(if still { 0. } else { 1. }, OPEN);
        open.go(1.);
        Self {
            id,
            x: Spring::at(spot.x, AFLOAT),
            y: Spring::at(spot.y, AFLOAT),
            open,
            glow: Spring::at(1., AFLOAT),
            askew: askew(id),
            left,
            hidden: false,
            focus: cx.focus_handle(),
            reveal: cx.focus_handle(),
            hovered: false,
        }
    }

    pub fn go(&mut self, spot: Spot) {
        self.x.go(spot.x);
        self.y.go(spot.y);
    }

    pub fn spot(&self) -> Spot {
        Spot::new(self.x.value(), self.y.value())
    }

    pub fn goal(&self) -> Spot {
        Spot::new(self.x.goal(), self.y.goal())
    }

    pub fn glow(&self) -> f32 {
        self.glow.value().clamp(0., 1.)
    }

    /// It has been seen.
    pub fn cool(&mut self) {
        self.glow.go_as(0., gpui::SpringConfig::new(9., 6., 1.));
    }

    pub fn is_new(&self) -> bool {
        self.glow.goal() > 0.
    }

    pub fn strength(&self) -> f32 {
        if self.hidden {
            return 0.;
        }
        self.open.value().clamp(0., 1.)
    }

    /// The window has another size, so it is there at once.
    pub fn finish(&mut self) {
        self.x.finish();
        self.y.finish();
    }

    /// How fast it goes, in pixels a second, for its wake.
    pub fn is_adrift(&self) -> bool {
        self.spot().distance(self.goal()) > 6.
    }

    pub fn step(&mut self, seconds: f32, still: bool) -> bool {
        if still {
            self.x.finish();
            self.y.finish();
        }
        let mut moves = self.x.step(seconds, PIXEL);
        moves |= self.y.step(seconds, PIXEL);
        moves |= self.open.step(seconds, PART);
        moves | self.glow.step(seconds, PART)
    }
}

/// How crooked a sheet lies: a few degrees, by its id.
fn askew(id: TransferId) -> f32 {
    let part = f32::from(id.0[0] ^ id.0[7]) / 127.5 - 1.;
    (part * 3.4 + part.signum() * 1.2).to_radians()
}

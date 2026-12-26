//! The slip beside a sheet under way: what it is, and the way to stop it. It hangs at its sheet, and
//! holds still for a pointer that goes to it, for nobody should have to chase a button.

use std::time::Duration;

use gpui::{
    AnyElement, Context, FontWeight, IntoElement, MouseButton, Role, Window, canvas, div,
    prelude::*, px,
};
use pond_core::api::TransferId;

use crate::afloat::Sheet;
use crate::cards::{Kind, button};
use crate::clock::Moment;
use crate::layout::Spot;
use crate::motion::{QUICK, Spring};
use crate::paper;
use crate::pond::Transfer;
use crate::scene::{HAND, at_key};
use crate::theme::Theme;
use crate::view::PondView;
use crate::words;

/// How big it is, once the size of the files is known.
const SIZE: (f32, f32) = (196., 48.);
/// From the middle of its sheet to its near edge. It starts under the edge of what belongs to the
/// sheet for the pointer, so that the pointer gets there without a gap.
const NEAR: f32 = paper::FILE.0 / 2. + HAND - 6.;
const UP: f32 = paper::FILE.1 / 2. + 2.;
/// The least water between it and the window's edge.
const AIR: f32 = 12.;
/// How fast it catches up with its sheet, a second.
const CATCHES_UP: f32 = 14.;
/// Less than this can't be seen.
const PART: f32 = 0.002;
const SEEN: f32 = 0.01;

/// How long it stays for a pointer that is on neither it nor its sheet, but may be on the way.
const GRACE: Duration = Duration::from_millis(150);
/// How long a pointer that lies still has to be over a sheet that comes by.
const RESTS: Duration = Duration::from_millis(250);

/// Where the slip of a sheet is, and how much of it there is to see.
pub struct Tag {
    open: Spring,
    /// Its upper left.
    at: Spot,
    /// How far it is from its place beside the sheet.
    behind: Spot,
    is_right: bool,
    holds: bool,
    /// The pointer is on it.
    pub hovered: bool,
}

impl Default for Tag {
    fn default() -> Self {
        Self {
            open: Spring::at(0., QUICK),
            at: Spot::default(),
            behind: Spot::default(),
            is_right: true,
            holds: false,
            hovered: false,
        }
    }
}

impl Tag {
    /// Whether there is anything of it to see.
    pub fn is_shown(&self) -> bool {
        self.open.value() > SEEN
    }

    pub fn strength(&self) -> f32 {
        self.open.value().clamp(0., 1.)
    }

    /// Lets it come beside a sheet at `sheet`, on the side where it hides fewer of the `others`.
    fn come(&mut self, sheet: Spot, others: &[Spot], width: f32) {
        self.is_right = match (fits(sheet, true, width), fits(sheet, false, width)) {
            (true, false) => true,
            (false, true) => false,
            _ => hides(sheet, true, others) <= hides(sheet, false, others),
        };
        self.at = place(sheet, self.is_right);
        self.behind = Spot::default();
        self.holds = false;
    }

    /// Lets it come if it is `wanted`, or go.
    fn step(&mut self, wanted: bool, seconds: f32) -> bool {
        self.open.go(if wanted { 1. } else { 0. });
        let moves = self.open.step(seconds, PART);
        if !self.is_shown() {
            // Nobody tells it that the pointer left once it isn't there.
            self.hovered = false;
        }
        moves
    }

    /// Goes with its sheet, which is at `sheet` now, unless it `holds` still. Says whether it still
    /// has to catch up.
    fn follow(&mut self, sheet: Spot, holds: bool, width: f32, seconds: f32) -> bool {
        let held = std::mem::replace(&mut self.holds, holds);
        if holds {
            return false;
        }
        let turns = !fits(sheet, self.is_right, width) && fits(sheet, !self.is_right, width);
        self.is_right ^= turns;
        let to = place(sheet, self.is_right);
        if held || turns {
            self.behind = Spot::new(self.at.x - to.x, self.at.y - to.y);
        }
        let left = (-CATCHES_UP * seconds).exp();
        self.behind = Spot::new(self.behind.x * left, self.behind.y * left);
        let catches_up = self.behind.distance(Spot::default()) > 0.1;
        if !catches_up {
            self.behind = Spot::default();
        }
        self.at = Spot::new(to.x + self.behind.x, to.y + self.behind.y);
        catches_up
    }
}

/// Its upper left beside a sheet at `sheet`.
fn place(sheet: Spot, is_right: bool) -> Spot {
    let x = if is_right {
        sheet.x + NEAR
    } else {
        sheet.x - NEAR - SIZE.0
    };
    Spot::new(x, sheet.y - UP)
}

fn fits(sheet: Spot, is_right: bool, width: f32) -> bool {
    let left = place(sheet, is_right).x;
    left >= AIR && left + SIZE.0 + AIR <= width
}

/// How many of the `others` it would lie on.
fn hides(sheet: Spot, is_right: bool, others: &[Spot]) -> usize {
    let at = place(sheet, is_right);
    let (w, h) = paper::FILE;
    let lies_on = |other: &&Spot| {
        (other.x - at.x - SIZE.0 / 2.).abs() < (SIZE.0 + w) / 2.
            && (other.y - at.y - SIZE.1 / 2.).abs() < (SIZE.1 + h) / 2.
    };
    others.iter().filter(lies_on).count()
}

/// Whose slip is shown now. There is never more than one.
pub struct Tagged {
    pub id: TransferId,
    /// Where the pointer was when it was last on the sheet. If it is elsewhere now it went there
    /// itself, and it wasn't the sheet that left.
    from: Spot,
    /// Since when the pointer has been on neither the sheet nor the slip.
    left: Option<Moment>,
}

impl PondView {
    /// The slips that stop a sheet: whose comes, whose goes, and where they are.
    pub fn pass_tags(&mut self, seconds: f32, now: Moment, still: bool, window: &Window) -> bool {
        let pointer = window.mouse_position();
        let pointer = Spot::new(pointer.x.into(), pointer.y.into());
        let (pointed, mut moves) = self.pointed_sheet(now, pointer);
        let has_focus = |s: &&Sheet| s.focus.is_focused(window) || s.stop.is_focused(window);
        let focused = self.sheets.iter().find(has_focus).map(|sheet| sheet.id);
        let wanted = if window.last_input_was_keyboard() {
            focused.or(pointed)
        } else {
            pointed.or(focused)
        };
        let wanted = wanted.filter(|id| {
            let mut sheets = self.sheets.iter();
            let is_out = sheets.any(|s| s.id == *id && s.is_out() && s.is_up());
            let is_under_way = self.pond.transfer(*id).is_some_and(|t| !t.is_over());
            self.card.is_none() && is_out && is_under_way
        });
        if self.tagged.as_ref().map(|tagged| tagged.id) != wanted {
            self.tagged = wanted.map(|id| Tagged {
                id,
                from: pointer,
                left: None,
            });
        }
        let holds = pointed.is_some()
            && pointed == wanted
            && self.tagged.as_ref().is_some_and(|t| t.from != pointer);
        let spots: Vec<Option<Spot>> = self.sheets.iter().map(|s| self.rides_at(s)).collect();
        let width = self.size.0;
        for (at, sheet) in self.sheets.iter_mut().enumerate() {
            let Some(spot) = spots[at] else { continue };
            let is_wanted = wanted == Some(sheet.id);
            let tag = &mut sheet.tag;
            if is_wanted && !tag.is_shown() {
                let others = spots.iter().enumerate().filter(|(other, _)| *other != at);
                let others: Vec<Spot> = others.filter_map(|(_, spot)| *spot).collect();
                tag.come(spot, &others, width);
            }
            moves |= tag.step(is_wanted, seconds);
            // While it goes it does what it did.
            let holds = if is_wanted { holds } else { tag.holds };
            let rush = if still { f32::INFINITY } else { seconds };
            moves |= tag.is_shown() && tag.follow(spot, holds, width, rush);
        }
        moves
    }

    /// The sheet that is meant by whoever points at it or at its slip, and whether that may change
    /// with nothing but time.
    fn pointed_sheet(&mut self, now: Moment, pointer: Spot) -> (Option<TransferId>, bool) {
        if let Some(sheet) = self.sheets.iter().find(|sheet| sheet.tag.hovered) {
            if let Some(tagged) = &mut self.tagged {
                tagged.left = None;
            }
            return (Some(sheet.id), false);
        }
        // Of a pile only the topmost is meant.
        let top = self.sheets.iter().rfind(|sheet| sheet.hovered.is_some());
        if let Some(tagged) = &mut self.tagged {
            if top.is_some_and(|sheet| sheet.id == tagged.id) {
                tagged.left = None;
                tagged.from = pointer;
                return (Some(tagged.id), false);
            }
            // Perhaps it is on its way to the slip, over the water or over other sheets.
            let left = *tagged.left.get_or_insert(now);
            if now.saturating_sub(left) < GRACE {
                return (Some(tagged.id), true);
            }
        }
        let Some((top, since)) = top.and_then(|sheet| Some((sheet, sheet.hovered?))) else {
            return (None, false);
        };
        // A slip comes when the pointer goes to a sheet, and not at once when a sheet comes by under
        // a pointer that lies still.
        let is_meant = self.moved >= since || now.saturating_sub(since) >= RESTS;
        (is_meant.then_some(top.id), !is_meant)
    }

    /// Where a sheet is, and where the water carries it.
    pub fn rides_at(&self, sheet: &Sheet) -> Option<Spot> {
        let on_water = sheet.spot(&self.way(self.pond.transfer(sheet.id)?, sheet));
        let ride = self.surface.ride(on_water);
        Some(Spot::new(on_water.x + ride.x, on_water.y + ride.y))
    }

    /// The slips, over everything that floats. The one that is meant lies over one that still goes.
    pub fn render_tags(&self, theme: &Theme, cx: &mut Context<Self>) -> Vec<AnyElement> {
        let meant = self.tagged.as_ref().map(|tagged| tagged.id);
        let mut shown: Vec<(usize, &Sheet)> = self.sheets.iter().enumerate().collect();
        shown.retain(|(_, sheet)| sheet.tag.is_shown());
        shown.sort_by_key(|(_, sheet)| Some(sheet.id) == meant);
        shown
            .into_iter()
            .filter_map(|(index, sheet)| {
                let transfer = self.pond.transfer(sheet.id)?;
                let tag = self.render_tag(transfer, sheet, index, theme, cx);
                Some(tag.into_any_element())
            })
            .collect()
    }

    fn render_tag(
        &self,
        transfer: &Transfer,
        sheet: &Sheet,
        index: usize,
        theme: &Theme,
        cx: &mut Context<Self>,
    ) -> impl IntoElement + use<> {
        let id = transfer.id;
        let theme = *theme;
        let tag = &sheet.tag;
        let what = words::what(&transfer.contents);
        // Not told before it is counted.
        let size = (transfer.contents.bytes > 0).then(|| words::how_much(&transfer.contents));
        div()
            .id(("tag", at_key(id.0)))
            .debug_selector(|| "tag".into())
            .absolute()
            .left(px(tag.at.x))
            .top(px(tag.at.y))
            .w(px(SIZE.0))
            .opacity(tag.strength())
            // Nothing that lies under it is meant.
            .occlude()
            .on_hover(cx.listener(move |this, over: &bool, _, cx| {
                if let Some(sheet) = this.sheets.iter_mut().find(|sheet| sheet.id == id) {
                    sheet.tag.hovered = *over;
                    cx.notify();
                }
            }))
            .on_mouse_down(
                MouseButton::Left,
                cx.listener(|this, _, window, cx| window.focus(&this.handles.root, cx)),
            )
            .child(
                canvas(
                    |_, _, _| {},
                    move |bounds, (), window, _| {
                        let sheet = paper::Sheet::filling(bounds, 0.);
                        sheet.paint_shadow(9., theme.shadow, window);
                        sheet.paint(&theme, 0., window);
                    },
                )
                .absolute()
                .inset_0(),
            )
            .child(
                div()
                    .relative()
                    .flex()
                    .items_center()
                    .gap(px(8.))
                    .pl(px(12.))
                    .pr(px(8.))
                    .py(px(8.))
                    .text_color(theme.paper_ink)
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .child(
                                div()
                                    .text_size(px(12.))
                                    .line_height(px(16.))
                                    .font_weight(FontWeight::SEMIBOLD)
                                    .whitespace_nowrap()
                                    .overflow_hidden()
                                    .text_ellipsis_middle()
                                    .child(what.clone()),
                            )
                            .children(size.map(|size| {
                                div()
                                    .text_size(px(12.))
                                    .line_height(px(16.))
                                    .text_color(theme.paper_soft)
                                    .child(size)
                            })),
                    )
                    .child(
                        button(
                            ("stop", at_key(id.0)),
                            "Stop",
                            Kind::Plain,
                            &sheet.stop,
                            31 + 2 * index as isize,
                            &theme,
                        )
                        .debug_selector(|| "stop".into())
                        .role(Role::Button)
                        .aria_label(format!("Stop {what}"))
                        .h(px(26.))
                        .px(px(10.))
                        .on_click(cx.listener(move |this, _, _, cx| this.cancel(id, cx))),
                    ),
            )
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn it_comes_on_the_side_that_has_room_and_hides_fewer() {
        let side = |x: f32, others: &[f32]| {
            let others: Vec<Spot> = others.iter().map(|x| Spot::new(*x, 400.)).collect();
            let mut tag = Tag::default();
            tag.come(Spot::new(x, 400.), &others, 860.);
            tag.is_right
        };
        assert!(side(430., &[]));
        assert!(!side(430., &[480.]));
        assert!(side(430., &[380., 480.]));
        assert!(!side(430., &[380., 480., 520.]));
        // Never over the edge, whatever it hides there.
        assert!(!side(700., &[650., 600.]));
        assert!(side(150., &[200., 250.]));
    }

    #[test]
    fn it_glides_to_the_other_side_where_the_window_ends() {
        let mut tag = Tag::default();
        let mut sheet = Spot::new(600., 300.);
        tag.come(sheet, &[], 860.);
        assert!(tag.is_right);
        let mut before = tag.at;
        for _ in 0..80 {
            sheet.x += 1.;
            tag.follow(sheet, false, 860., 1. / 60.);
            // Seen red: there at once.
            assert!((tag.at.x - before.x).abs() < 60.);
            before = tag.at;
        }
        assert!(!tag.is_right && tag.at.x + SIZE.0 < sheet.x);
    }
}

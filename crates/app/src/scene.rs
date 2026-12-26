//! What the window looks like: the water, and on it the pads, the sheets, the shore and the words.

use gpui::{
    AnyElement, ClickEvent, Context, CursorStyle, DispatchPhase, Div, DragMoveEvent, ExternalPaths,
    FocusHandle, FontWeight, Hsla, IntoElement, MouseButton, MouseMoveEvent, MouseUpEvent, Render,
    Role, SharedString, Stateful, TextRun, WeakEntity, Window, canvas, div, prelude::*, px,
};
use pond_core::api::DeviceKind;

use crate::actions::{
    CloseWindow, GoDown, GoLeft, GoRight, GoUp, Minimize, Next, OpenSettings, Paste, Previous,
    PutAway, Quit, SendFiles, Zoom,
};
use crate::afloat::{LEADING, Pad, Rest, UNDER_ICON};
use crate::cards::{Kind, button, on_pixel, tabular};
use crate::clock;
use crate::flow::{REST_ROOM, has_keyboard, size_of};
use crate::icons::{Icon, icon};
use crate::layout::{self, Place, Spot};
use crate::paper;
use crate::pond::Transfer;
use crate::surface;
use crate::theme::{self, Theme};
use crate::view::PondView;
use crate::words;

impl Render for PondView {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let viewport = window.viewport_size();
        let (w, h) = (viewport.width.into(), viewport.height.into());
        let mood = theme::mood(window.appearance());
        self.fit(w, h, mood, window, cx);
        if !cx.has_active_drag() {
            self.held = None;
        }
        self.deal(window, cx);
        if self.pass(window, cx) {
            window.request_animation_frame();
        }
        let theme = Theme::of(mood);
        let picture = self.surface.picture(window);
        // While a question is open, only it can be reached with Tab.
        let open = self.card.is_none();
        let view = cx.weak_entity();
        let (pads, words) = self.render_pads(&theme, open, window, cx);

        div()
            .id("pond")
            .role(Role::Application)
            .aria_label("Pond")
            .key_context("Pond")
            .track_focus(&self.handles.root)
            .size_full()
            .relative()
            .overflow_hidden()
            .text_color(theme.ink)
            .on_action(cx.listener(|this, _: &SendFiles, window, cx| {
                let to = this.focused_pad(window);
                this.pick(to, window, cx);
            }))
            .on_action(cx.listener(|this, _: &Paste, window, cx| this.paste(window, cx)))
            .on_action(cx.listener(|this, _: &OpenSettings, _, cx| this.toggle_settings(cx)))
            .on_action(cx.listener(|this, _: &PutAway, window, cx| this.put_away(window, cx)))
            .on_action(cx.listener(|this, _: &CloseWindow, window, cx| {
                if !crate::STAYS {
                    cx.defer(|cx| cx.dispatch_action(&Quit));
                    return;
                }
                this.closed(window, cx);
                window.remove_window();
            }))
            .on_action(cx.listener(|_, _: &Minimize, window, _| window.minimize_window()))
            .on_action(cx.listener(|_, _: &Zoom, window, _| window.zoom_window()))
            .on_action(cx.listener(|_, _: &Next, window, cx| window.focus_next(cx)))
            .on_action(cx.listener(|_, _: &Previous, window, cx| window.focus_prev(cx)))
            .on_action(cx.listener(|this, _: &GoLeft, window, cx| this.go(-1., 0., window, cx)))
            .on_action(cx.listener(|this, _: &GoRight, window, cx| this.go(1., 0., window, cx)))
            .on_action(cx.listener(|this, _: &GoUp, window, cx| this.go(0., -1., window, cx)))
            .on_action(cx.listener(|this, _: &GoDown, window, cx| this.go(0., 1., window, cx)))
            .on_drag_move(
                cx.listener(|this, event: &DragMoveEvent<ExternalPaths>, _, cx| {
                    let at = event.event.position;
                    let paths = event.drag(cx).paths().to_vec();
                    this.hold(Spot::new(at.x.into(), at.y.into()), paths, cx);
                }),
            )
            .on_mouse_move(cx.listener(|this, event: &MouseMoveEvent, _, cx| {
                let at = event.position;
                this.pointed(Spot::new(at.x.into(), at.y.into()), cx);
            }))
            .on_mouse_down(
                MouseButton::Left,
                cx.listener(|this, _, window, cx| {
                    if this.settings_open {
                        this.settings_open = false;
                        cx.notify();
                    }
                    window.focus(&this.handles.root, cx);
                }),
            )
            .child(
                canvas(
                    |_, _, _| {},
                    move |bounds, (), window, _| {
                        catch_drops(view, window);
                        if let Some(picture) = picture {
                            let middle = Spot::new(w / 2., h / 2.);
                            let (w, h) = (bounds.size.width, bounds.size.height);
                            // A pixel beyond each edge: a small picture shares its texture with
                            // others, and its own edge blends with theirs.
                            let past = px(2.);
                            let (w, h) = ((w + past).into(), (h + past).into());
                            surface::paint(picture, middle, w, h, window);
                        }
                    },
                )
                .absolute()
                .inset_0(),
            )
            .map(|pond| {
                #[cfg(windows)]
                let pond = pond.child(crate::caption::handle());
                pond
            })
            .children(self.render_welcome(&theme, cx))
            .children(self.render_hint())
            .children(pads)
            .children(self.render_mine(&theme, open, window, cx))
            .children(self.render_rests(&theme, open, window, cx))
            .children(self.render_sheets(&theme, open, window, cx))
            .children(words)
            .children(self.render_waiting(&theme, window))
            .children(self.render_slip(cx))
            .children(self.render_tags(&theme, cx))
            .child(self.render_cards(window, cx))
            .map(|pond| {
                #[cfg(windows)]
                let pond = pond.child(crate::caption::buttons(&theme, window, cx));
                pond
            })
    }
}

impl PondView {
    /// Goes to the pad that lies in that direction, from the one with the focus or from yours.
    fn go(&mut self, dx: f32, dy: f32, window: &mut Window, cx: &mut Context<Self>) {
        if self.card.is_some() {
            return;
        }
        let Some(mine) = &self.mine else { return };
        let from = self.pads.iter().find(|pad| pad.focus.is_focused(window));
        let from = from.unwrap_or(mine);
        let others: Vec<_> = self
            .pads
            .iter()
            .chain([mine])
            .filter(|pad| pad.id != from.id && !pad.sinking)
            .map(|pad| (pad.id, pad.goal().spot))
            .collect();
        let to = layout::beside(from.goal().spot, &others, dx, dy);
        let pad = self
            .pads
            .iter()
            .chain([mine])
            .find(|pad| Some(pad.id) == to);
        if let Some(pad) = pad {
            window.focus(&pad.focus, cx);
            cx.notify();
        }
    }

    /// What is written on the open water while nobody is here.
    fn render_welcome(
        &self,
        theme: &Theme,
        cx: &mut Context<Self>,
    ) -> Option<impl IntoElement + use<>> {
        let seen = self.welcome.value();
        if seen < 0.01 {
            return None;
        }
        let trouble = self.pond.trouble.as_ref();
        let can_help = trouble.and_then(words::remedy).is_some();
        let trouble = trouble.and_then(words::trouble);
        let (title, detail) = match (&self.broken, trouble) {
            (Some(why), _) => ("Pond couldn’t start", why.as_str()),
            (None, Some(trouble)) => trouble,
            (None, None) => (
                "Nobody else is here yet",
                "Open Pond on another computer on this network.",
            ),
        };
        let (_, h) = self.size;
        Some(
            div()
                .id("welcome")
                .opacity(seen.min(1.))
                .role(Role::Status)
                .aria_label(format!("{title}. {detail}"))
                .absolute()
                .left_0()
                .w_full()
                .top(px(h * 0.34))
                .px(px(32.))
                .flex()
                .flex_col()
                .items_center()
                .gap(px(6.))
                .text_center()
                .child(
                    div()
                        .text_size(px(19.))
                        .line_height(px(25.))
                        .font_weight(FontWeight::SEMIBOLD)
                        .child(title),
                )
                .child(
                    div()
                        .max_w(px(400.))
                        .text_size(px(13.))
                        .line_height(px(19.))
                        .child(detail.to_owned()),
                )
                .when(can_help && self.broken.is_none(), |welcome| {
                    welcome.child(
                        button(
                            "remedy",
                            words::REMEDY,
                            Kind::Lotus,
                            &self.handles.remedy,
                            5,
                            theme,
                        )
                        .mt(px(10.))
                        .on_click(cx.listener(|this, _, _, cx| this.open_remedy(cx))),
                    )
                }),
        )
    }

    /// One line on the water over your own pad: what can be done here.
    fn render_hint(&self) -> Option<impl IntoElement + use<>> {
        let (text, seen) = self.hint.now()?;
        let (w, h) = self.size;
        let middle = layout::words_over_you(w, h);
        Some(
            div()
                .id("hint")
                .debug_selector(|| "hint".into())
                .role(Role::Status)
                .aria_label(text.clone())
                .absolute()
                .left_0()
                .w_full()
                .top(px((middle.y - 9.).round()))
                .text_center()
                .text_size(px(13.))
                .line_height(px(18.))
                .whitespace_nowrap()
                .opacity(seen)
                .child(text.clone()),
        )
    }

    /// The pads, and apart from them the words that must lie over a sheet that passes.
    fn render_pads(
        &self,
        theme: &Theme,
        reachable: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> (Vec<AnyElement>, Vec<Div>) {
        let now = clock::now();
        // Tab goes over the pads as one reads: from the top, and from the left.
        let mut order: Vec<usize> = (0..self.pads.len()).collect();
        order.sort_by_key(|&at| {
            let Place { spot, radius } = self.pads[at].goal();
            ((spot.y / radius.max(1.)) as i32, spot.x as i32)
        });
        let mut over = Vec::new();
        let pads = order
            .into_iter()
            .enumerate()
            .filter_map(|(index, at)| {
                let pad = &self.pads[at];
                let id = pad.id;
                let name = pad.name.clone();
                let held_for = self.held.as_ref().is_some_and(|h| h.target == Some(id));
                let status = if held_for {
                    Some(("Let go to send".to_owned(), String::new()))
                } else {
                    self.pond.status(id, now, false)
                };
                let said = match &status {
                    Some((one, two)) if two.is_empty() => format!("{name}. {one}"),
                    Some((one, two)) => format!("{name}. {one}, {two}"),
                    None => name.clone(),
                };
                let is_short = pad.is_brief() && status.is_some();
                let words = PadWords {
                    name: if is_short {
                        words::person(&name).to_owned()
                    } else {
                        name
                    },
                    // Where there is little room, what goes on matters more than the whole name.
                    most: match (is_short, &status) {
                        (true, _) => 1,
                        (false, Some(_)) => 2,
                        (false, None) => 3,
                    },
                    // Away from the notch.
                    up: 0.20 * pad.look.turn.sin(),
                };
                let (leaf, words) = self.render_pad(pad, words, theme, window)?;
                over.extend(words);
                let element = leaf
                    .id(("pad", at_key(id.0)))
                    .role(Role::Button)
                    .aria_label(said)
                    .aria_description(if self.waiting.is_some() {
                        "Gives it what waits on the water"
                    } else {
                        "Picks files to send"
                    })
                    .track_focus(
                        &pad.focus
                            .clone()
                            .tab_index(10 + index as isize)
                            .tab_stop(reachable && !pad.sinking),
                    )
                    .when(!pad.sinking, |pad| {
                        pad.cursor_pointer()
                            .on_hover(cx.listener(move |this, over: &bool, _, cx| {
                                this.hovered =
                                    over.then_some(id).or(this.hovered.filter(|h| *h != id));
                                cx.notify();
                            }))
                            .on_click(cx.listener(move |this, click: &ClickEvent, window, cx| {
                                let pad = this.pads.iter().find(|pad| pad.id == id);
                                if pad.is_some_and(|pad| is_on(pad, click)) {
                                    this.choose(id, window, cx);
                                }
                            }))
                    });
                Some(element.into_any_element())
            })
            .collect();
        (pads, over)
    }

    fn render_mine(
        &self,
        theme: &Theme,
        reachable: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Option<impl IntoElement + use<>> {
        let pad = self.mine.as_ref()?;
        let me = self.pond.me.as_ref()?;
        let words = PadWords {
            name: me.name.clone(),
            most: 2,
            up: 0.36,
        };
        let (leaf, _) = self.render_pad(pad, words, theme, window)?;
        Some(
            leaf.id("mine")
                .role(Role::Button)
                .aria_label(format!("You, {}", me.name))
                .aria_description("Opens the settings")
                .aria_expanded(self.settings_open)
                .track_focus(&pad.focus.clone().tab_index(90).tab_stop(reachable))
                .cursor_pointer()
                .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
                .on_hover(cx.listener(|this, over: &bool, _, cx| {
                    this.hovers_mine = *over;
                    cx.notify();
                }))
                .on_click(cx.listener(|this, click: &ClickEvent, _, cx| {
                    if this.mine.as_ref().is_some_and(|pad| is_on(pad, click)) {
                        this.toggle_settings(cx);
                    }
                })),
        )
    }

    /// A leaf with what stands on it. The words come apart if a sheet passes under them.
    fn render_pad(
        &self,
        pad: &Pad,
        words: PadWords,
        theme: &Theme,
        window: &Window,
    ) -> Option<(Div, Option<Div>)> {
        let (picture, wide) = pad.picture()?;
        let place = pad.place();
        let ride = self.surface.ride(place.spot);
        let middle = Spot::new(place.spot.x + ride.x, place.spot.y + ride.y);
        let middle = on_pixel(middle, window);
        let radius = place.radius * pad.scale();
        let ring = focus_ring(&pad.focus, theme.ink, window);
        let picture = canvas(
            |_, _, _| {},
            move |bounds, (), window, _| {
                let middle = Spot::new(bounds.center().x.into(), bounds.center().y.into());
                surface::paint(picture, middle, wide, wide, window);
            },
        );
        let round = || {
            div()
                .absolute()
                .left(px(middle.x - radius))
                .top(px(middle.y - radius))
                .size(px(radius * 2.))
        };
        let leaf = round()
            .rounded_full()
            .child(
                div()
                    .absolute()
                    .inset_0()
                    .opacity(pad.strength())
                    .child(picture.absolute().inset_0()),
            )
            .when_some(ring, |pad, ring| {
                pad.child(
                    div()
                        .absolute()
                        .inset(px(-7.))
                        .rounded_full()
                        .border_2()
                        .border_color(ring),
                )
            });
        let is_mine = self.pond.me.as_ref().is_some_and(|me| me.id == pad.id);
        let is_passed = !is_mine
            && self.sheets.iter().any(|sheet| {
                self.pond.transfer(sheet.id).is_some_and(|transfer| {
                    let at = sheet.spot(&self.way(transfer, sheet));
                    transfer.with != pad.id && at.distance(place.spot) < radius + 30.
                })
            });
        let words = pad_words(pad, words, radius, theme, window);
        Some(if is_passed {
            (leaf, Some(round().child(words)))
        } else {
            (leaf.child(words), None)
        })
    }

    fn render_sheets(
        &self,
        theme: &Theme,
        reachable: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Vec<AnyElement> {
        let still = cx.reduce_motion();
        let mut elements = Vec::new();
        for (index, sheet) in self.sheets.iter().enumerate() {
            let Some(transfer) = self.pond.transfer(sheet.id) else {
                continue;
            };
            let way = self.way(transfer, sheet);
            let on_water = sheet.spot(&way);
            let ride = self.surface.ride(on_water);
            let at = Spot::new(on_water.x + ride.x, on_water.y + ride.y);
            let turn = sheet.turn() + self.surface.lean(on_water);
            let id = sheet.id;
            // With less motion the sheet itself tells how far it is.
            let part =
                (still && transfer.arrived > 0 && !transfer.is_over()).then(|| transfer.part());
            let label =
                part.map_or_else(|| label_of(transfer), |part| format!("{:.0}%", part * 100.));
            let look = Look {
                label,
                label_strength: sheet.label(),
                several: transfer.contents.items > 1,
                folder: transfer.contents.folders > 0 && transfer.contents.items == 1,
                edge: 0.,
                part,
            };
            if let Some((fell, open)) = sheet.sinking() {
                let ghost = file_at(fell, sheet.askew, size_of(open, still), &look, theme);
                elements.push(ghost.opacity(open).into_any_element());
            }
            if !sheet.is_up() {
                continue;
            }
            let ring = focus_ring(&sheet.focus, theme.ink, window);
            let scale = size_of(sheet.strength(), still);
            let who = words::person(self.pond.name(transfer.with));
            let what = words::what(&transfer.contents);
            let said = if transfer.sending() {
                format!("{what}, on its way to {who}")
            } else {
                format!("{what}, on its way from {who}")
            };
            let element = file_at(at, turn, scale, &look, theme)
                .opacity(sheet.strength() * self.passes(transfer.with, on_water))
                .id(("sheet", at_key(id.0)))
                .role(Role::ProgressIndicator)
                .aria_label(said)
                .aria_numeric_value(f64::from(transfer.part() * 100.))
                .aria_min_numeric_value(0.)
                .aria_max_numeric_value(100.)
                .track_focus(
                    &sheet
                        .focus
                        .clone()
                        .tab_index(30 + 2 * index as isize)
                        .tab_stop(reachable),
                )
                .on_hover(cx.listener(move |this, over: &bool, _, cx| {
                    if let Some(sheet) = this.sheets.iter_mut().find(|sheet| sheet.id == id) {
                        sheet.hovered = over.then(clock::now);
                        cx.notify();
                    }
                }))
                .when_some(ring, |sheet, ring| sheet.child(file_ring(ring)));
            elements.push(element.into_any_element());
        }
        elements
    }

    /// What came, afloat at the shore beside you.
    fn render_rests(
        &self,
        theme: &Theme,
        reachable: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Vec<AnyElement> {
        // The newest first, for Tab too.
        let shown = self.rests.iter().rev().filter(|rest| !rest.hidden);
        let newest = shown.enumerate();
        newest
            .filter_map(|(index, rest)| {
                let received = self.pond.received().iter().find(|r| r.id == rest.id)?;
                let id = rest.id;
                let ride = self.surface.ride(rest.spot());
                let at = Spot::new(rest.spot().x + ride.x, rest.spot().y + ride.y);
                let turn = rest.askew + self.surface.lean(rest.spot());
                let what = words::what(&received.contents);
                let contents = &received.contents;
                let look = Look {
                    label: label(contents.items, contents.names.first()),
                    label_strength: 1.,
                    several: contents.items > 1,
                    folder: contents.folders > 0 && contents.items == 1,
                    edge: rest.glow(),
                    part: None,
                };
                let ring = focus_ring(&rest.focus, theme.ink, window);
                let shown =
                    rest.hovered || rest.focus.is_focused(window) || rest.reveal.is_focused(window);
                let caption = match contents.names.first() {
                    Some(name) if contents.items == 1 => words::shorten(name, 17),
                    _ => what.clone(),
                };
                // The caption stays put while its sheet rides the waves.
                let caption = div()
                    .absolute()
                    .left(px(HAND + (paper::FILE.0 - REST_ROOM) / 2.))
                    .w(px(REST_ROOM))
                    .top(px(HAND + paper::FILE.1 + 5.))
                    .text_center()
                    .text_size(px(12.))
                    .line_height(px(15.))
                    .whitespace_nowrap()
                    .text_color(theme.ink)
                    .opacity(settled(rest))
                    .child(caption);
                let element = file_at(at, turn, 1., &look, theme)
                    .id(("rest", at_key(id.0)))
                    .role(Role::Button)
                    .aria_label(format!("{what}, from {}", words::person(&received.from)))
                    .aria_description("Opens it")
                    .track_focus(
                        &rest
                            .focus
                            .clone()
                            .tab_index(60 + 2 * index as isize)
                            .tab_stop(reachable),
                    )
                    .cursor_pointer()
                    .on_hover(cx.listener(move |this, over: &bool, _, cx| {
                        if let Some(rest) = this.rests.iter_mut().find(|rest| rest.id == id) {
                            rest.hovered = *over;
                            cx.notify();
                        }
                    }))
                    .on_click(cx.listener(move |this, _, _, cx| this.open_received(id, false, cx)))
                    .child(caption)
                    .when_some(ring, |rest, ring| rest.child(file_ring(ring)))
                    .when(shown, |element| {
                        element.child(
                            reveal_button(index, &rest.reveal, reachable, theme).on_click(
                                cx.listener(move |this, _, _, cx| {
                                    cx.stop_propagation();
                                    this.open_received(id, true, cx);
                                }),
                            ),
                        )
                    });
                Some(element.into_any_element())
            })
            .collect()
    }

    /// The files that wait for somebody to be chosen.
    fn render_waiting(&self, theme: &Theme, _: &Window) -> Option<impl IntoElement + use<>> {
        let waiting = self.waiting.as_ref()?;
        let name = waiting
            .paths
            .first()
            .and_then(|path| path.file_name())
            .map(|name| name.to_string_lossy().into_owned());
        let on_water = waiting.at();
        let ride = self.surface.ride(on_water);
        let at = Spot::new(on_water.x + ride.x, on_water.y + ride.y);
        let look = Look {
            label: label(waiting.paths.len(), name.as_ref()),
            label_strength: 1.,
            several: waiting.paths.len() > 1,
            folder: false,
            edge: 0.,
            part: None,
        };
        let turn = -0.05 + self.surface.lean(on_water);
        Some(file_at(at, turn, 1., &look, theme))
    }
}

/// Whether a click met the leaf, and not only a corner of the square around it. A key always does.
fn is_on(pad: &Pad, click: &ClickEvent) -> bool {
    let at = click.mouse_position();
    at.is_none_or(|at| pad.covers(Spot::new(at.x.into(), at.y.into())))
}

/// Takes the files that are let go anywhere over the window.
///
/// Not with `on_drop`: GPUI holds nothing for hovered between a key press and the next move of the
/// pointer, so a file that came from a file manager after the user had typed something would be lost.
fn catch_drops(view: WeakEntity<PondView>, window: &mut Window) {
    window.on_mouse_event(move |event: &MouseUpEvent, phase, window, cx| {
        if phase != DispatchPhase::Capture || !cx.has_active_drag() {
            return;
        }
        let at = Spot::new(event.position.x.into(), event.position.y.into());
        let taken = view.update(cx, |view, cx| view.let_go(at, cx));
        if taken.unwrap_or(false) {
            cx.stop_active_drag(window);
            cx.stop_propagation();
        }
    });
}

struct PadWords {
    name: String,
    /// In how many lines the name may be told.
    most: usize,
    /// How far above the middle they stand, in radii.
    up: f32,
}

/// The words on a leaf, with the drawing of the device. The name glides when something comes to stand
/// under it, and what that is only fades.
fn pad_words(pad: &Pad, words: PadWords, radius: f32, theme: &Theme, window: &Window) -> Div {
    let (name_size, detail, icon_size) = pad.sizes();
    // As wide as the leaf is where the name stands, in as few lines as it fits in.
    let goal = pad.goal().radius;
    let less = if pad.is_small() { 7. } else { 12. };
    let wide = width_of(&words.name, name_size, window);
    let (mut room, mut lines, mut up) = (0., 0., words.up);
    while lines < words.most as f32 && wide > room * lines {
        lines += 1.;
        let high = lines * (name_size + 3.);
        if lines > 2. {
            // It needs the middle, where the leaf is wide.
            up *= 0.6;
        }
        let top = (icon_size + UNDER_ICON - high) / 2. - up * goal;
        // The letters don't fill their line.
        let line = top.abs().max((top + high).abs()) - 3.;
        room = 2. * (goal * goal - line * line).max(0.).sqrt() - less;
    }
    // No word is broken that the leaf has room for somewhere.
    let longest = unbroken(&words.name).map(|word| width_of(word, name_size, window));
    let longest = longest.fold(0., f32::max) + 1.;
    if longest <= goal * 2. - 10. {
        room = room.max(longest);
    }
    let (says, drawn, shift) = pad.saying();
    let kind = match pad.kind {
        DeviceKind::Laptop => Icon::Laptop,
        DeviceKind::Desktop => Icon::Desktop,
    };
    let line = |text: &String| {
        div()
            .text_size(px(detail))
            .line_height(px(detail + LEADING))
            .whitespace_nowrap()
            .font_features(tabular())
            .child(text.clone())
    };
    let (one, two) = &pad.said;
    div()
        .absolute()
        .left(px(radius - room / 2.))
        .w(px(room))
        .top(window.pixel_snap(px(-up * radius - shift)))
        .h(px(radius * 2.))
        .opacity(pad.words_strength())
        .flex()
        .flex_col()
        .items_center()
        .justify_center()
        .text_center()
        .text_color(theme.leaf_ink)
        .child(
            icon(kind, px(icon_size), theme.leaf_soft)
                .mb(px(UNDER_ICON))
                .opacity(drawn),
        )
        .child(
            div()
                .relative()
                .w_full()
                .child(
                    div()
                        .w_full()
                        .text_size(px(name_size))
                        .line_height(px(name_size + 3.))
                        .font_weight(FontWeight::SEMIBOLD)
                        .line_clamp(words.most)
                        .text_ellipsis()
                        .child(words.name),
                )
                .when(says > 0.01, |name| {
                    name.child(
                        div()
                            .absolute()
                            .top_full()
                            .left_0()
                            .w_full()
                            .pt(px(2.))
                            .flex()
                            .flex_col()
                            .items_center()
                            .opacity(says)
                            .child(line(one))
                            .when(!two.is_empty(), |said| said.child(line(two))),
                    )
                }),
        )
}

/// The parts of a name that a line can end after, as in `DESKTOP-4KQ7`.
fn unbroken(name: &str) -> impl Iterator<Item = &str> {
    name.split_inclusive([' ', '-']).map(str::trim_end)
}

/// How wide the name of a device is in one line.
fn width_of(name: &str, size: f32, window: &Window) -> f32 {
    let mut font = window.text_style().font();
    font.weight = FontWeight::SEMIBOLD;
    let run = TextRun {
        len: name.len(),
        font,
        color: gpui::black(),
        background_color: None,
        underline: None,
        strikethrough: None,
    };
    let text = SharedString::from(name.to_owned());
    let line = window
        .text_system()
        .shape_line(text, px(size), &[run], None);
    line.width().into()
}

/// How a file looks.
struct Look {
    label: String,
    label_strength: f32,
    several: bool,
    folder: bool,
    /// The pink of what has just come.
    edge: f32,
    /// How much of it is filled, with less motion.
    part: Option<f32>,
}

/// Room around a sheet that belongs to it for the pointer.
pub const HAND: f32 = 7.;

/// A file with its middle at `at`. The element is as big as the sheet and the room around it.
fn file_at(at: Spot, turn: f32, scale: f32, look: &Look, theme: &Theme) -> Div {
    let theme = *theme;
    let (several, edge, part) = (look.several, look.edge, look.part);
    let ink = theme.paper_ink.opacity(0.92 * look.label_strength);
    let (w, h) = paper::FILE;
    let drawing = canvas(
        |_, _, _| {},
        move |bounds, (), window, _| {
            let middle = bounds.center();
            if several {
                // Two more lie under it, each turned a little further.
                for (more, dx, dy) in [(0.16, 2.5, 1.5), (-0.11, -2.5, 0.5)] {
                    let middle = middle + gpui::point(px(dx), px(dy));
                    let under = paper::Sheet::file(middle, turn + more, scale);
                    under.paint_shadow(3., theme.shadow, window);
                    under.paint(&theme, edge * 0.6, window);
                }
            }
            let sheet = paper::Sheet::file(middle, turn, scale);
            sheet.paint_shadow(4.5, theme.shadow, window);
            sheet.paint(&theme, edge, window);
            if let Some(part) = part {
                sheet.paint_part(part, theme.leaf.opacity(0.30), window);
            }
        },
    );
    div()
        .absolute()
        .left(px(at.x - w / 2. - HAND))
        .top(px(at.y - h / 2. - HAND))
        .w(px(w + HAND * 2.))
        .h(px(h + HAND * 2.))
        .child(drawing.absolute().inset_0())
        .child(
            div()
                .absolute()
                .inset_0()
                .pt(px(9.))
                .flex()
                .items_center()
                .justify_center()
                .text_size(px(if look.label.chars().count() > 4 {
                    10.
                } else {
                    11.5
                }))
                .font_weight(FontWeight::SEMIBOLD)
                .font_features(tabular())
                .text_color(ink)
                .map(|middle| {
                    if look.folder && look.part.is_none() {
                        middle.child(icon(Icon::Folder, px(18.), ink))
                    } else {
                        middle.child(look.label.clone())
                    }
                }),
        )
}

fn label_of(transfer: &Transfer) -> String {
    label(transfer.contents.items, transfer.contents.names.first())
}

/// What is written on a sheet: how many, or else what kind.
fn label(items: usize, first: Option<&String>) -> String {
    if items > 1 {
        return words::count(items);
    }
    first.map(|name| words::extension(name)).unwrap_or_default()
}

/// The ring around what the keyboard is on, only while the keyboard is used.
fn focus_ring(focus: &FocusHandle, color: Hsla, window: &Window) -> Option<Hsla> {
    has_keyboard(focus, window).then_some(color)
}

fn file_ring(color: Hsla) -> Div {
    div()
        .absolute()
        .inset(px(HAND - 6.))
        .rounded(px(9.))
        .border_2()
        .border_color(color)
}

/// A caption comes up when its sheet has nearly come to rest.
fn settled(rest: &Rest) -> f32 {
    (1. - rest.spot().distance(rest.goal()) / 40.).clamp(0., 1.)
}

fn reveal_button(
    index: usize,
    focus: &FocusHandle,
    reachable: bool,
    theme: &Theme,
) -> Stateful<Div> {
    let ring = theme.paper_ink;
    let label: SharedString = if cfg!(target_os = "macos") {
        "Show in Finder".into()
    } else if cfg!(windows) {
        "Show in File Explorer".into()
    } else {
        "Show in its folder".into()
    };
    let shadow = gpui::BoxShadow {
        color: theme.shadow.opacity(0.28),
        offset: gpui::point(px(0.), px(2.)),
        blur_radius: px(6.),
        spread_radius: px(0.),
        inset: false,
    };
    div()
        .id(("reveal", index))
        .role(Role::Button)
        .aria_label(label)
        .track_focus(
            &focus
                .clone()
                .tab_index(61 + 2 * index as isize)
                .tab_stop(reachable),
        )
        .absolute()
        .right(px(-6.))
        .top(px(-6.))
        .size(px(26.))
        .flex()
        .items_center()
        .justify_center()
        .rounded_full()
        .bg(theme.paper)
        .border_1()
        .border_color(theme.rim)
        .shadow(vec![shadow])
        .cursor(CursorStyle::PointingHand)
        .hover(|style| style.bg(theme.fold))
        .focus_visible(|style| style.border_2().border_color(ring))
        .child(icon(Icon::Reveal, px(14.), theme.paper_ink))
}

/// A number for GPUI to tell elements apart by.
pub fn at_key<const N: usize>(id: [u8; N]) -> usize {
    let mut first = [0; 8];
    first.copy_from_slice(&id[..8]);
    u64::from_le_bytes(first) as usize
}

#[cfg(test)]
mod tests {
    #[test]
    fn a_name_is_only_broken_where_a_line_can_end() {
        let parts = |name| super::unbroken(name).collect::<Vec<_>>();
        // Seen red: `conferenc`, and `e-` on the next line, on a leaf with room for the word.
        assert_eq!(parts("conference-room-3"), ["conference-", "room-", "3"]);
        assert_eq!(parts("DESKTOP-4KQ7"), ["DESKTOP-", "4KQ7"]);
        assert_eq!(parts("Mira’s MacBook"), ["Mira’s", "MacBook"]);
    }
}

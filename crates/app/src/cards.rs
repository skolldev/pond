//! The one floating sheet that asks a question, and the slip that tells something.

use std::time::Duration;

use gpui::{
    ClickEvent, ClipboardItem, Context, Div, FocusHandle, FontWeight, Hsla, Role, SharedString,
    Stateful, Toggled, Window, canvas, div, prelude::*, px,
};
use pond_core::api::{Answer, Command, TransferId};

use crate::clock::{self, Moment};
use crate::icons::{Icon, icon};
use crate::layout::{self, Spot};
use crate::motion::{OPEN, SINK, Spring};
use crate::paper::Sheet;
use crate::pond::Transfer;
use crate::theme::Theme;
use crate::view::{PondView, Slip};
use crate::words;

/// The shortest time in which anybody reads a question and answers it.
const READ: Duration = Duration::from_millis(350);

/// The most room that a question about files takes from top to bottom, and the least around it.
const TALLEST: f32 = 246.;
const ROUND: f32 = 12.;

/// The room that the slip over your own pad takes when it asks who gets a file.
pub const SLIP: (f32, f32) = (400., 56.);

/// How far over the lower edge the slip lies.
pub fn slip_up(width: f32, height: f32) -> f32 {
    layout::you(width, height).radius * 1.30 + 14.
}

/// What the sheet asks.
#[derive(Clone, Debug)]
pub enum Ask {
    Offer {
        offer: Transfer,
        name: String,
    },
    /// Our own sending, while the other side compares the words too.
    Meeting {
        id: TransferId,
        words: String,
        name: String,
    },
    Settings,
    /// With how many transfers it would break off.
    Quit(usize),
}

/// Tells one question from another.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Key {
    Transfer(TransferId),
    Settings,
    Quit,
}

impl Ask {
    pub fn key(&self) -> Key {
        match self {
            Self::Offer { offer, .. } => Key::Transfer(offer.id),
            Self::Meeting { id, .. } => Key::Transfer(*id),
            Self::Settings => Key::Settings,
            Self::Quit(_) => Key::Quit,
        }
    }

    fn width(&self) -> f32 {
        match self {
            Self::Settings => 356.,
            _ => 332.,
        }
    }
}

/// A sheet with a question on it, as it comes and goes.
pub struct Card {
    pub ask: Ask,
    open: Spring,
    since: Moment,
}

impl Card {
    pub fn new(ask: Ask) -> Self {
        let mut open = Spring::at(0., OPEN);
        open.go(1.);
        Self {
            ask,
            open,
            since: clock::now(),
        }
    }

    /// Whether the user can have read it. The second click of a double click on the question
    /// before must not answer this one.
    pub fn was_seen(&self) -> bool {
        clock::now().saturating_sub(self.since) >= READ
    }

    pub fn close(&mut self) {
        self.open.go_as(0., SINK);
    }

    pub fn is_gone(&self) -> bool {
        self.open.goal() == 0. && self.open.value() <= 0.03
    }

    /// Fades the same with less motion, but doesn't rise.
    pub fn step(&mut self, seconds: f32, _still: bool) -> bool {
        self.open.step(seconds, 0.002)
    }
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub enum Kind {
    /// The one thing to do. In the colour of a lotus: this needs you.
    Lotus,
    Plain,
}

/// A button on paper.
pub fn button(
    id: impl Into<gpui::ElementId>,
    label: impl Into<SharedString>,
    kind: Kind,
    focus: &FocusHandle,
    index: isize,
    theme: &Theme,
) -> Stateful<Div> {
    let label = label.into();
    let (ground, over, ink, edge) = match kind {
        Kind::Lotus => (theme.lotus, theme.lotus_over, theme.lotus_ink, theme.lotus),
        Kind::Plain => (
            theme.paper_ink.opacity(0.),
            theme.paper_ink.opacity(0.06),
            theme.paper_ink,
            theme.paper_ink.opacity(0.20),
        ),
    };
    let ring = theme.paper_ink;
    div()
        .id(id)
        .role(Role::Button)
        .aria_label(label.clone())
        .track_focus(&focus.clone().tab_index(index).tab_stop(true))
        .flex()
        .flex_none()
        .items_center()
        .justify_center()
        .h(px(32.))
        .px(px(15.))
        .rounded(px(9.))
        .border_1()
        .border_color(edge)
        .bg(ground)
        .text_color(ink)
        .text_size(px(13.))
        .font_weight(FontWeight::MEDIUM)
        .cursor_pointer()
        .hover(|style| style.bg(over))
        .active(|style| style.opacity(0.75))
        .focus_visible(|style| style.border_2().border_color(ring).px(px(14.)))
        .child(label)
}

impl PondView {
    /// The sheet that asks now, over the one that is just going.
    pub fn render_cards(
        &self,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> impl IntoElement + use<> {
        let going = self
            .going
            .as_ref()
            .map(|card| self.render_card(card, false, window, cx));
        let card = self
            .card
            .as_ref()
            .map(|card| self.render_card(card, true, window, cx));
        div().absolute().inset_0().children(going).children(card)
    }

    fn render_card(
        &self,
        card: &Card,
        live: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> impl IntoElement + use<> {
        let theme = Theme::of(self.mood);
        let open = card.open.value();
        let content = match &card.ask {
            Ask::Offer { offer, name } => self.offer(offer, name, &theme, cx).into_any_element(),
            Ask::Meeting { id, words, name } => self
                .meeting(*id, words, name, &theme, cx)
                .into_any_element(),
            Ask::Settings => self.settings_sheet(&theme, window, cx).into_any_element(),
            Ask::Quit(count) => self.quitting(*count, &theme, cx).into_any_element(),
        };
        let (w, h) = self.size;
        let width = card.ask.width();
        let (middle, under) = self.beside_who_asks(&card.ask, width);
        let left = middle - width / 2.;
        let mine = layout::you(w, h);
        // It rises from the water by a few pixels, and is there to read from the first frame on.
        let rise = if cx.reduce_motion() {
            0.
        } else {
            (1. - open) * 14.
        };
        let (top, bottom) = match under {
            Some(top) => (top, ROUND),
            None => (40., (mine.radius * 1.30 + 16.).min(h * 0.30)),
        };
        div()
            .absolute()
            .left(px(left))
            .top(px(top + rise))
            .w(px(width))
            .h(px(h - top - bottom))
            .flex()
            .flex_col()
            .child(
                div()
                    .id("card")
                    // In the middle. If it is higher than its room it goes on below, and never up
                    // into the title bar.
                    .my_auto()
                    .flex_none()
                    .debug_selector(|| "card".into())
                    .relative()
                    .opacity(open.clamp(0., 1.))
                    .when(live, |sheet| {
                        sheet
                            .role(Role::Dialog)
                            .aria_label(title_of(&card.ask))
                            .track_focus(&self.handles.card)
                            .occlude()
                    })
                    .child(paper_ground(theme, 16., 20.))
                    .child(
                        div()
                            .relative()
                            .flex()
                            .flex_col()
                            .px(px(22.))
                            .pt(px(20.))
                            .pb(px(18.))
                            .text_color(theme.paper_ink)
                            .child(content),
                    ),
            )
    }

    /// Where the middle of the sheet goes, so that who asks can still be seen: beside their pad,
    /// or else under it, with the top that it then has. Only a small pond has room for neither.
    fn beside_who_asks(&self, ask: &Ask, width: f32) -> (f32, Option<f32>) {
        let (w, h) = self.size;
        let middle = w / 2.;
        let with = match ask {
            Ask::Offer { offer, .. } => Some(offer.with),
            Ask::Meeting { id, .. } => self.pond.transfer(*id).map(|t| t.with),
            _ => None,
        };
        let Some(pad) = with.and_then(|with| self.pads.iter().find(|pad| pad.id == with)) else {
            return (middle, None);
        };
        let pad = pad.goal();
        let clear = pad.radius + width / 2. + 18.;
        let most = w - 18. - width / 2.;
        let (left, right) = (pad.spot.x - clear, pad.spot.x + clear);
        let under = pad.spot.y + pad.radius + ROUND;
        if (middle - pad.spot.x).abs() >= clear {
            (middle, None)
        } else if left >= w - most && (pad.spot.x > middle || right > most) {
            (left, None)
        } else if right <= most {
            (right, None)
        } else if h - ROUND - under >= TALLEST {
            (pad.spot.x.clamp(w - most, most), Some(under))
        } else {
            (middle, None)
        }
    }

    fn offer(
        &self,
        offer: &Transfer,
        name: &str,
        theme: &Theme,
        cx: &mut Context<Self>,
    ) -> impl IntoElement + use<> {
        let who = words::person(name).to_owned();
        let id = offer.id;
        let more = self.pond.questions().count().saturating_sub(1);
        let names = names_of(offer);
        let always = self.always;
        let accept = cx.listener(move |this, _: &ClickEvent, _, cx| {
            let answer = if this.always {
                Answer::AcceptAlways
            } else {
                Answer::Accept
            };
            this.answer_card(id, answer, cx);
        });
        let decline = cx.listener(move |this, _: &ClickEvent, _, cx| {
            this.answer_card(id, Answer::Decline, cx);
        });
        div()
            .flex()
            .flex_col()
            .child(title(format!(
                "{} wants to send you {}",
                shorten_person(&who),
                words::what(&offer.contents)
            )))
            .child(
                quiet(theme)
                    .mt(px(6.))
                    .font_features(tabular())
                    .child(words::how_much(&offer.contents)),
            )
            .when_some(names, |sheet, names| {
                sheet.child(quiet(theme).mt(px(2.)).line_clamp(2).child(names))
            })
            .when_some(offer.words.clone(), |sheet, words| {
                sheet.child(two_words(&words, &who, theme))
            })
            .when(offer.words.is_none(), |sheet| {
                sheet.child(
                    checkbox(
                        always,
                        format!("Always accept from {who}"),
                        &self.handles.always,
                        theme,
                    )
                    .mt(px(14.)),
                )
            })
            .child(
                div()
                    .mt(px(16.))
                    .flex()
                    .items_center()
                    .justify_end()
                    .gap(px(9.))
                    .when(more > 0, |row| {
                        row.child(
                            quiet(theme)
                                .flex_1()
                                .child(format!("{more} more after this")),
                        )
                    })
                    .child(
                        button(
                            "decline",
                            "Decline",
                            Kind::Plain,
                            &self.handles.decline,
                            2,
                            theme,
                        )
                        .on_click(decline),
                    )
                    .child(
                        button(
                            "accept",
                            "Accept",
                            Kind::Lotus,
                            &self.handles.accept,
                            3,
                            theme,
                        )
                        .px(px(20.))
                        .on_click(accept),
                    ),
            )
    }

    fn meeting(
        &self,
        id: TransferId,
        words: &str,
        name: &str,
        theme: &Theme,
        cx: &mut Context<Self>,
    ) -> impl IntoElement + use<> {
        let who = words::person(name).to_owned();
        div()
            .flex()
            .flex_col()
            .child(title(format!("Is this really {}?", shorten_person(&who))))
            .child(two_words(words, &who, theme))
            .child(
                div()
                    .mt(px(16.))
                    .flex()
                    .items_center()
                    .justify_between()
                    .child(quiet(theme).child("Waiting for a yes"))
                    .child(
                        button("stop", "Stop", Kind::Plain, &self.handles.decline, 2, theme)
                            .on_click(cx.listener(move |this, _, _, cx| this.cancel(id, cx))),
                    ),
            )
    }

    fn quitting(
        &self,
        count: usize,
        theme: &Theme,
        cx: &mut Context<Self>,
    ) -> impl IntoElement + use<> {
        let (what, then) = if count == 1 {
            (
                "A file is still on its way".to_owned(),
                "If you quit now, it stops and has to be sent again.",
            )
        } else {
            (
                format!("{count} are still on their way"),
                "If you quit now, they stop and have to be sent again.",
            )
        };
        div()
            .flex()
            .flex_col()
            .child(title(what))
            .child(quiet(theme).mt(px(6.)).child(then))
            .child(
                div()
                    .mt(px(18.))
                    .flex()
                    .justify_end()
                    .gap(px(9.))
                    .child(
                        button("quit", "Quit", Kind::Plain, &self.handles.decline, 2, theme)
                            .on_click(cx.listener(|this, _, _, cx| {
                                this.wants_to_quit = false;
                                crate::leave(this, cx);
                            })),
                    )
                    .child(
                        button(
                            "stay",
                            "Keep going",
                            Kind::Lotus,
                            &self.handles.accept,
                            3,
                            theme,
                        )
                        .on_click(cx.listener(|this, _, _, cx| {
                            this.wants_to_quit = false;
                            cx.notify();
                        })),
                    ),
            )
    }

    fn settings_sheet(
        &self,
        theme: &Theme,
        _: &mut Window,
        cx: &mut Context<Self>,
    ) -> impl IntoElement + use<> {
        let me = self.pond.me.as_ref();
        let folder = me.map(|me| &me.folder);
        let folder = folder.and_then(|folder| folder.file_name());
        let folder = folder.map(|name| name.to_string_lossy().into_owned());
        let address = me
            .and_then(|me| me.addresses.first())
            .map(ToString::to_string);
        let copied = self.copied.is_some_and(|until| until > clock::now());
        let sound = self.settings.sound;
        let trouble = self.pond.trouble.as_ref();
        let can_help = trouble.and_then(words::remedy).is_some();
        let trouble = trouble.and_then(words::trouble);
        let trusted: Vec<_> = self
            .pond
            .peers()
            .iter()
            .filter(|peer| peer.always_accept)
            .take(3)
            .map(|peer| (peer.id, peer.name.clone()))
            .collect();
        div()
            .flex()
            .flex_col()
            .gap(px(11.))
            .child(row("Your name", theme).child(div().flex_1().child(self.name.clone())))
            .child(
                row("Save to", theme)
                    .child(
                        div()
                            .flex()
                            .flex_1()
                            .min_w_0()
                            .items_center()
                            .gap(px(7.))
                            .child(icon(Icon::Folder, px(15.), theme.paper_soft))
                            .child(
                                div()
                                    .truncate()
                                    .text_size(px(13.))
                                    .child(folder.unwrap_or_else(|| "Downloads".into())),
                            ),
                    )
                    .child(
                        button(
                            "folder",
                            "Change…",
                            Kind::Plain,
                            &self.handles.folder,
                            5,
                            theme,
                        )
                        .h(px(28.))
                        .on_click(
                            cx.listener(|this, _, window, cx| this.choose_folder(window, cx)),
                        ),
                    ),
            )
            .child(
                row("Sound", theme)
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .text_size(px(13.))
                            .child("A drop when a file comes"),
                    )
                    .child(
                        switch(
                            sound,
                            self.knob.value(),
                            "Sound",
                            &self.handles.sound,
                            6,
                            theme,
                        )
                        .on_click(cx.listener(|this, _, _, cx| this.toggle_sound(cx))),
                    ),
            )
            .children(trusted.into_iter().enumerate().map(|(at, (peer, name))| {
                row(if at == 0 { "Trusted" } else { "" }, theme)
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .truncate()
                            .text_size(px(13.))
                            .child(name.clone()),
                    )
                    .child(
                        text_button(
                            ("ask-again", at),
                            "Ask me again",
                            format!("Ask again before accepting from {name}"),
                            theme,
                        )
                        // Its letters end where everything else does.
                        .mr(px(-7.))
                        .on_click(cx.listener(move |this, _, _, cx| {
                            this.order(Command::StopAlwaysAccepting { peer });
                            cx.notify();
                        })),
                    )
            }))
            .child(div().h(px(1.)).my(px(3.)).bg(theme.paper_ink.opacity(0.10)))
            .child(
                quiet(theme).id("hint").role(Role::Status).child(
                    match (&self.unanswered, trouble) {
                        (Some(title), _) => {
                            format!("{title}. Check it, and that Pond is open there.")
                        }
                        (None, Some((title, detail))) => format!("{title}. {detail}"),
                        (None, None) => {
                            "Somebody doesn’t appear? Enter the address that their Pond shows here."
                                .to_owned()
                        }
                    },
                ),
            )
            .when(can_help && self.unanswered.is_none(), |sheet| {
                sheet.child(
                    div().flex().child(
                        button(
                            "remedy",
                            words::REMEDY,
                            Kind::Plain,
                            &self.handles.remedy,
                            8,
                            theme,
                        )
                        .h(px(28.))
                        .on_click(cx.listener(|this, _, _, cx| this.open_remedy(cx))),
                    ),
                )
            })
            .child(
                div()
                    .flex()
                    .gap(px(8.))
                    .items_center()
                    .child(div().flex_1().child(self.address.clone()))
                    .child(
                        button(
                            "visit",
                            if self.visiting.is_some() {
                                "Looking…"
                            } else {
                                "Connect"
                            },
                            Kind::Plain,
                            &self.handles.visit,
                            9,
                            theme,
                        )
                        .h(px(30.))
                        .on_click(cx.listener(|this, _, _, cx| this.visit(cx))),
                    ),
            )
            .when_some(address, |sheet, address| {
                let copy = address.clone();
                sheet.child(
                    div()
                        .flex()
                        .items_center()
                        .gap(px(4.))
                        .child(quiet(theme).child("Yours is"))
                        .child(
                            div()
                                .id("copy")
                                .role(Role::Button)
                                .aria_label(format!("Copy your address, {address}"))
                                .track_focus(
                                    &self.handles.copy.clone().tab_index(10).tab_stop(true),
                                )
                                .flex()
                                .items_center()
                                .gap(px(5.))
                                .px(px(5.))
                                .h(px(22.))
                                .rounded(px(6.))
                                .border_1()
                                .border_color(theme.paper_ink.opacity(0.))
                                .cursor_pointer()
                                .hover(|style| style.bg(theme.paper_ink.opacity(0.06)))
                                .focus_visible(|style| style.border_color(theme.paper_ink))
                                .text_size(px(12.))
                                .font_features(tabular())
                                .font_weight(FontWeight::MEDIUM)
                                .child(address)
                                .child(icon(
                                    if copied { Icon::Check } else { Icon::Copy },
                                    px(13.),
                                    theme.paper_soft,
                                ))
                                .on_click(cx.listener(move |this, _, _, cx| {
                                    cx.write_to_clipboard(ClipboardItem::new_string(copy.clone()));
                                    this.copied = Some(clock::now() + Duration::from_secs(2));
                                    cx.notify();
                                })),
                        ),
                )
            })
    }

    /// The slip over your own pad: who gets what waits, or what happened.
    pub fn render_slip(&self, cx: &mut Context<Self>) -> Option<impl IntoElement + use<>> {
        let theme = Theme::of(self.mood);
        let (slip, open) = self.slip.now()?;
        let Slip {
            title,
            detail,
            again,
        } = slip.clone();
        // While it goes it is only a picture of itself.
        let live = self.slip.stays() && self.card.is_none();
        let again = again.filter(|(who, _)| live && self.pond.reachable(*who));
        let (w, h) = self.size;
        let rise = if cx.reduce_motion() {
            0.
        } else {
            (1. - open) * 10.
        };
        let up = slip_up(w, h) - rise;
        let theme_of_close = theme;
        Some(
            div()
                .absolute()
                .left_0()
                .w_full()
                .bottom(px(up))
                .flex()
                .justify_center()
                .child(
                    div()
                        .id("slip")
                        .debug_selector(|| "slip".into())
                        .opacity(open)
                        .role(Role::Status)
                        .aria_label(format!("{title}. {detail}"))
                        .relative()
                        .max_w(px(430.))
                        .when(live, |slip| slip.occlude())
                        .child(paper_ground(theme, 10., 0.))
                        .child(
                            div()
                                .relative()
                                .flex()
                                .items_center()
                                .gap(px(14.))
                                .pl(px(16.))
                                .pr(px(9.))
                                .py(px(10.))
                                .text_color(theme.paper_ink)
                                .child(
                                    div()
                                        .flex()
                                        .flex_col()
                                        .min_w_0()
                                        .child(
                                            div()
                                                .text_size(px(13.))
                                                .line_height(px(18.))
                                                .font_weight(FontWeight::SEMIBOLD)
                                                .child(title),
                                        )
                                        .child(quiet(&theme).child(detail)),
                                )
                                .when_some(again, |slip, (who, paths)| {
                                    slip.child(
                                        button(
                                            "again",
                                            "Send again",
                                            Kind::Plain,
                                            &self.handles.again,
                                            40,
                                            &theme,
                                        )
                                        .h(px(28.))
                                        .on_click(
                                            cx.listener(move |this, _, _, cx| {
                                                this.give(paths.clone(), Some(who), None, cx);
                                            }),
                                        ),
                                    )
                                })
                                .child(
                                    div()
                                        .id("put-away")
                                        .role(Role::Button)
                                        .aria_label("Put away")
                                        .track_focus(
                                            &self
                                                .handles
                                                .put_away
                                                .clone()
                                                .tab_index(41)
                                                .tab_stop(live),
                                        )
                                        .flex_none()
                                        .size(px(22.))
                                        .flex()
                                        .items_center()
                                        .justify_center()
                                        .rounded(px(6.))
                                        .border_1()
                                        .border_color(theme.paper_ink.opacity(0.))
                                        .cursor_pointer()
                                        .hover(move |style| {
                                            style.bg(theme_of_close.paper_ink.opacity(0.07))
                                        })
                                        .focus_visible(move |style| {
                                            style.border_color(theme_of_close.paper_ink)
                                        })
                                        .child(icon(Icon::Close, px(12.), theme.paper_soft))
                                        .on_click(cx.listener(|this, _, _, cx| {
                                            this.waiting = None;
                                            this.note = None;
                                            cx.notify();
                                        })),
                                ),
                        ),
                ),
        )
    }
}

fn title_of(ask: &Ask) -> SharedString {
    match ask {
        Ask::Offer { offer, name } => format!(
            "{} wants to send you {}",
            words::person(name),
            words::what(&offer.contents)
        )
        .into(),
        Ask::Meeting { name, .. } => format!("Is this really {}?", words::person(name)).into(),
        Ask::Settings => "Settings".into(),
        Ask::Quit(_) => "Quit Pond?".into(),
    }
}

/// The paper behind what stands on it, with its shadow `lift` pixels under it.
fn paper_ground(theme: Theme, lift: f32, fold: f32) -> impl IntoElement {
    canvas(
        |_, _, _| {},
        move |bounds, (), window, _| {
            let sheet = Sheet::filling(bounds, fold);
            sheet.paint_shadow(lift, theme.shadow, window);
            sheet.paint(&theme, 0., window);
        },
    )
    .absolute()
    .inset_0()
}

fn title(text: String) -> Div {
    div()
        .pr(px(12.))
        .text_size(px(17.))
        .line_height(px(23.))
        .font_weight(FontWeight::SEMIBOLD)
        .child(text)
}

fn quiet(theme: &Theme) -> Div {
    div()
        .text_size(px(12.))
        .line_height(px(17.))
        .text_color(theme.paper_soft)
}

fn two_words(words: &str, who: &str, theme: &Theme) -> impl IntoElement {
    div()
        .mt(px(16.))
        .pt(px(13.))
        .pb(px(2.))
        .border_t_1()
        .border_color(theme.paper_ink.opacity(0.10))
        .flex()
        .flex_col()
        .child(
            div()
                .text_size(px(27.))
                .line_height(px(34.))
                .font_weight(FontWeight::SEMIBOLD)
                .child(words.to_owned()),
        )
        .child(
            quiet(theme)
                .mt(px(3.))
                .child(format!("{who} should see the same two words.")),
        )
}

/// The first names, if they say more than the title does.
fn names_of(offer: &Transfer) -> Option<String> {
    let contents = &offer.contents;
    if contents.items < 2 {
        return None;
    }
    let shown: Vec<String> = contents
        .names
        .iter()
        .take(2)
        .map(|name| words::shorten(name, 26))
        .collect();
    let more = contents.items - shown.len().min(contents.items);
    Some(match more {
        0 => shown.join(" and "),
        _ => format!("{} and {} more", shown.join(", "), words::count(more)),
    })
}

/// A name that goes on and on leaves room for the question.
fn shorten_person(who: &str) -> String {
    words::shorten(who, 32)
}

fn row(label: &'static str, theme: &Theme) -> Div {
    div()
        .flex()
        .items_center()
        .gap(px(10.))
        .min_h(px(30.))
        .child(quiet(theme).w(px(66.)).flex_none().child(label))
}

impl PondView {
    /// The answer that was given on the sheet, unless that sheet has only just come or is going.
    pub fn answer_card(&mut self, id: TransferId, answer: Answer, cx: &mut Context<Self>) {
        let is_asked = |card: &Card| card.ask.key() == Key::Transfer(id) && card.was_seen();
        if self.card.as_ref().is_some_and(is_asked) {
            self.answer(id, answer, cx);
        }
    }

    fn toggle_always(&mut self, cx: &mut Context<Self>) {
        self.always = !self.always;
        cx.notify();
    }
}

fn checkbox(on: bool, label: String, focus: &FocusHandle, theme: &Theme) -> Stateful<Div> {
    let ring = theme.paper_ink;
    div()
        .id("always")
        .role(Role::CheckBox)
        .aria_label(label.clone())
        .aria_toggled(if on { Toggled::True } else { Toggled::False })
        .track_focus(&focus.clone().tab_index(1).tab_stop(true))
        .flex()
        .items_center()
        .gap(px(8.))
        .ml(px(-5.))
        .px(px(5.))
        .py(px(3.))
        .rounded(px(7.))
        .border_1()
        .border_color(theme.paper_ink.opacity(0.))
        .cursor_pointer()
        .focus_visible(|style| style.border_color(ring))
        .child(
            div()
                .size(px(16.))
                .flex_none()
                .flex()
                .items_center()
                .justify_center()
                .rounded(px(5.))
                .border_1()
                .map(|check| {
                    if on {
                        check.bg(theme.leaf).border_color(theme.leaf).child(icon(
                            Icon::Check,
                            px(12.),
                            gpui::white(),
                        ))
                    } else {
                        check.border_color(theme.paper_ink.opacity(0.45))
                    }
                }),
        )
        .child(div().text_size(px(13.)).child(label))
        .on_click(|_, window, cx| {
            if let Some(Some(view)) = window.root::<PondView>() {
                view.update(cx, |view, cx| view.toggle_always(cx));
            }
        })
}

/// Its knob is at `knob`, from 0 for off to 1 for on.
fn switch(
    on: bool,
    knob: f32,
    label: &'static str,
    focus: &FocusHandle,
    index: isize,
    theme: &Theme,
) -> Stateful<Div> {
    let ring = theme.paper_ink;
    let off: Hsla = theme.paper_ink.opacity(0.22);
    div()
        .id(label)
        .role(Role::Switch)
        .aria_label(label)
        .aria_toggled(if on { Toggled::True } else { Toggled::False })
        .track_focus(&focus.clone().tab_index(index).tab_stop(true))
        .debug_selector(|| "switch".into())
        .flex_none()
        .w(px(38.))
        .h(px(22.))
        .p(px(2.))
        .flex()
        .rounded_full()
        .border_1()
        .border_color(theme.paper_ink.opacity(0.))
        .cursor_pointer()
        .relative()
        .bg(off.blend(theme.leaf.opacity(knob.clamp(0., 1.))))
        .focus_visible(|style| style.border_color(ring))
        .child(
            div()
                .debug_selector(|| "knob".into())
                .absolute()
                .top(px(2.))
                .left(px(2. + 16. * knob))
                .size(px(16.))
                .rounded_full()
                .bg(gpui::white()),
        )
}

fn text_button(
    id: (&'static str, usize),
    text: &'static str,
    label: String,
    theme: &Theme,
) -> Stateful<Div> {
    let ring = theme.paper_ink;
    div()
        .id(id)
        .role(Role::Button)
        .aria_label(label)
        .focusable()
        .tab_index(7)
        .tab_stop(true)
        .flex_none()
        .px(px(6.))
        .py(px(3.))
        .rounded(px(6.))
        .border_1()
        .border_color(theme.paper_ink.opacity(0.))
        .cursor_pointer()
        .text_size(px(12.))
        .font_weight(FontWeight::MEDIUM)
        .hover(|style| style.bg(theme.paper_ink.opacity(0.06)))
        .focus_visible(|style| style.border_color(ring))
        .child(text)
}

/// Figures that are all equally wide, so that a number that changes doesn't make its line jump.
pub fn tabular() -> gpui::FontFeatures {
    gpui::FontFeatures(std::sync::Arc::new(vec![("tnum".into(), 1)]))
}

/// Where something afloat is painted: on a whole pixel of the screen, so that what stands on it
/// moves with it.
pub fn on_pixel(spot: Spot, window: &Window) -> Spot {
    let snap = |v: f32| f32::from(window.pixel_snap(px(v)));
    Spot::new(snap(spot.x), snap(spot.y))
}

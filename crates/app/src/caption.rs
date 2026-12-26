//! Windows only: what a title bar is for, straight on the water. The system draws one on a Mac.
//!
//! GPUI tells Windows which part is which. So the window can be dragged and snapped, a double click
//! makes it big, and the layouts come up over the middle button, all without a word from here.

use gpui::{
    Context, IntoElement, ParentElement, Role, SharedString, Window, WindowControlArea, div,
    prelude::*, px,
};

use crate::icons::{Icon, icon};
use crate::theme::Theme;
use crate::view::PondView;

/// As high and wide as Windows makes them. The pads stay clear of this height.
pub const HIGH: f32 = 32.;
const WIDE: f32 = 46.;

/// Where the window is taken hold of. It lies under everything else.
pub fn handle() -> impl IntoElement {
    div()
        .id("caption")
        .debug_selector(|| "caption".into())
        .window_control_area(WindowControlArea::Drag)
        .absolute()
        .top_0()
        .left_0()
        .right_0()
        .h(px(HIGH))
}

/// The three buttons, over everything else: a window can always be closed.
pub fn buttons(theme: &Theme, window: &Window, _: &mut Context<PondView>) -> impl IntoElement {
    let (size, change) = if window.is_maximized() {
        (Icon::Restore, "Restore")
    } else {
        (Icon::Maximize, "Maximize")
    };
    let button = |name: &'static str, look, area| {
        div()
            .id(name)
            .debug_selector(move || name.into())
            .role(Role::Button)
            .aria_label(SharedString::from(name))
            .window_control_area(area)
            .occlude()
            .w(px(WIDE))
            .h_full()
            .flex()
            .items_center()
            .justify_center()
            .hover(|style| style.bg(theme.ink.opacity(0.10)))
            .active(|style| style.bg(theme.ink.opacity(0.18)))
            .child(icon(look, px(15.), theme.ink))
    };
    div()
        .absolute()
        .top_0()
        .right_0()
        .h(px(HIGH))
        .flex()
        .child(button("Minimize", Icon::Minimize, WindowControlArea::Min))
        .child(button(change, size, WindowControlArea::Max))
        .child(button("Close", Icon::Close, WindowControlArea::Close))
}

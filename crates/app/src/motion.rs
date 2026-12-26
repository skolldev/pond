//! How things that float move: a few springs that every view shares, so that Pond moves as one
//! thing. `DESIGN.md` says what may move, and why. The water itself is in `pond-water`.
//!
//! Every spring is worked out exactly for the time that passed, so it moves the same at 30 frames a
//! second as at 120, and a new goal in the middle of the way takes over the speed it has.

use gpui::{App, SpringConfig, SpringState};

/// What answers the pointer or the keyboard: there within 120 ms, without overshoot.
pub const QUICK: SpringConfig = SpringConfig::new(1100., 64., 1.);
/// What is afloat finds its place: one small overshoot, and then rest.
pub const AFLOAT: SpringConfig = SpringConfig::new(110., 16.5, 1.);
/// A device that surfaces, and a sheet that opens.
pub const OPEN: SpringConfig = SpringConfig::new(260., 25., 1.);
/// What goes, goes faster than it came.
pub const SINK: SpringConfig = SpringConfig::new(620., 50., 1.);

/// A number on its way to another.
#[derive(Clone, Copy, Debug)]
pub struct Spring {
    config: SpringConfig,
    state: SpringState,
    goal: f32,
}

impl Spring {
    pub fn at(value: f32, config: SpringConfig) -> Self {
        Self {
            config,
            state: SpringState {
                position: value,
                velocity: 0.,
            },
            goal: value,
        }
    }

    pub fn value(&self) -> f32 {
        self.state.position
    }

    pub fn goal(&self) -> f32 {
        self.goal
    }

    pub fn go(&mut self, goal: f32) {
        self.goal = goal;
    }

    /// Sets off to `goal` in another manner, keeping its speed.
    pub fn go_as(&mut self, goal: f32, config: SpringConfig) {
        self.config = config;
        self.goal = goal;
    }

    /// Is at its goal at once.
    pub fn finish(&mut self) {
        *self = Self::at(self.goal, self.config);
    }

    /// Lets `seconds` pass, and says whether it still moves. `near` is how close counts as there.
    pub fn step(&mut self, seconds: f32, near: f32) -> bool {
        if self.config.is_settled(self.state, self.goal, near) {
            self.finish();
            return false;
        }
        self.state = self.config.step(self.state, self.goal, seconds);
        true
    }
}

/// Something that is told for a while. It comes softly and goes softly, and still says the same
/// while it goes.
#[derive(Debug)]
pub struct Told<T> {
    open: Spring,
    what: Option<T>,
}

impl<T> Default for Told<T> {
    fn default() -> Self {
        Self {
            open: Spring::at(0., OPEN),
            what: None,
        }
    }
}

impl<T: PartialEq> Told<T> {
    /// Lets `seconds` pass towards `wanted`, and says whether it still moves. One thing goes before
    /// the next comes.
    pub fn step(&mut self, wanted: Option<T>, seconds: f32) -> bool {
        if self.open.value() <= 0.03 && self.what != wanted {
            self.what = wanted;
            self.open = Spring::at(0., OPEN);
            self.open.go(if self.what.is_some() { 1. } else { 0. });
        } else if self.what == wanted && self.what.is_some() {
            self.open.go_as(1., OPEN);
        } else {
            self.open.go_as(0., SINK);
        }
        self.open.step(seconds, 0.002)
    }

    /// What is told, and how much of it there is to see, from 0 to 1.
    pub fn now(&self) -> Option<(&T, f32)> {
        Some((self.what.as_ref()?, self.open.value().clamp(0., 1.)))
    }

    /// Whether it stays, rather than being on its way out.
    pub fn stays(&self) -> bool {
        self.open.goal() > 0.
    }
}

/// Moves as much as the system asks for. No system tells GPUI of a change, so this is asked again
/// when the user comes back to the window.
pub fn follow_system(cx: &mut App) {
    let asked = std::env::var_os("POND_LESS_MOTION").is_some();
    cx.set_reduce_motion(asked || system_reduces_motion());
}

/// Not in a test, whose result the developer's own preference must not change.
#[cfg(all(target_os = "macos", not(test)))]
fn system_reduces_motion() -> bool {
    use objc2::msg_send;
    use objc2::runtime::{AnyClass, AnyObject, Bool};
    let Some(class) = AnyClass::get(c"NSWorkspace") else {
        return false;
    };
    // SAFETY: both are documented AppKit calls without arguments, of these return types, and this
    // runs on the main thread, as everything with an `App` does.
    unsafe {
        let workspace: *mut AnyObject = msg_send![class, sharedWorkspace];
        if workspace.is_null() {
            return false;
        }
        let reduces: Bool = msg_send![workspace, accessibilityDisplayShouldReduceMotion];
        reduces.as_bool()
    }
}

#[cfg(all(windows, not(test)))]
fn system_reduces_motion() -> bool {
    use windows_sys::Win32::UI::WindowsAndMessaging::{
        SPI_GETCLIENTAREAANIMATION, SystemParametersInfoW,
    };
    let mut animates: i32 = 1;
    // SAFETY: this parameter writes one `BOOL`, which `animates` is, and keeps no pointer to it.
    let is_read = unsafe {
        SystemParametersInfoW(SPI_GETCLIENTAREAANIMATION, 0, (&raw mut animates).cast(), 0)
    };
    is_read != 0 && animates == 0
}

#[cfg(any(test, not(any(target_os = "macos", windows))))]
fn system_reduces_motion() -> bool {
    false
}

#[cfg(test)]
mod tests {
    use super::*;

    fn run(mut spring: Spring, seconds: f32, frames: usize) -> Spring {
        for _ in 0..frames {
            spring.step(seconds / frames as f32, 0.001);
        }
        spring
    }

    #[test]
    fn a_spring_is_at_the_same_place_whatever_the_frame_rate() {
        let mut spring = Spring::at(0., AFLOAT);
        spring.go(100.);
        let (slow, fast) = (run(spring, 0.2, 6), run(spring, 0.2, 24));
        assert!((slow.value() - fast.value()).abs() < 0.05);
        assert!(slow.value() > 10. && slow.value() < 100.);
    }

    #[test]
    fn controls_answer_within_120_ms_and_what_floats_overshoots_a_little_at_most() {
        let mut quick = Spring::at(0., QUICK);
        quick.go(1.);
        assert!(run(quick, 0.12, 12).value() > 0.9);
        for config in [QUICK, AFLOAT, OPEN, SINK] {
            let mut spring = Spring::at(0., config);
            spring.go(1.);
            let mut most = 0f32;
            for _ in 0..240 {
                spring.step(1. / 120., 0.0001);
                most = most.max(spring.value());
            }
            assert!(most < 1.05, "{config:?} overshoots to {most}");
            assert_eq!(spring.value(), 1.);
        }
    }

    #[test]
    fn what_is_told_comes_and_goes_softly_and_keeps_its_words_until_it_is_gone() {
        let mut told = Told::default();
        let run = |told: &mut Told<&'static str>, wanted: Option<&'static str>| {
            let mut seen = Vec::new();
            while told.step(wanted, 1. / 60.) {
                seen.push(
                    told.now()
                        .map(|(what, open)| (*what, open))
                        .unwrap_or(("", 0.)),
                );
                assert!(seen.len() < 120);
            }
            seen
        };
        let came = run(&mut told, Some("one"));
        assert!(came[0].1 < 0.3 && came.last().unwrap().1 > 0.9);
        let mut steps = run(&mut told, Some("two"));
        assert_eq!(told.now(), Some((&"two", 1.)));
        steps.insert(0, ("one", 1.));
        for pair in steps.windows(2) {
            // Seen red: the new words at once, in full strength.
            assert!((pair[0].1 - pair[1].1).abs() < 0.45, "{pair:?}");
            assert!(pair[0].0 == pair[1].0 || pair[0].1 < 0.2, "{pair:?}");
        }
        run(&mut told, None);
        assert_eq!(told.now(), None);
    }

    #[test]
    fn a_new_goal_on_the_way_starts_from_where_it_is() {
        let mut spring = Spring::at(0., AFLOAT);
        spring.go(100.);
        let mut spring = run(spring, 0.1, 6);
        let there = spring.value();
        spring.go(0.);
        assert_eq!(spring.value(), there);
        spring.step(1. / 120., 0.01);
        assert!(spring.value() > there, "it keeps its speed for a moment");
    }
}

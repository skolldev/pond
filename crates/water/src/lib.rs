//! The surface of the pond: a height field that waves run across, and the light on it.
//!
//! [`Water`] is a two-dimensional wave equation on a coarse grid. [`Light`] turns it into pixels:
//! the surface mirrors a soft sky, and a slope moves which part of that sky a pixel sees. What floats
//! darkens the water beside it with a [`Shadow`], and a [`Leaf`] is a lily pad that bends with the
//! waves under it. None of them knows about windows, files or peers.

mod leaf;
mod light;
mod shadow;
mod sim;

pub use leaf::{Leaf, Look};
pub use light::{Light, Mood};
pub use shadow::Shadow;
pub use sim::Water;

//! Global illumination by surfels, after EA SEED's GIBS (#450). This first step keeps the surfel
//! pool alive from the visibility buffer's depth and shows it (#2149); nothing shades from it yet.

mod pass;
mod pool;

pub use pass::{SurfelPass, SurfelView};
pub use pool::SurfelPool;

/// The pool's size and how big a surfel spawns, from the project's `.rendersettings`.
#[derive(Copy, Clone, Debug, PartialEq)]
pub struct GiSettings {
    /// Slots in the pool: alive plus free always adds up to this.
    pub surfels: u32,
    /// A new surfel's radius, in screen pixels at the distance it spawns.
    pub surfel_pixels: f32,
}

impl Default for GiSettings {
    fn default() -> Self {
        Self {
            surfels: 65_536,
            surfel_pixels: 12.0,
        }
    }
}

/// What the pool's size is clamped to: a settings file is text anyone can write a zero into.
pub const SURFELS_RANGE: (u32, u32) = (1_024, 1 << 20);

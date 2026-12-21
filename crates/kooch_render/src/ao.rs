//! Short-range ambient occlusion (#2162): what the surfels are too coarse to see, the creases, the
//! foot of a slope and the contact of a body with the ground, measured on the screen's depth and
//! applied to the indirect light only.

mod pass;
mod targets;

pub use pass::AoPass;
pub use targets::AoTargets;

/// Slices and samples per slice side for each quality, as Bevy's levels.
pub const AO_QUALITY: [(u32, u32); 4] = [(1, 2), (2, 2), (3, 3), (9, 3)];

/// The occlusion as the frame wants it, from the `.rendersettings`.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct AoSettings {
    pub enabled: bool,
    /// How far around a pixel occludes it, in metres.
    pub radius: f32,
    /// How thick a surface seen edge-on is assumed to be, in metres.
    pub thickness: f32,
    /// An index into [`AO_QUALITY`].
    pub quality: u32,
    /// How much light the hidden sectors bounce from last frame's radiance (#2185); 0 is off.
    pub bounce: f32,
}

impl Default for AoSettings {
    fn default() -> Self {
        Self {
            enabled: false,
            radius: 1.5,
            thickness: 0.5,
            quality: 1,
            bounce: 1.0,
        }
    }
}

impl AoSettings {
    /// Slices and samples per slice side, clamped to the table.
    pub fn taps(&self) -> (u32, u32) {
        let last = AO_QUALITY.len() - 1;
        AO_QUALITY[(self.quality as usize).min(last)]
    }
}

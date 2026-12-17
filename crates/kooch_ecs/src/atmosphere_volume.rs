//! Atmosphere volume component (#248).

use glam::Vec3;

use crate::component::Component;

#[allow(unused_imports)]
use crate::Reflect;

/// A planet's atmosphere, a shell centred on the entity. The one around the camera, or else the
/// nearest, draws the sky; Bevy's Earth when left at its defaults.
#[derive(Debug, Clone, Copy, Reflect)]
#[reflect(category = "Rendering")]
pub struct AtmosphereVolume {
    /// Whether this atmosphere is drawn.
    pub active: bool,
    /// The ground's radius, in metres.
    pub radius: f32,
    /// How far above the ground the atmosphere reaches, in metres.
    pub height: f32,
    /// How thick the air is, 1 being Earth's however tall it is: the haze scales with `height`.
    pub density: f32,
    /// The colour of the clear sky at noon; sunsets take its opposite. Earth's by default.
    pub sky_color: Vec3,
    /// The ground's reflectance, lighting the sky from below.
    pub ground_color: Vec3,
}

impl Default for AtmosphereVolume {
    fn default() -> Self {
        Self {
            active: true,
            radius: 6_360_000.0,
            height: 100_000.0,
            density: 1.0,
            // Earth's Rayleigh scattering, normalised to its blue (Bevy's coefficients).
            sky_color: Vec3::new(0.175_287, 0.409_607, 1.0),
            ground_color: Vec3::splat(0.3),
        }
    }
}

impl Component for AtmosphereVolume {}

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
    /// The ground's reflectance, lighting the sky from below.
    pub ground_albedo: Vec3,
}

impl Default for AtmosphereVolume {
    fn default() -> Self {
        Self {
            active: true,
            radius: 6_360_000.0,
            height: 100_000.0,
            ground_albedo: Vec3::splat(0.3),
        }
    }
}

impl Component for AtmosphereVolume {}

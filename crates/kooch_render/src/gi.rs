//! Global illumination by surfels, after EA SEED's GIBS (#450) as Wicked Engine builds it: a pool
//! kept in a world-space grid of cascaded levels and spawned from the visibility buffer's depth
//! (#2149), lit by rays through the depth that read the frame's radiance (#2151), gathered per pixel
//! into the irradiance the shading's ambient reads (#2150).

mod field;
mod pass;
mod pool;
mod rays;

pub use field::{
    FIELD_CASCADES, FIELD_FORMAT, FIELD_GROWTH, FIELD_SIDE, FieldCascade, FieldUniform, GiField,
};
pub use pass::{HardwareRays, SurfelPaint, SurfelPass, SurfelView};
pub use pool::SurfelPool;
pub use rays::{SceneRays, available as hardware_rays};

/// The pool's size and how big a surfel spawns, from the project's `.rendersettings`.
#[derive(Copy, Clone, Debug, PartialEq)]
pub struct GiSettings {
    /// Whether the shading's ambient reads the surfels. Off, the pool runs only under its debug
    /// views.
    pub enabled: bool,
    /// Slots in the pool: alive plus free always adds up to this.
    pub surfels: u32,
    /// A surfel's radius in screen pixels near the camera; past `SURFEL_GROWTH` it grows faster.
    pub surfel_pixels: f32,
    /// How close a new surfel may spawn to its nearest neighbour near the camera, as a fraction of
    /// the radius; farther levels space wider.
    pub surfel_spacing: f32,
    /// Rays each visible surfel shoots a frame.
    pub rays: u32,
    /// Rays all surfels may shoot a frame beyond `rays`, spent where their light disagrees.
    pub ray_budget: u32,
    /// How far a ray marches through the depth, in metres, before it reads the sky.
    pub ray_reach: f32,
    /// Which rays: [`RAYS_AUTO`], [`RAYS_SCREEN`] or [`RAYS_HARDWARE`].
    pub ray_provider: u32,
    /// How far a hardware ray looks for a hit off screen, in metres.
    pub hardware_reach: f32,
    /// The finest terrain field cascade's side in metres; each coarser one is four times wider.
    pub field_reach: f32,
}

/// Hardware rays where the device has them, the screen's otherwise.
pub const RAYS_AUTO: u32 = 0;
/// Rays marched through the depth buffer only; off screen they read the sky.
pub const RAYS_SCREEN: u32 = 1;
/// Hardware ray queries for what leaves the screen (#2152); the screen's without the feature.
pub const RAYS_HARDWARE: u32 = 2;

impl Default for GiSettings {
    fn default() -> Self {
        Self {
            enabled: false,
            surfels: 65_536,
            surfel_pixels: 32.0,
            surfel_spacing: 0.5,
            rays: 4,
            ray_budget: 131_072,
            ray_reach: 10.0,
            ray_provider: RAYS_AUTO,
            hardware_reach: 500.0,
            field_reach: 32.0,
        }
    }
}

/// What the pool's size is clamped to: a settings file is text anyone can write a zero into.
pub const SURFELS_RANGE: (u32, u32) = (1_024, 1 << 20);

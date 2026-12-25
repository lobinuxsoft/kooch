//! Global illumination (#450) by Split Radiance Cascades (#2202): probes hashed around the surfaces
//! the camera sees, lit by world rays and read into the irradiance the shading's ambient takes.

mod field;
mod rays;
mod scene;
mod split;

pub use field::{
    FIELD_CASCADES, FIELD_FORMAT, FIELD_GROWTH, FIELD_SIDE, FieldCascade, FieldUniform, GiField,
};
pub use rays::{SceneRays, available as hardware_rays};
pub use scene::{HardwareRays, RayScene, SunPages};
pub use split::{SplitGeometry, SplitPaint, SplitPass, SplitPool, SplitView};

/// The probes' pool, rays and memory, from the project's `.rendersettings`.
#[derive(Copy, Clone, Debug, PartialEq)]
pub struct GiSettings {
    /// Whether the shading's ambient reads the GI. Off, it runs only under its debug views.
    pub enabled: bool,
    /// Which rays: [`RAYS_AUTO`], [`RAYS_SCREEN`] or [`RAYS_HARDWARE`].
    pub ray_provider: u32,
    /// How far a hardware ray looks for a hit off screen, in metres.
    pub hardware_reach: f32,
    /// The finest terrain field cascade's side in metres; each coarser one is four times wider.
    pub field_reach: f32,
    /// Finest probes the split cascades keep (#2202).
    pub probes: u32,
    /// Their spacing at the eye, in metres; it doubles with every level.
    pub probe_spacing: f32,
    /// Cells from the eye to the end of a level: higher is finer everywhere.
    pub probe_density: f32,
    /// Cascades that run, 2 to 4: more see further into the directions and hold more bins.
    pub probe_cascades: u32,
    /// Side in pixels of the tile that shoots one ray a frame.
    pub probe_tile: u32,
    /// Pixels between the points that read the probes; the ones between are filled from them.
    pub probe_grid: u32,
    /// Extra rays a frame for new probes, as a share of the tiles' own: 0 for none.
    pub probe_extra: f32,
    /// Hits that share one bounce ray a frame, 0 for no bounce: the hits are lit once.
    pub probe_bounce: u32,
    /// How much of a bin's old light each frame keeps: higher is smoother and slower to change.
    pub probe_decay: f32,
}

/// Hardware rays where the device has them, the terrain field's only otherwise.
pub const RAYS_AUTO: u32 = 0;
/// Rays against the terrain's field only: meshes are invisible to them.
pub const RAYS_SCREEN: u32 = 1;
/// Hardware ray queries for what leaves the screen (#2152); the screen's without the feature.
pub const RAYS_HARDWARE: u32 = 2;

impl Default for GiSettings {
    fn default() -> Self {
        Self {
            enabled: false,
            ray_provider: RAYS_AUTO,
            hardware_reach: 500.0,
            field_reach: 32.0,
            probes: 16_384,
            probe_spacing: 0.25,
            probe_density: 32.0,
            probe_cascades: 3,
            probe_tile: 4,
            probe_grid: 2,
            probe_extra: 0.25,
            probe_bounce: 1,
            probe_decay: 0.97,
        }
    }
}

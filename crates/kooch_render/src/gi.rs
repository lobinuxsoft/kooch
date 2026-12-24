//! Global illumination by surfels, after EA SEED's GIBS (#450) as Wicked Engine builds it: a pool
//! kept in a world-space grid of cascaded levels and spawned from the visibility buffer's depth
//! (#2149), lit by world rays from every surfel after webgiya, guided and occluded by each surfel's
//! radial depth (#2166), gathered per pixel into the irradiance the shading's ambient reads (#2150).

mod budget;
mod far;
mod far_pass;
mod field;
mod pass;
mod pool;
mod rays;
mod requests;
mod scene;
mod split;

pub use budget::{
    FAR as FAR_STAGE, GiBudget, GiBudgetStats, RAYS as RAYS_STAGE, SCENE as SCENE_STAGE,
};
pub use far::{FAR_FORMAT, FAR_GROWTH, FAR_LEVELS, FAR_SIDE, FarLevel, FarUniform, GiFar};
pub use far_pass::FarPass;
pub use field::{
    FIELD_CASCADES, FIELD_FORMAT, FIELD_GROWTH, FIELD_SIDE, FieldCascade, FieldUniform, GiField,
};
pub use pass::{SurfelPaint, SurfelPass, SurfelView};
pub use pool::SurfelPool;
pub use rays::{SceneRays, available as hardware_rays};
pub use scene::{HardwareRays, RayScene, SurfelPages};
pub use split::{SplitGeometry, SplitPaint, SplitPass, SplitPool, SplitView};

/// The pool's size and how big a surfel spawns, from the project's `.rendersettings`.
#[derive(Copy, Clone, Debug, PartialEq)]
pub struct GiSettings {
    /// Whether the shading's ambient reads the GI. Off, each method runs only under its debug views.
    pub enabled: bool,
    /// Who lights the ambient: [`GI_SURFELS`] or [`GI_PROBES`].
    pub method: u32,
    /// Slots in the pool: alive plus free always adds up to this.
    pub surfels: u32,
    /// A surfel's radius in screen pixels near the camera; past `SURFEL_GROWTH` it grows faster.
    pub surfel_pixels: f32,
    /// The distance between surfels, as a fraction of their radius, 0.5 at least.
    pub surfel_spacing: f32,
    /// Rays a surfel shoots on its turn: every frame while newborn or disagreeing, every 1–8 frames
    /// once settled, by distance.
    pub rays: u32,
    /// Rays all surfels may shoot a frame beyond `rays`, spent where their light disagrees.
    pub ray_budget: u32,
    /// Which rays: [`RAYS_AUTO`], [`RAYS_SCREEN`] or [`RAYS_HARDWARE`].
    pub ray_provider: u32,
    /// How far a hardware ray looks for a hit off screen, in metres.
    pub hardware_reach: f32,
    /// The finest terrain field cascade's side in metres; each coarser one is four times wider.
    pub field_reach: f32,
    /// How far off its plane a surfel still lights a pixel, in metres near the camera (#2185):
    /// thin, so light stops leaking through gaps and walls; grows with the pixel's footprint.
    pub surfel_slab: f32,
    /// Past this distance in metres the far layer (#2153) lights the terrain and no surfel lives;
    /// 0 keeps the surfels to their own reach.
    pub far_from: f32,
    /// The far layer's finest window side in metres; each coarser one is four times wider.
    pub far_reach: f32,
    /// The ground's albedo in the far layer's sun bounce.
    pub far_albedo: f32,
    /// GPU milliseconds the surfels' rays aim for (#2177), scaling `ray_budget`; 0 is no target.
    pub rays_ms: f32,
    /// GPU milliseconds the far layer's light aims for, scaling the levels lit a frame; 0 is one.
    pub far_ms: f32,
    /// The rays as src-dgi's Surfel Radiance Cascades, the surfels as c0.
    pub cascades: bool,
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
    /// Hits that share one bounce ray a frame, 0 for no bounce: the hits are lit once.
    pub probe_bounce: u32,
    /// How much of a bin's old light each frame keeps: higher is smoother and slower to change.
    pub probe_decay: f32,
}

/// Surfels, and the far layer past them.
pub const GI_SURFELS: u32 = 0;
/// Split Radiance Cascades (#2202), at every distance.
pub const GI_PROBES: u32 = 1;

impl GiSettings {
    /// Whether the surfels light the frame.
    pub fn surfels_light(&self) -> bool {
        self.enabled && self.method != GI_PROBES
    }

    /// Whether the split cascades' probes light the frame.
    pub fn probes_light(&self) -> bool {
        self.enabled && self.method == GI_PROBES
    }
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
            method: GI_SURFELS,
            surfels: 65_536,
            surfel_pixels: 32.0,
            surfel_spacing: 0.5,
            rays: 4,
            ray_budget: 131_072,
            ray_provider: RAYS_AUTO,
            hardware_reach: 500.0,
            field_reach: 32.0,
            surfel_slab: 0.12,
            far_from: 100.0,
            far_reach: 2_048.0,
            far_albedo: 0.3,
            rays_ms: 0.0,
            far_ms: 0.0,
            cascades: true,
            probes: 16_384,
            probe_spacing: 0.25,
            probe_density: 32.0,
            probe_cascades: 3,
            probe_tile: 4,
            probe_grid: 2,
            probe_bounce: 1,
            probe_decay: 0.97,
        }
    }
}

/// What the pool's size is clamped to: a settings file is text anyone can write a zero into.
pub const SURFELS_RANGE: (u32, u32) = (1_024, 1 << 20);

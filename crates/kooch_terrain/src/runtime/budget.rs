//! What a binding holds of the terrain's payload (#1968, #2076, #2078): each array grows to `FILL` of
//! it, and the plan holds no more blocks than those bytes allow.

use super::layout::RuntimeStats;

/// Share of each binding the payload may fill; the rest absorbs a regeneration holding two meshes
/// per block, and blocks denser than the mean.
const FILL: f64 = 0.85;

/// The most bytes the terrain holds, whatever the device offers (#2114).
pub(super) const CAP: u64 = 2 << 30;

/// Bytes the terrain may hold, `held` now: half of what the rest of the device's use leaves, so
/// textures, effects and particles keep the other half, and never past `CAP`.
pub(super) fn cap(vram: Option<kooch_core::gpu::vram::Vram>, held: u64) -> u64 {
    let Some(vram) = vram else {
        return CAP;
    };
    let others = vram.used.saturating_sub(held);
    (vram.total.saturating_sub(others) / 2).min(CAP)
}

/// What the planets' LOD distance is scaled by: below 1 while the payload cannot hold the ground as
/// authored (#2114). It waits for the ground to settle at each value before moving again, or it runs
/// past what it is after and swings from end to end (#2118).
pub(super) struct Detail {
    pub scale: f32,
    /// The frame of the last move, and the plan in flight on it.
    moved: u32,
    plan: Option<u32>,
    /// The highest it climbs back to: under where a generation last found no room.
    ceiling: f32,
    dropped: u32,
}

impl Default for Detail {
    fn default() -> Self {
        Self {
            scale: 1.0,
            moved: 0,
            plan: None,
            ceiling: 1.0,
            dropped: 0,
        }
    }
}

impl Detail {
    const FLOOR: f32 = 0.25;
    /// Share of the payload a settled ground aims at, and the band it is left alone in. The rest
    /// is room for the meshes a generation replaces.
    const AIM: f32 = 0.6;
    const BAND: [f32; 2] = [0.5, 0.7];
    /// The most one generation climbs, so what it adds fits beside what it replaces.
    const CLIMB: f32 = 1.1;
    /// What finding no room costs.
    const FAIL: f32 = 0.85;
    /// Share under which the ground is another one, and where the last failed says nothing.
    const LIGHT: f32 = 0.4;
    /// Plans a camera that never rests is waited for: one plan moves the ground one level.
    const PATIENCE: u32 = 4;

    /// Reads a generation that landed. `share` is the fullest array's, of what it may still grow
    /// to; `slots` whether the atlas has room for finer ground; `frame` the one to be recorded.
    pub fn settle(&mut self, s: &RuntimeStats, frame: u32, share: f32, slots: bool) {
        if s.frame < self.moved {
            return;
        }
        // The plan in flight mixes both scales: only those begun after it tell what the last cost.
        let plan = *self.plan.get_or_insert(s.plan);
        let since = s.plan.wrapping_sub(plan);
        let failed = s.dropped != self.dropped && share > Self::LIGHT;
        if since == 0 || (s.listed > 0 && since < Self::PATIENCE) {
            return;
        }
        self.dropped = s.dropped;
        if share < Self::LIGHT {
            self.ceiling = 1.0;
        }
        // Load grows slower than the scale squared, so the root never crosses the aim.
        let step = (Self::AIM / share.max(1e-3)).sqrt();
        let step = if failed {
            self.ceiling = self.scale * Self::FAIL;
            step.min(Self::FAIL)
        } else if share > Self::BAND[1] {
            step
        } else if share < Self::BAND[0] && slots {
            step.min(Self::CLIMB)
                .min((self.ceiling / self.scale).max(1.0))
        } else {
            1.0
        };
        let scale = (self.scale * step).clamp(Self::FLOOR, 1.0);
        if scale != self.scale {
            self.scale = scale;
            self.moved = frame;
            self.plan = None;
        }
    }
}

/// Blocks a generation may make beside the `resident` ones, which fill `share` of the payload: one
/// too large finds no room, and all it made is thrown away and made again (#2118).
pub(super) fn batch(resident: u32, share: f32) -> u32 {
    /// Its seams double a block, and the two generations before it still wait to be given back.
    const PARTS: f32 = 6.0;
    const LEAST: f32 = 64.0;
    let room = resident as f32 * (1.0 / share.max(1e-3) - 1.0);
    (room / PARTS).max(LEAST) as u32
}

/// Blocks `cap` bytes hold at `per_block` each.
pub(super) fn affordable(cap: u64, per_block: u64) -> u32 {
    (cap / per_block.max(1)).min(u64::from(u32::MAX)) as u32
}

/// Bytes of one element per payload array as the heap counts it: a vertex with its tile, meshlet
/// vertices, triangle words, meshlets.
pub(super) const ELEMENT_BYTES: [u64; 4] = [96, 4, 4, 112];

/// Per payload array, the most it may hold under a binding of `limit` bytes, in the units of
/// `GpuMeshSizes` (triangles in bytes).
pub(super) fn ceiling(limit: u64) -> [u32; 4] {
    let room = (limit as f64 * FILL) as u64;
    super::payload::WIDEST.map(|bytes| (room / bytes).min(u64::from(u32::MAX)) as u32)
}

/// Blocks whose meshes fit `ceiling` at what the `resident` ones hold now (`live`, in elements).
pub(super) fn blocks(resident: u32, live: [u32; 4], ceiling: [u32; 4], capacity: u32) -> u32 {
    if resident == 0 {
        return capacity;
    }
    live.into_iter()
        .zip(ceiling)
        .filter(|&(live, _)| live > 0)
        .map(|(live, room)| u64::from(resident) * u64::from(room) / u64::from(live))
        .min()
        .map_or(capacity, |blocks| blocks.min(u64::from(capacity)) as u32)
}

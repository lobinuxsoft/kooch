//! What a binding holds of the terrain's payload (#1968, #2076, #2078): each array grows to `FILL` of
//! it, and the plan holds no more blocks than those bytes allow.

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

/// Blocks `cap` bytes hold at `per_block` each.
/// The LOD scale's next step: down while the ground asks for room the cap will not give, back up
/// once an eighth of the slots sits free. Far blocks fall under their ring first and give theirs up.
pub(super) fn rescale(scale: f32, short: bool, free: u32, slots: u32) -> f32 {
    const FLOOR: f32 = 0.25;
    if short {
        (scale * 0.97).max(FLOOR)
    } else if u64::from(free) * 8 > u64::from(slots) {
        (scale * 1.01).min(1.0)
    } else {
        scale
    }
}

pub(super) fn affordable(cap: u64, per_block: u64) -> u32 {
    (cap / per_block.max(1)).min(u64::from(u32::MAX)) as u32
}

/// Bytes of one element per payload array as the heap counts it: vertices, meshlet vertices,
/// triangle words, meshlets. Mirrors `VERTEX_FLOATS` and `MESHLET_WORDS` in heap.wgsl.
pub(super) const ELEMENT_BYTES: [u64; 4] = [32, 4, 4, 112];

/// Per payload array, the most it may hold under a binding of `limit` bytes, in the units of
/// `GpuMeshSizes` (triangles in bytes).
pub(super) fn ceiling(limit: u64) -> [u32; 4] {
    let room = (limit as f64 * FILL) as u64;
    super::payload::STRIDES.map(|bytes| (room / bytes).min(u64::from(u32::MAX)) as u32)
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

//! What a binding holds of the terrain's payload (#1968, #2076, #2078): each array grows to `FILL` of
//! it, and the plan holds no more blocks than those bytes allow.

/// Share of each binding the payload may fill; the rest absorbs a regeneration holding two meshes
/// per block, and blocks denser than the mean.
const FILL: f64 = 0.85;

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

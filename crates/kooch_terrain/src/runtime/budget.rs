//! What the meshlet pool's bindings leave the runtime (#1968, #2076): the region grows only into
//! what the other meshes leave, and the plan holds no more blocks than those bytes allow.

use kooch_render::meshlet::{GpuMeshSizes, PoolUsage};

/// Share of each binding the region may fill; the rest absorbs a regeneration holding two meshes
/// per block, and blocks denser than the mean.
const FILL: f64 = 0.85;

/// Bytes of one element per payload array as the heap counts it: vertices, meshlet vertices,
/// triangle words, meshlets. Mirrors `VERTEX_FLOATS` and `MESHLET_WORDS` in heap.wgsl.
pub(super) const ELEMENT_BYTES: [u64; 4] = [32, 4, 4, 112];

pub(super) const fn arrays(s: GpuMeshSizes) -> [u32; 4] {
    [s.vertices, s.meshlet_vertices, s.triangle_bytes, s.meshlets]
}

pub(super) const fn sizes_of(a: [u32; 4]) -> GpuMeshSizes {
    GpuMeshSizes {
        vertices: a[0],
        meshlet_vertices: a[1],
        triangle_bytes: a[2],
        meshlets: a[3],
    }
}

/// Per payload array, the most the region may hold: `FILL` of its binding, less the other meshes.
pub(super) fn ceiling(usage: PoolUsage, region: GpuMeshSizes) -> [u32; 4] {
    let (used, room, region) = (arrays(usage.used), arrays(usage.room), arrays(region));
    std::array::from_fn(|a| {
        let others = used[a].saturating_sub(region[a]);
        ((f64::from(room[a]) * FILL) as u32).saturating_sub(others)
    })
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

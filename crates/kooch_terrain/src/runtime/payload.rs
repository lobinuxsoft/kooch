//! The terrain's payload (#2078): vertices, meshlet vertices, triangle bytes and meshlets in
//! buffers of its own, so growing them copies the terrain and never repacks the shared pool.

use kooch_render::meshlet::{GpuMeshSizes, TerrainPayload};

/// Bytes per element of each array, in `GpuMeshSizes` units (triangles count bytes).
const STRIDES: [u64; 4] = [32, 4, 1, 112];
/// Bytes of a face's tile (#2067). There is one for every vertex, since a mesh has fewer faces than
/// vertices, so a mesh's pages hold both. Mirrors `TILE_WORDS` in write.wgsl.
const TILE: u64 = 64;
/// Bytes one more element of each array costs over every buffer it grows.
pub(super) const COSTS: [u64; 4] = [32 + TILE, 4, 1, 112];
/// Bytes it takes in the largest of them, which is what a binding limits.
pub(super) const WIDEST: [u64; 4] = [TILE, 4, 1, 112];

const USAGE: wgpu::BufferUsages = wgpu::BufferUsages::STORAGE
    .union(wgpu::BufferUsages::COPY_SRC)
    .union(wgpu::BufferUsages::COPY_DST);

pub(super) struct Payload {
    pub buffers: TerrainPayload,
    /// What the buffers hold, which the heap allocates within.
    pub sizes: GpuMeshSizes,
    /// The free vertex pages and meshlet slots, a stack of indices each (#2114).
    pub free: [wgpu::Buffer; 2],
    /// Whether `buffers.tiles` has room for them.
    pub tiled: bool,
}

fn arrays(s: GpuMeshSizes) -> [u32; 4] {
    [s.vertices, s.meshlet_vertices, s.triangle_bytes, s.meshlets]
}

// Mirror `PAGE`, `MV_SLOT` and `TRI_WORDS` in common.wgsl.
const PAGE: u32 = 64;
pub(super) const MV_SLOT: u32 = 256;
const TRI_WORDS: u32 = 93;

/// Vertex pages and meshlet slots `s` holds, as `units` in heap.wgsl counts them.
pub(super) fn units(s: GpuMeshSizes) -> [u32; 2] {
    let slots = (s.meshlet_vertices / MV_SLOT).min(s.triangle_bytes / 4 / TRI_WORDS);
    [s.vertices / PAGE, slots]
}

const FREE_LABELS: [&str; 2] = [
    "kooch_terrain::payload::free_pages",
    "kooch_terrain::payload::free_slots",
];

fn buffer(device: &wgpu::Device, label: &str, elements: u32, stride: u64) -> wgpu::Buffer {
    device.create_buffer(&wgpu::BufferDescriptor {
        label: Some(label),
        // A binding holds at least one record.
        size: (u64::from(elements) * stride).max(128).next_multiple_of(4),
        usage: USAGE,
        mapped_at_creation: false,
    })
}

const TILES_LABEL: &str = "kooch_terrain::payload::tiles";

const LABELS: [&str; 4] = [
    "kooch_terrain::payload::vertices",
    "kooch_terrain::payload::indices",
    "kooch_terrain::payload::triangles",
    "kooch_terrain::payload::meshlets",
];

impl Payload {
    pub fn new(device: &wgpu::Device, sizes: GpuMeshSizes) -> Self {
        let [vertices, indices, triangles, meshlets] =
            std::array::from_fn(|a| buffer(device, LABELS[a], arrays(sizes)[a], STRIDES[a]));
        let free = std::array::from_fn(|k| buffer(device, FREE_LABELS[k], units(sizes)[k], 4));
        Self {
            buffers: TerrainPayload {
                vertices,
                indices,
                triangles,
                meshlets,
                tiles: buffer(device, TILES_LABEL, sizes.vertices, TILE),
            },
            sizes,
            free,
            tiled: true,
        }
    }

    /// Takes room for tiles, or gives it back once no mesh has any.
    pub fn hold_tiles(&mut self, device: &wgpu::Device, tiled: bool) {
        if tiled != self.tiled {
            let elements = if tiled { self.sizes.vertices } else { 0 };
            self.buffers.tiles = buffer(device, TILES_LABEL, elements, TILE);
            self.tiled = tiled;
        }
    }

    /// Grows every array `sizes` asks more of, carrying its bytes: the meshes' offsets and the
    /// heap's free lists live in them. True when a buffer was replaced.
    pub fn grow(
        &mut self,
        device: &wgpu::Device,
        encoder: &mut wgpu::CommandEncoder,
        sizes: GpuMeshSizes,
    ) -> bool {
        let (old, new) = (arrays(self.sizes), arrays(sizes));
        let b = &mut self.buffers;
        let slots = [
            &mut b.vertices,
            &mut b.indices,
            &mut b.triangles,
            &mut b.meshlets,
        ];
        let mut grew = false;
        for (a, slot) in slots.into_iter().enumerate() {
            if new[a] <= old[a] {
                continue;
            }
            let grown = buffer(device, LABELS[a], new[a], STRIDES[a]);
            encoder.copy_buffer_to_buffer(slot, 0, &grown, 0, slot.size());
            *slot = grown;
            grew = true;
        }
        if self.tiled && new[0] > old[0] {
            let grown = buffer(device, TILES_LABEL, new[0], TILE);
            encoder.copy_buffer_to_buffer(&b.tiles, 0, &grown, 0, b.tiles.size());
            b.tiles = grown;
        }
        let before = units(self.sizes);
        self.sizes = GpuMeshSizes {
            vertices: new[0].max(old[0]),
            meshlet_vertices: new[1].max(old[1]),
            triangle_bytes: new[2].max(old[2]),
            meshlets: new[3].max(old[3]),
        };
        // A stack keeps its entries: what it counts lives in the heap.
        for (k, (after, before)) in units(self.sizes).into_iter().zip(before).enumerate() {
            if after > before {
                let grown = buffer(device, FREE_LABELS[k], after, 4);
                encoder.copy_buffer_to_buffer(&self.free[k], 0, &grown, 0, self.free[k].size());
                self.free[k] = grown;
                grew = true;
            }
        }
        if grew {
            // A grow short of double happens only under the memory cap (#2114).
            tracing::info!(
                target: "kooch_terrain",
                from = ?old,
                to = ?arrays(self.sizes),
                "terrain payload grew"
            );
        }
        grew
    }
}

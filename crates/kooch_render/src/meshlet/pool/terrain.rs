//! The terrain's payload (#2078): its vertices, meshlet vertices, triangle words and meshlets live
//! in buffers of its own, so its growth never repacks the shared pool. A meshlet or vertex id
//! with `TERRAIN_MESHLET` set reads them; see `meshlet_terrain.wgsl`.

use super::gpu::USAGE;

/// The four buffers, handed over by their producer each frame.
#[derive(Clone, Debug)]
pub struct TerrainPayload {
    pub vertices: wgpu::Buffer,
    pub indices: wgpu::Buffer,
    pub triangles: wgpu::Buffer,
    pub meshlets: wgpu::Buffer,
}

impl TerrainPayload {
    /// One small buffer in every slot, for a scene without terrain: a binding holds at least one
    /// record, and a meshlet is 112 bytes.
    pub(super) fn blank(device: &wgpu::Device) -> Self {
        let buffer = device.create_buffer(&wgpu::BufferDescriptor {
            label: Some("terrain_payload_blank"),
            size: 128,
            usage: USAGE,
            mapped_at_creation: false,
        });
        Self {
            vertices: buffer.clone(),
            indices: buffer.clone(),
            triangles: buffer.clone(),
            meshlets: buffer,
        }
    }

    pub(super) fn bytes(&self) -> u64 {
        self.vertices.size() + self.indices.size() + self.triangles.size() + self.meshlets.size()
    }
}

/// The terrain's octree and SDF atlas, which the GI rays march off screen (#2155): the geometry the
/// meshlets are cut from, so a ray needs no acceleration structure of its own.
#[derive(Clone, Debug)]
pub struct TerrainField {
    pub nodes: wgpu::Buffer,
    pub planets: wgpu::Buffer,
    pub levels: wgpu::Buffer,
    /// Each planet's roots: `Held.roots` is their brood.
    pub held: wgpu::Buffer,
    /// The instance rows the terrain's rows copy, for their material.
    pub templates: wgpu::Buffer,
    pub atlas: wgpu::TextureView,
    /// Tiles along x and y; a slot is laid out x fastest.
    pub tiles: [u32; 2],
}

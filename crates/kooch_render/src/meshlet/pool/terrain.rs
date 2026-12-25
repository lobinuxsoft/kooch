//! The terrain's payload (#2078): its vertices, meshlet vertices, triangle words and meshlets live
//! in buffers of its own, so its growth never repacks the shared pool. A meshlet or vertex id
//! with `TERRAIN_MESHLET` set reads them; see `meshlet_terrain.wgsl`.

use super::gpu::USAGE;

/// Its buffers, handed over by their producer each frame.
#[derive(Clone, Debug)]
pub struct TerrainPayload {
    pub vertices: wgpu::Buffer,
    pub indices: wgpu::Buffer,
    pub triangles: wgpu::Buffer,
    pub meshlets: wgpu::Buffer,
    /// A distant face's 4 × 4 texels of layers and normal (#2067), 16 words each; see
    /// `terrain_tiles.wgsl`.
    pub tiles: wgpu::Buffer,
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
            meshlets: buffer.clone(),
            tiles: buffer,
        }
    }

    pub(super) fn bytes(&self) -> u64 {
        [
            &self.vertices,
            &self.indices,
            &self.triangles,
            &self.meshlets,
            &self.tiles,
        ]
        .iter()
        .map(|buffer| buffer.size())
        .sum()
    }
}

/// The terrain's planets, as the GI rays colour a hit on its field (#2158): which planet's ground
/// it is and that planet's material.
#[derive(Clone, Debug)]
pub struct TerrainField {
    pub planets: wgpu::Buffer,
    pub levels: wgpu::Buffer,
    /// The instance rows the terrain's rows copy, for their material.
    pub templates: wgpu::Buffer,
}

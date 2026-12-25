//! GPU-resident meshlet mesh — storage buffers + bind group layout for the upcoming compute culling
//! shader.

use wgpu::util::DeviceExt;

use crate::mesh::MeshVertex;

use super::asset::MeshletMesh;

/// GPU-resident counterpart of [`MeshletMesh`]. Owns four `wgpu::Buffer`s; dropping it releases all
/// four.
pub struct GpuMeshletMesh {
    pub vertices: wgpu::Buffer,
    pub meshlet_vertices: wgpu::Buffer,
    pub meshlet_triangles: wgpu::Buffer,
    pub descriptors: wgpu::Buffer,
    /// Number of meshlets — used for the compute culling dispatch
    /// (one workgroup per meshlet typically).
    pub meshlet_count: u32,
    /// Vertex count in the shared pool.
    pub vertex_count: u32,
    /// Total triangle count summed across every meshlet.
    pub triangle_count: u32,
}

impl GpuMeshletMesh {
    /// Bytes used by the vertex stream.
    pub fn vertex_bytes(&self) -> u64 {
        self.vertex_count as u64 * std::mem::size_of::<MeshVertex>() as u64
    }
}

impl MeshletMesh {
    /// Uploads the meshlet mesh to GPU as four storage buffers
    /// (`STORAGE | COPY_DST`). The caller binds them via the layout
    /// from [`meshlet_bind_group_layout`].
    pub fn upload(&self, device: &wgpu::Device) -> GpuMeshletMesh {
        let vertices = device.create_buffer_init(&wgpu::util::BufferInitDescriptor {
            label: Some("meshlet_vertex_pool"),
            contents: bytemuck::cast_slice(&self.vertices),
            usage: wgpu::BufferUsages::STORAGE | wgpu::BufferUsages::COPY_DST,
        });
        let meshlet_vertices = device.create_buffer_init(&wgpu::util::BufferInitDescriptor {
            label: Some("meshlet_vertices"),
            contents: bytemuck::cast_slice(&self.meshlet_vertices),
            usage: wgpu::BufferUsages::STORAGE | wgpu::BufferUsages::COPY_DST,
        });
        let padded_triangles = pad_to_4(&self.meshlet_triangles);
        let meshlet_triangles = device.create_buffer_init(&wgpu::util::BufferInitDescriptor {
            label: Some("meshlet_triangles"),
            contents: &padded_triangles,
            usage: wgpu::BufferUsages::STORAGE | wgpu::BufferUsages::COPY_DST,
        });
        // wgpu storage buffers must align to 4 bytes; the triangle
        // stream may have an odd byte count (3 bytes per triangle), so
        // we pad to the next 4-byte boundary.
        let descriptors = device.create_buffer_init(&wgpu::util::BufferInitDescriptor {
            label: Some("meshlet_descriptors"),
            contents: bytemuck::cast_slice(&self.meshlets),
            usage: wgpu::BufferUsages::STORAGE | wgpu::BufferUsages::COPY_DST,
        });

        GpuMeshletMesh {
            vertices,
            meshlet_vertices,
            meshlet_triangles,
            descriptors,
            meshlet_count: self.meshlet_count(),
            vertex_count: self.total_vertex_count(),
            triangle_count: self.total_triangle_count(),
        }
    }
}

fn pad_to_4(bytes: &[u8]) -> Vec<u8> {
    let mut out = bytes.to_vec();
    while out.len() % 4 != 0 {
        out.push(0);
    }
    out
}

/// Bind group layout slot indices.
pub mod binding {
    pub const VERTICES: u32 = 0;
    pub const MESHLET_VERTICES: u32 = 1;
    pub const MESHLET_TRIANGLES: u32 = 2;
    pub const DESCRIPTORS: u32 = 3;
    /// The terrain's payload, in the same order (#2078). `meshlet_terrain.wgsl`.
    pub const TERRAIN_VERTICES: u32 = 4;
    pub const TERRAIN_INDICES: u32 = 5;
    pub const TERRAIN_TRIANGLES: u32 = 6;
    pub const TERRAIN_MESHLETS: u32 = 7;
    /// Its distant faces' layers and normals (#2067). `terrain_tiles.wgsl`.
    pub const TERRAIN_TILES: u32 = 8;
}

/// The mesh stage where the device has one (#2134). A layout naming `MESH` without the feature is
/// rejected, and one without it cannot bind to the shadow pages' mesh pipeline.
pub fn mesh_stage(device: &wgpu::Device) -> wgpu::ShaderStages {
    if device
        .features()
        .contains(wgpu::Features::EXPERIMENTAL_MESH_SHADER)
    {
        wgpu::ShaderStages::MESH
    } else {
        wgpu::ShaderStages::empty()
    }
}

/// The layout the cull, the raster stages and the shadow pages' mesh shader all read.
pub fn meshlet_bind_group_layout(device: &wgpu::Device) -> wgpu::BindGroupLayout {
    let entries: [wgpu::BindGroupLayoutEntry; 9] =
        std::array::from_fn(|binding| wgpu::BindGroupLayoutEntry {
            binding: binding as u32,
            visibility: wgpu::ShaderStages::COMPUTE
                | wgpu::ShaderStages::VERTEX
                | wgpu::ShaderStages::FRAGMENT
                | mesh_stage(device),
            ty: wgpu::BindingType::Buffer {
                ty: wgpu::BufferBindingType::Storage { read_only: true },
                has_dynamic_offset: false,
                min_binding_size: None,
            },
            count: None,
        });
    device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
        label: Some("meshlet_bgl"),
        entries: &entries,
    })
}

/// The group over its buffers in binding order.
fn geometry_group(
    device: &wgpu::Device,
    layout: &wgpu::BindGroupLayout,
    label: &str,
    buffers: [&wgpu::Buffer; 9],
) -> wgpu::BindGroup {
    let entries: Vec<wgpu::BindGroupEntry> = buffers
        .iter()
        .zip(0u32..)
        .map(|(buffer, binding)| wgpu::BindGroupEntry {
            binding,
            resource: buffer.as_entire_binding(),
        })
        .collect();
    device.create_bind_group(&wgpu::BindGroupDescriptor {
        label: Some(label),
        layout,
        entries: &entries,
    })
}

/// Helper that constructs a bind group from a [`GpuMeshletMesh`] using
/// the layout from [`meshlet_bind_group_layout`].
pub fn meshlet_bind_group(
    device: &wgpu::Device,
    layout: &wgpu::BindGroupLayout,
    mesh: &GpuMeshletMesh,
) -> wgpu::BindGroup {
    let own = [
        &mesh.vertices,
        &mesh.meshlet_vertices,
        &mesh.meshlet_triangles,
        &mesh.descriptors,
    ];
    // A lone mesh has no terrain meshlet, so its own buffers fill those slots unread.
    geometry_group(
        device,
        layout,
        "meshlet_bg",
        std::array::from_fn(|i| own[i % 4]),
    )
}

/// Builds the meshlet bind group from the multi-mesh [`super::pool::GpuGlobalMeshPool`] using the
/// same [`meshlet_bind_group_layout`].
pub fn pool_meshlet_bind_group(
    device: &wgpu::Device,
    layout: &wgpu::BindGroupLayout,
    pool: &super::pool::GpuGlobalMeshPool,
) -> wgpu::BindGroup {
    let terrain = pool.terrain();
    geometry_group(
        device,
        layout,
        "pool_meshlet_bg",
        [
            &pool.vertices,
            &pool.meshlet_vertices,
            &pool.meshlet_triangles,
            &pool.meshlets,
            &terrain.vertices,
            &terrain.indices,
            &terrain.triangles,
            &terrain.meshlets,
            &terrain.tiles,
        ],
    )
}

/// The four pool buffers the meshlet bind group reads, compared by identity.
///
/// 🔴 `GpuGlobalMeshPool::sync` replaces a buffer when the pool outgrows it, and a bind group over
/// a replaced buffer reads freed memory. Same guard as `LampKeys` in the lamp cull.
#[derive(PartialEq)]
pub struct PoolKeys {
    vertices: wgpu::Buffer,
    meshlet_vertices: wgpu::Buffer,
    meshlet_triangles: wgpu::Buffer,
    meshlets: wgpu::Buffer,
    /// The terrain's, which its producer replaces as it grows (#2078).
    terrain: [wgpu::Buffer; 5],
}

impl PoolKeys {
    pub fn of(pool: &super::pool::GpuGlobalMeshPool) -> Self {
        let t = pool.terrain();
        Self {
            vertices: pool.vertices.clone(),
            meshlet_vertices: pool.meshlet_vertices.clone(),
            meshlet_triangles: pool.meshlet_triangles.clone(),
            meshlets: pool.meshlets.clone(),
            terrain: [
                t.vertices.clone(),
                t.indices.clone(),
                t.triangles.clone(),
                t.meshlets.clone(),
                t.tiles.clone(),
            ],
        }
    }
}

/// A pool bind group kept across frames, with what it was built over (#1558).
pub struct PoolBinding {
    pub group: wgpu::BindGroup,
    pub keys: PoolKeys,
}

#[cfg(test)]
mod tests;

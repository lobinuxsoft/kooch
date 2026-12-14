//! The scene's acceleration structures for the surfels' hardware rays (#2152): one BLAS per mesh,
//! built once from its finest triangles, the terrain's in one of its own (#2155), and a TLAS of
//! the drawn rows rebuilt every frame.

mod terrain;

use wgpu::util::DeviceExt;

use terrain::TerrainBlas;
pub use terrain::TerrainSource;

use crate::meshlet::GlobalMeshPool;
use crate::meshlet::{INSTANCE_EMPTY, INSTANCE_TRANSPARENT, MeshInstance};

/// What the hardware rays need from the device: ray queries, and the hit triangle handed back for
/// its normal.
pub const RAY_FEATURES: wgpu::Features = wgpu::Features::EXPERIMENTAL_RAY_QUERY
    .union(wgpu::Features::EXPERIMENTAL_RAY_HIT_VERTEX_RETURN);

/// Whether `device` can trace the surfels' rays in hardware.
pub fn available(device: &wgpu::Device) -> bool {
    device.features().contains(RAY_FEATURES)
}

/// The terrain BLAS's custom data: its hits find their row in [`SceneRays::terrain_rows`] by the
/// triangle instead. Mirrors `SURFEL_TERRAIN_HIT` in gi_surfels_rays.wgsl.
const TERRAIN_HIT: u32 = 0x00ff_ffff;
const IDENTITY: [f32; 12] = [1.0, 0.0, 0.0, 0.0, 0.0, 1.0, 0.0, 0.0, 0.0, 0.0, 1.0, 0.0];

const FLAGS: wgpu::AccelerationStructureFlags = wgpu::AccelerationStructureFlags::PREFER_FAST_TRACE
    .union(wgpu::AccelerationStructureFlags::ALLOW_RAY_HIT_VERTEX_RETURN);
/// Meshes built a frame, so a scene loading does not stall one frame on all of them.
const BUILDS_FRAME: usize = 16;
/// Frames a mesh may go undrawn before its BLAS is dropped.
const LINGER: u32 = 600;

/// One mesh's BLAS, or that it has none, for the geometry its key names.
struct MeshBlas {
    key: [u32; 4],
    blas: Option<wgpu::Blas>,
    seen: u32,
}

/// What one BLAS build reads; the buffers are dropped once it is recorded.
struct Pending {
    mesh: usize,
    blas: wgpu::Blas,
    size: wgpu::BlasTriangleGeometrySizeDescriptor,
    vertices: wgpu::Buffer,
    indices: wgpu::Buffer,
}

/// The structures the rays query, shared by every camera. BLAS entries are indexed by mesh id.
pub struct SceneRays {
    tlas: wgpu::Tlas,
    meshes: Vec<Option<MeshBlas>>,
    terrain: TerrainBlas,
    frame: u32,
}

fn tlas(device: &wgpu::Device, max_instances: u32) -> wgpu::Tlas {
    device.create_tlas(&wgpu::CreateTlasDescriptor {
        label: Some("gi_scene_tlas"),
        max_instances,
        flags: FLAGS,
        update_mode: wgpu::AccelerationStructureUpdateMode::Build,
    })
}

/// Column-major 4×4 to the row-major 3×4 a TLAS instance takes.
fn rows_of(m: &[[f32; 4]; 4]) -> [f32; 12] {
    [
        m[0][0], m[1][0], m[2][0], m[3][0], //
        m[0][1], m[1][1], m[2][1], m[3][1], //
        m[0][2], m[1][2], m[2][2], m[3][2],
    ]
}

fn traced(row: &MeshInstance) -> bool {
    row.flags & (INSTANCE_EMPTY | INSTANCE_TRANSPARENT) == 0 && row.layers != 0
}

impl SceneRays {
    pub fn new(device: &wgpu::Device) -> Self {
        Self {
            tlas: tlas(device, 1),
            meshes: Vec::new(),
            terrain: TerrainBlas::new(device),
            frame: 0,
        }
    }

    pub fn tlas(&self) -> &wgpu::Tlas {
        &self.tlas
    }

    /// The row each terrain BLAS triangle came from.
    pub fn terrain_rows(&self) -> &wgpu::Buffer {
        self.terrain.rows()
    }

    /// Builds the BLAS of the meshes `rows[first..]` draw that have none yet, then the TLAS of the
    /// rows whose mesh has one, and the terrain's. A row's index is its custom data, so a hit finds
    /// its material. `frame` is the engine's, so a second camera does not build the terrain again.
    #[allow(clippy::too_many_arguments)]
    pub fn record(
        &mut self,
        device: &wgpu::Device,
        queue: &wgpu::Queue,
        encoder: &mut wgpu::CommandEncoder,
        pool: &GlobalMeshPool,
        rows: &[MeshInstance],
        first: usize,
        terrain: Option<&TerrainSource<'_>>,
        frame: u32,
    ) {
        self.frame = self.frame.wrapping_add(1);
        let pending = self.build_meshes(device, pool, rows.get(first..).unwrap_or_default());
        let build_terrain = terrain
            .is_some_and(|source| self.terrain.record(device, queue, encoder, source, frame));
        let limit = device.limits().max_tlas_instance_count.max(1);
        let mut instances = Vec::new();
        if let Some(blas) = self.terrain.blas().filter(|_| terrain.is_some()) {
            instances.push(wgpu::TlasInstance::new(blas, IDENTITY, TERRAIN_HIT, 0xff));
        }
        for (row, instance) in rows.iter().enumerate().skip(first) {
            if instances.len() as u32 >= limit || !traced(instance) {
                continue;
            }
            let blas = self
                .meshes
                .get(instance.mesh_id as usize)
                .and_then(Option::as_ref)
                .and_then(|m| m.blas.as_ref());
            if let (Some(blas), Ok(row)) = (blas, u32::try_from(row)) {
                instances.push(wgpu::TlasInstance::new(
                    blas,
                    rows_of(&instance.transform),
                    row,
                    0xff,
                ));
            }
        }
        let want = (instances.len() as u32).max(1);
        if self.tlas.get().len() < want as usize {
            self.tlas = tlas(device, want.next_power_of_two().min(limit));
        }
        let count = self.tlas.get().len();
        for (at, slot) in self
            .tlas
            .get_mut_slice(0..count)
            .into_iter()
            .flatten()
            .enumerate()
        {
            *slot = instances.get(at).cloned();
        }
        let mut entries: Vec<wgpu::BlasBuildEntry<'_>> = pending
            .iter()
            .map(|p| wgpu::BlasBuildEntry {
                blas: &p.blas,
                geometry: wgpu::BlasGeometries::TriangleGeometries(vec![
                    wgpu::BlasTriangleGeometry {
                        size: &p.size,
                        vertex_buffer: &p.vertices,
                        first_vertex: 0,
                        vertex_stride: 12,
                        index_buffer: Some(&p.indices),
                        first_index: Some(0),
                        transform_buffer: None,
                        transform_buffer_offset: None,
                    },
                ]),
            })
            .collect();
        if build_terrain {
            entries.extend(self.terrain.entry());
        }
        encoder.build_acceleration_structures(entries.iter(), [&self.tlas]);
        for p in pending {
            if let Some(Some(mesh)) = self.meshes.get_mut(p.mesh) {
                mesh.blas = Some(p.blas);
            }
        }
    }

    /// Creates the BLAS the drawn meshes lack, at most [`BUILDS_FRAME`], and drops those long
    /// undrawn. A mesh whose key changed was replaced or moved: its BLAS is built again.
    fn build_meshes(
        &mut self,
        device: &wgpu::Device,
        pool: &GlobalMeshPool,
        rows: &[MeshInstance],
    ) -> Vec<Pending> {
        let mut pending = Vec::new();
        for instance in rows.iter().filter(|r| traced(r)) {
            let mesh = instance.mesh_id as usize;
            let Some(key) = pool.geometry_key(instance.mesh_id) else {
                continue;
            };
            if self.meshes.len() <= mesh {
                self.meshes.resize_with(mesh + 1, || None);
            }
            let Some(entry) = self.meshes.get_mut(mesh) else {
                continue;
            };
            if let Some(known) = entry.as_mut().filter(|m| m.key == key) {
                known.seen = self.frame;
                continue;
            }
            if pending.len() >= BUILDS_FRAME {
                continue;
            }
            *entry = Some(MeshBlas {
                key,
                blas: None,
                seen: self.frame,
            });
            if let Some(build) = build_mesh(device, pool, instance.mesh_id) {
                pending.push(Pending { mesh, ..build });
            }
        }
        let frame = self.frame;
        for entry in &mut self.meshes {
            if entry
                .as_ref()
                .is_some_and(|m| frame.wrapping_sub(m.seen) > LINGER)
            {
                *entry = None;
            }
        }
        pending
    }
}

fn build_mesh(device: &wgpu::Device, pool: &GlobalMeshPool, mesh_id: u32) -> Option<Pending> {
    let triangles = pool.finest_triangles(mesh_id)?;
    let size = wgpu::BlasTriangleGeometrySizeDescriptor {
        vertex_format: wgpu::VertexFormat::Float32x3,
        vertex_count: u32::try_from(triangles.positions.len()).ok()?,
        index_format: Some(wgpu::IndexFormat::Uint32),
        index_count: Some(u32::try_from(triangles.indices.len()).ok()?),
        flags: wgpu::AccelerationStructureGeometryFlags::OPAQUE,
    };
    let blas = device.create_blas(
        &wgpu::CreateBlasDescriptor {
            label: Some("gi_mesh_blas"),
            flags: FLAGS,
            update_mode: wgpu::AccelerationStructureUpdateMode::Build,
        },
        wgpu::BlasGeometrySizeDescriptors::Triangles {
            descriptors: vec![size.clone()],
        },
    );
    let input = |label: &str, contents: &[u8]| {
        device.create_buffer_init(&wgpu::util::BufferInitDescriptor {
            label: Some(label),
            contents,
            usage: wgpu::BufferUsages::BLAS_INPUT,
        })
    };
    Some(Pending {
        mesh: mesh_id as usize,
        blas,
        size,
        vertices: input(
            "gi_blas_vertices",
            bytemuck::cast_slice(&triangles.positions),
        ),
        indices: input("gi_blas_indices", bytemuck::cast_slice(&triangles.indices)),
    })
}

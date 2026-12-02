//! Meshing (#313): surface nets over each generated block's tile, in two compute passes. The count
//! pass says what each block's mesh takes of the meshlet pool, a frame later the pool reserves it,
//! and the write pass fills those ranges in place; only the counts reach the CPU.

use bytemuck::{Pod, Zeroable};
#[cfg(test)]
use kooch_render::meshlet::PoolBuffers;
use kooch_render::meshlet::{GpuMeshSizes, MeshDescriptor};

#[cfg(test)]
use super::atlas::BlockAtlas;
use super::{Near, TILE_SAMPLES};

#[cfg(test)]
mod tests;

const NETS_WGSL: &str = concat!(
    include_str!("../shaders/nets.wgsl"),
    include_str!("../shaders/dmc.wgsl"),
    include_str!("../shaders/pack.wgsl")
);
const COUNT_WGSL: &str = include_str!("../shaders/count.wgsl");
const WRITE_WGSL: &str = include_str!("../shaders/write.wgsl");

/// The count and write modules as their pipelines compile them.
pub(crate) fn sources() -> [String; 2] {
    let compose = |source: &str| format!("{}{NETS_WGSL}\n{source}", crate::dmc::wgsl());
    [compose(COUNT_WGSL), compose(WRITE_WGSL)]
}

#[cfg(test)]
/// Words the count pass gives a block: its four counts, its regions' cuts and its surface answers.
pub(super) const COUNT_WORDS: u64 = 39;

/// Workgroup memory the write pass declares, summed by hand from `write.wgsl` + `nets.wgsl`. wgpu
/// does not check a shader against the device's limit, so the terrain does (#1938).
pub(super) const WRITE_SHARED_BYTES: u32 = 30_680;

/// Per inner region, the bricks its meshlets start at: what the count pass packed, so the write
/// pass does not pack again (#1938).
pub type Cuts = [u32; 16];

const _: () = assert!(TILE_SAMPLES == 18, "nets.wgsl hard-codes an 18³ tile");

#[cfg(test)]
/// What a block's mesh takes of the pool, as the count pass found it.
pub(super) fn sizes_of(counts: [u32; 4]) -> GpuMeshSizes {
    GpuMeshSizes {
        vertices: counts[0],
        meshlets: counts[1],
        meshlet_vertices: counts[2],
        triangle_bytes: counts[3],
    }
}

/// Which of a block's meshes (#1999). The interior reads only the block's own samples, so it is
/// meshed once per tile; the seam reads its neighbours and is meshed again when they change.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub enum Part {
    #[default]
    Interior = 0,
    Seam = 1,
}

#[cfg(test)]
/// Meshes a block draws with.
pub const PARTS: usize = 2;

#[cfg(test)]
/// The parts meshed with a freshly generated tile.
pub const ALL_PARTS: [Part; PARTS] = [Part::Interior, Part::Seam];

/// One block for the count pass. Mirrors `CountJob` in `count.wgsl`.
#[repr(C)]
#[derive(Clone, Copy, Debug, Default, Pod, Zeroable)]
pub struct CountJob {
    pub slot: u32,
    pub near: Near,
    part: u32,
    _pad: u32,
}

impl CountJob {
    pub fn new(slot: u32, near: Near, part: Part) -> Self {
        Self {
            slot,
            near,
            part: part as u32,
            _pad: 0,
        }
    }
}

/// One block for the write pass: where its ranges start, what the count pass found, and the
/// neighbours it counted with.
#[repr(C)]
#[derive(Clone, Copy, Debug, Default, Pod, Zeroable)]
pub struct WriteJob {
    slot: u32,
    voxel: f32,
    first_vertex: u32,
    first_meshlet_vertex: u32,
    first_byte: u32,
    first_meshlet: u32,
    vertices: u32,
    meshlets: u32,
    meshlet_vertices: u32,
    bytes: u32,
    near: Near,
    cuts: Cuts,
    part: u32,
}

impl WriteJob {
    pub fn new(
        slot: u32,
        voxel: f32,
        sizes: GpuMeshSizes,
        at: &MeshDescriptor,
        near: Near,
        cuts: Cuts,
        part: Part,
    ) -> Self {
        Self {
            slot,
            voxel,
            first_vertex: at.vertex_offset,
            first_meshlet_vertex: at.meshlet_vertex_offset,
            first_byte: at.meshlet_triangle_offset,
            first_meshlet: at.first_meshlet,
            vertices: sizes.vertices,
            meshlets: sizes.meshlets,
            meshlet_vertices: sizes.meshlet_vertices,
            bytes: sizes.triangle_bytes,
            near,
            cuts,
            part: part as u32,
        }
    }
}

#[cfg(test)]
/// The two pipelines and the buffers a batch counts into.
pub struct MeshPass {
    count: wgpu::ComputePipeline,
    count_layout: wgpu::BindGroupLayout,
    write: wgpu::ComputePipeline,
    write_layout: wgpu::BindGroupLayout,
    counting: wgpu::Buffer,
    pub(super) counts: wgpu::Buffer,
    /// Writes dropped since the last batch's readback took it; one word.
    pub(super) dropped: wgpu::Buffer,
    /// The DMC table, uploaded once.
    table: wgpu::Buffer,
    /// Grown to the largest frame of writes seen.
    jobs: Option<wgpu::Buffer>,
    pub(super) batch: u32,
}

#[cfg(test)]
impl MeshPass {
    /// Room to count `batch` blocks at once.
    pub fn new(device: &wgpu::Device, atlas: &BlockAtlas, batch: u32) -> Self {
        let tiles = atlas.tiles();
        let constants: &[(&str, f64)] = &[
            ("TILES_X", f64::from(tiles.x)),
            ("TILES_Y", f64::from(tiles.y)),
        ];
        let (count, count_layout) = pipeline(device, COUNT_WGSL, "count_main", constants, 1, false);
        let (write, write_layout) = pipeline(device, WRITE_WGSL, "write_main", constants, 4, true);
        let batch = batch.max(1);
        let buffer = |label, size: u64, usage| {
            device.create_buffer(&wgpu::BufferDescriptor {
                label: Some(label),
                size,
                usage,
                mapped_at_creation: false,
            })
        };
        Self {
            count,
            count_layout,
            write,
            write_layout,
            counting: buffer(
                "kooch_terrain::mesh::counting",
                u64::from(batch) * size_of::<CountJob>() as u64,
                wgpu::BufferUsages::STORAGE | wgpu::BufferUsages::COPY_DST,
            ),
            counts: buffer(
                "kooch_terrain::mesh::counts",
                counts_bytes(batch),
                wgpu::BufferUsages::STORAGE | wgpu::BufferUsages::COPY_SRC,
            ),
            dropped: buffer(
                "kooch_terrain::mesh::dropped",
                4,
                wgpu::BufferUsages::STORAGE
                    | wgpu::BufferUsages::COPY_SRC
                    | wgpu::BufferUsages::COPY_DST,
            ),
            table: table(device),
            jobs: None,
            batch,
        }
    }

    /// Counts the blocks of `jobs`, already generated into `atlas` earlier in the same encoder.
    pub fn record(
        &self,
        device: &wgpu::Device,
        queue: &wgpu::Queue,
        encoder: &mut wgpu::CommandEncoder,
        atlas: &BlockAtlas,
        jobs: &[CountJob],
        timestamps: Option<wgpu::ComputePassTimestampWrites<'_>>,
    ) {
        let jobs = &jobs[..jobs.len().min(self.batch as usize)];
        if jobs.is_empty() {
            return;
        }
        queue.write_buffer(&self.counting, 0, bytemuck::cast_slice(jobs));
        let group = device.create_bind_group(&wgpu::BindGroupDescriptor {
            label: Some("kooch_terrain::mesh::count"),
            layout: &self.count_layout,
            entries: &[
                atlas_entry(atlas),
                entry(1, &self.counting),
                entry(2, &self.counts),
                entry(crate::dmc::BINDING, &self.table),
            ],
        });
        let mut pass = encoder.begin_compute_pass(&wgpu::ComputePassDescriptor {
            label: Some("kooch_terrain::mesh::count"),
            timestamp_writes: timestamps,
        });
        pass.set_pipeline(&self.count);
        pass.set_bind_group(0, &group, &[]);
        pass.dispatch_workgroups(jobs.len() as u32, 1, 1);
    }

    /// Writes each job's mesh into the pool's buffers and submits at once, so it reaches the
    /// queue before the next pool sync can move them.
    pub fn write(
        &mut self,
        device: &wgpu::Device,
        queue: &wgpu::Queue,
        atlas: &BlockAtlas,
        pool: &PoolBuffers,
        jobs: &[WriteJob],
        timestamps: Option<wgpu::ComputePassTimestampWrites<'_>>,
    ) {
        if jobs.is_empty() {
            return;
        }
        let bytes = std::mem::size_of_val(jobs) as u64;
        if self.jobs.as_ref().is_none_or(|held| held.size() < bytes) {
            self.jobs = Some(device.create_buffer(&wgpu::BufferDescriptor {
                label: Some("kooch_terrain::mesh::jobs"),
                size: bytes.next_power_of_two(),
                usage: wgpu::BufferUsages::STORAGE | wgpu::BufferUsages::COPY_DST,
                mapped_at_creation: false,
            }));
        }
        let Some(held) = &self.jobs else {
            return;
        };
        queue.write_buffer(held, 0, bytemuck::cast_slice(jobs));
        let group = device.create_bind_group(&wgpu::BindGroupDescriptor {
            label: Some("kooch_terrain::mesh::write"),
            layout: &self.write_layout,
            entries: &[
                atlas_entry(atlas),
                entry(1, held),
                entry(2, &pool.vertices),
                entry(3, &pool.meshlet_vertices),
                entry(4, &pool.meshlet_triangles),
                entry(5, &pool.meshlets),
                wgpu::BindGroupEntry {
                    binding: MATERIALS,
                    resource: wgpu::BindingResource::TextureView(atlas.material_view()),
                },
                entry(DROPPED, &self.dropped),
                entry(crate::dmc::BINDING, &self.table),
            ],
        });
        let mut encoder = device.create_command_encoder(&wgpu::CommandEncoderDescriptor {
            label: Some("kooch_terrain::mesh::write"),
        });
        {
            let mut pass = encoder.begin_compute_pass(&wgpu::ComputePassDescriptor {
                label: Some("kooch_terrain::mesh::write"),
                timestamp_writes: timestamps,
            });
            pass.set_pipeline(&self.write);
            pass.set_bind_group(0, &group, &[]);
            pass.dispatch_workgroups(jobs.len() as u32, 1, 1);
        }
        queue.submit([encoder.finish()]);
    }
}

#[cfg(test)]
/// Where the write pass reads each sample's material (#1951). Mirrors `materials` in `write.wgsl`.
const MATERIALS: u32 = 6;
#[cfg(test)]
/// Mirrors `dropped` in `write.wgsl`.
const DROPPED: u32 = 7;

#[cfg(test)]
/// A pipeline over `nets.wgsl` + `source`: the atlas, one read-only job buffer, then `outputs`
/// read-write buffers, and the material atlas and drop count when it `paints`.
fn pipeline(
    device: &wgpu::Device,
    source: &str,
    entry_point: &str,
    constants: &[(&str, f64)],
    outputs: u32,
    paints: bool,
) -> (wgpu::ComputePipeline, wgpu::BindGroupLayout) {
    let storage = |binding, read_only| wgpu::BindGroupLayoutEntry {
        binding,
        visibility: wgpu::ShaderStages::COMPUTE,
        ty: wgpu::BindingType::Buffer {
            ty: wgpu::BufferBindingType::Storage { read_only },
            has_dynamic_offset: false,
            min_binding_size: None,
        },
        count: None,
    };
    let mut entries = vec![
        wgpu::BindGroupLayoutEntry {
            binding: 0,
            visibility: wgpu::ShaderStages::COMPUTE,
            ty: wgpu::BindingType::Texture {
                sample_type: wgpu::TextureSampleType::Float { filterable: false },
                view_dimension: wgpu::TextureViewDimension::D3,
                multisampled: false,
            },
            count: None,
        },
        storage(1, true),
    ];
    entries.extend((0..outputs).map(|k| storage(2 + k, false)));
    if paints {
        entries.push(wgpu::BindGroupLayoutEntry {
            binding: MATERIALS,
            visibility: wgpu::ShaderStages::COMPUTE,
            ty: wgpu::BindingType::Texture {
                sample_type: wgpu::TextureSampleType::Uint,
                view_dimension: wgpu::TextureViewDimension::D3,
                multisampled: false,
            },
            count: None,
        });
        entries.push(storage(DROPPED, false));
    }
    entries.push(storage(crate::dmc::BINDING, true));
    let layout = device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
        label: Some(entry_point),
        entries: &entries,
    });
    let pipeline_layout = device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
        label: Some(entry_point),
        bind_group_layouts: &[Some(&layout)],
        immediate_size: 0,
    });
    let module = device.create_shader_module(wgpu::ShaderModuleDescriptor {
        label: Some(entry_point),
        source: wgpu::ShaderSource::Wgsl(
            format!("{}{NETS_WGSL}\n{source}", crate::dmc::wgsl()).into(),
        ),
    });
    let pipeline = device.create_compute_pipeline(&wgpu::ComputePipelineDescriptor {
        label: Some(entry_point),
        layout: Some(&pipeline_layout),
        module: &module,
        entry_point: Some(entry_point),
        compilation_options: wgpu::PipelineCompilationOptions {
            constants,
            zero_initialize_workgroup_memory: false,
        },
        cache: None,
    });
    (pipeline, layout)
}

pub(crate) fn table(device: &wgpu::Device) -> wgpu::Buffer {
    use wgpu::util::DeviceExt;
    device.create_buffer_init(&wgpu::util::BufferInitDescriptor {
        label: Some("kooch_terrain::mesh::dmc"),
        contents: bytemuck::cast_slice(&crate::dmc::TABLE),
        usage: wgpu::BufferUsages::STORAGE,
    })
}

#[cfg(test)]
fn atlas_entry(atlas: &BlockAtlas) -> wgpu::BindGroupEntry<'_> {
    wgpu::BindGroupEntry {
        binding: 0,
        resource: wgpu::BindingResource::TextureView(atlas.view()),
    }
}

#[cfg(test)]
fn entry(binding: u32, buffer: &wgpu::Buffer) -> wgpu::BindGroupEntry<'_> {
    wgpu::BindGroupEntry {
        binding,
        resource: buffer.as_entire_binding(),
    }
}

#[cfg(test)]
pub(super) fn counts_bytes(batch: u32) -> u64 {
    u64::from(batch) * COUNT_WORDS * 4
}

//! Meshing (#313): surface nets over each generated block's tile, in two compute passes. The count
//! pass says what each block's mesh takes of the meshlet pool, a frame later the pool reserves it,
//! and the write pass fills those ranges in place; only the counts reach the CPU.

use bytemuck::{Pod, Zeroable};
#[cfg(test)]
use kooch_core::gpu::count::CountedCompute as _;
#[cfg(test)]
use kooch_render::meshlet::GpuMeshSizes;
#[cfg(test)]
use kooch_render::meshlet::PoolBuffers;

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
pub(super) const WRITE_SHARED_BYTES: u32 = 29_680;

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

/// One block for the write pass: what the count pass found, the neighbours it counted with, and
/// where it writes: its first meshlet, whose descriptors hold each meshlet's slot, and its vertex
/// pages (#2114).
#[repr(C)]
#[derive(Clone, Copy, Debug, Pod, Zeroable)]
pub struct WriteJob {
    slot: u32,
    voxel: f32,
    first_meshlet: u32,
    vertices: u32,
    meshlets: u32,
    meshlet_vertices: u32,
    bytes: u32,
    near: Near,
    cuts: Cuts,
    part: u32,
    /// Whether each face gets a tile (#2067).
    detail: u32,
    pages: [u32; PAGES],
}

/// Vertex pages a block may take, 64 vertices each: 4096, past any 16³ block's surface. Mirrors
/// `PAGES` in write.wgsl and common.wgsl.
pub(crate) const PAGES: usize = 64;

#[cfg(test)]
impl WriteJob {
    /// A job writing from meshlet `first[0]` on, its vertex pages running on from `first[1]`.
    pub fn new(
        slot: u32,
        voxel: f32,
        sizes: GpuMeshSizes,
        first: [u32; 2],
        near: Near,
        cuts: Cuts,
        part: Part,
    ) -> Self {
        Self {
            slot,
            voxel,
            first_meshlet: first[0],
            vertices: sizes.vertices,
            meshlets: sizes.meshlets,
            meshlet_vertices: sizes.meshlet_vertices,
            bytes: sizes.triangle_bytes,
            near,
            cuts,
            part: part as u32,
            detail: 0,
            pages: std::array::from_fn(|i| first[1] + i as u32),
        }
    }
}

#[cfg(test)]
/// The two pipelines and the buffers a batch counts into: the meshing tests' harness, bound by the
/// same reflection as the runtime so a binding added to a shader cannot drift from it (#2076).
pub struct MeshPass {
    count: crate::runtime::passes::Pass,
    write: crate::runtime::passes::Pass,
    counting: wgpu::Buffer,
    pub(super) counts: wgpu::Buffer,
    /// Writes dropped since the last batch's readback took it; one word.
    pub(super) dropped: wgpu::Buffer,
    /// The DMC table, uploaded once.
    table: wgpu::Buffer,
    /// `[0, jobs]` per pass: the shaders read their jobs through a slice.
    count_slice: wgpu::Buffer,
    write_slice: wgpu::Buffer,
    /// Bound and never written: these jobs ask for no tiles.
    tiles: wgpu::Buffer,
    /// Grown to the largest frame of writes seen, with a word per job the write reports into.
    jobs: Option<(wgpu::Buffer, wgpu::Buffer)>,
    pub(super) batch: u32,
}

#[cfg(test)]
impl MeshPass {
    /// Room to count `batch` blocks at once.
    pub fn new(device: &wgpu::Device, atlas: &BlockAtlas, batch: u32) -> Result<Self, String> {
        use crate::runtime::passes::compile;
        let tiles = atlas.tiles();
        let constants = [
            ("TILES_X", f64::from(tiles.x)),
            ("TILES_Y", f64::from(tiles.y)),
        ];
        let [count, write] = sources();
        let first = |passes: Vec<crate::runtime::passes::Pass>| {
            passes
                .into_iter()
                .next()
                .ok_or_else(|| "a mesh pass compiled empty".to_owned())
        };
        let count = first(compile(
            device,
            None,
            "terrain_count",
            &count,
            &["count_main"],
            &constants,
        )?)?;
        let write = first(compile(
            device,
            None,
            "terrain_write",
            &write,
            &["write_main"],
            &constants,
        )?)?;
        let batch = batch.max(1);
        let buffer = |label, size: u64, usage| {
            device.create_buffer(&wgpu::BufferDescriptor {
                label: Some(label),
                size,
                usage,
                mapped_at_creation: false,
            })
        };
        let slice = || {
            buffer(
                "kooch_terrain::mesh::slice",
                16,
                wgpu::BufferUsages::STORAGE | wgpu::BufferUsages::COPY_DST,
            )
        };
        Ok(Self {
            count,
            write,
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
            count_slice: slice(),
            write_slice: slice(),
            tiles: slice(),
            jobs: None,
            batch,
        })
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
        let n = jobs.len() as u32;
        queue.write_buffer(&self.count_slice, 0, bytemuck::cast_slice(&[0, n, 0, 0]));
        let group = crate::runtime::passes::group(device, &self.count, |binding| {
            Some(match binding {
                0 => wgpu::BindingResource::TextureView(atlas.view()),
                1 => self.counting.as_entire_binding(),
                2 => self.counts.as_entire_binding(),
                crate::dmc::BINDING => self.table.as_entire_binding(),
                10 => self.count_slice.as_entire_binding(),
                _ => return None,
            })
        });
        let Ok(group) = group else {
            return;
        };
        let mut pass = encoder.begin_compute_pass(&wgpu::ComputePassDescriptor {
            label: Some("kooch_terrain::mesh::count"),
            timestamp_writes: timestamps,
        });
        pass.set_pipeline(&self.count.pipeline);
        pass.set_bind_group(0, &group, &[]);
        pass.dispatch_counted(n, 1, 1);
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
        if self
            .jobs
            .as_ref()
            .is_none_or(|(held, _)| held.size() < bytes)
        {
            let size = bytes.next_power_of_two();
            let make = |label, size| {
                device.create_buffer(&wgpu::BufferDescriptor {
                    label: Some(label),
                    size,
                    usage: wgpu::BufferUsages::STORAGE | wgpu::BufferUsages::COPY_DST,
                    mapped_at_creation: false,
                })
            };
            let room = size / size_of::<WriteJob>() as u64 + 1;
            self.jobs = Some((
                make("kooch_terrain::mesh::jobs", size),
                make("kooch_terrain::mesh::written", room * 16),
            ));
        }
        let Some((held, written)) = &self.jobs else {
            return;
        };
        queue.write_buffer(held, 0, bytemuck::cast_slice(jobs));
        let n = jobs.len() as u32;
        queue.write_buffer(&self.write_slice, 0, bytemuck::cast_slice(&[0, n, 0, 0]));
        let group = crate::runtime::passes::group(device, &self.write, |binding| {
            Some(match binding {
                0 => wgpu::BindingResource::TextureView(atlas.view()),
                1 => held.as_entire_binding(),
                2 => pool.vertices.as_entire_binding(),
                3 => pool.meshlet_vertices.as_entire_binding(),
                4 => pool.meshlet_triangles.as_entire_binding(),
                5 => pool.meshlets.as_entire_binding(),
                6 => self.tiles.as_entire_binding(),
                7 => self.dropped.as_entire_binding(),
                crate::dmc::BINDING => self.table.as_entire_binding(),
                10 => self.write_slice.as_entire_binding(),
                11 => written.as_entire_binding(),
                _ => return None,
            })
        });
        let Ok(group) = group else {
            return;
        };
        let mut encoder = device.create_command_encoder(&wgpu::CommandEncoderDescriptor {
            label: Some("kooch_terrain::mesh::write"),
        });
        {
            let mut pass = encoder.begin_compute_pass(&wgpu::ComputePassDescriptor {
                label: Some("kooch_terrain::mesh::write"),
                timestamp_writes: timestamps,
            });
            pass.set_pipeline(&self.write.pipeline);
            pass.set_bind_group(0, &group, &[]);
            pass.dispatch_counted(n, 1, 1);
        }
        queue.submit([encoder.finish()]);
    }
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
pub(super) fn counts_bytes(batch: u32) -> u64 {
    u64::from(batch) * COUNT_WORDS * 4
}

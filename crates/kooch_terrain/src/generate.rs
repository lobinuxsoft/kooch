//! Generation (#313 step 3): the blocks the pool just took are evaluated in compute by the
//! planet's generator and written into their atlas tiles.
//!
//! The generator is WGSL defining `fn planet(input: PlanetInput) -> f32`, the signed distance in
//! metres, and optionally `fn planet_material(input: PlanetInput) -> array<f32, 32>`, each layer's
//! weight at the sample (#1951); a `terrain` graph writes both (#1178). Blocks wait in a [`Backlog`] and a frame takes a
//! bounded batch, so a jump between planets spreads its cost over frames instead of one hitch.

use kooch_core::gpu::count::CountedCompute as _;
#[cfg(test)]
use std::collections::VecDeque;

use bytemuck::{Pod, Zeroable};

use super::atlas::BlockAtlas;
use super::lod::voxel_size;
use super::{BLOCK_SAMPLES, TILE_SAMPLES};
use super::{BlockKey, Shape};
#[cfg(test)]
use super::{BlockPool, Planets, Residency};
use kooch_world::voxel::POOL_TEXTURE_FORMAT;

#[cfg(test)]
mod tests;

/// What a generator reads per sample. `altitude` is exact at any radius; `position` is f32 from
/// the planet's centre, so detail finer than `radius · 1e-7` is lost in it. `slope` is only set
/// for `planet_material`: it comes from the distance, so `planet` reads 0.
pub const PLANET_INPUT_WGSL: &str = r#"
struct PlanetInput {
    position: vec3<f32>,
    altitude: f32,
    direction: vec3<f32>,
    radius: f32,
    planet: u32,
    slope: f32,
}
"#;

/// The generator a planet without one gets: its base sphere, which is what an unwired `planet`
/// graph writes too.
pub const BARE_SPHERE: &str = "fn planet(input: PlanetInput) -> f32 { return input.altitude; }";

/// Layers a terrain can hold: ids are 5 bits.
pub const LAYERS: usize = 32;

/// What a generator without `fn planet_material` paints: layer 0 everywhere.
fn bare_material() -> String {
    let zeros = ", 0.0".repeat(LAYERS - 1);
    format!(
        "fn planet_material(input: PlanetInput) -> array<f32, {LAYERS}> {{ \
         return array<f32, {LAYERS}>(1.0{zeros}); }}"
    )
}

const INT64_WGSL: &str = include_str!("../shaders/int64.wgsl");
const GENERATE_WGSL: &str = include_str!("../shaders/generate.wgsl");

/// Whether `generator` compiles into the passes that generate and paint with it, and if not, why.
pub fn validate_generator(generator: &str) -> Result<(), String> {
    validate(&crate::paint::source(generator, glam::UVec3::new(32, 1, 1)))
}

/// The generate shader for `generator`, over an atlas of `tiles`, with every function `paint.wgsl`
/// asks a generator for.
pub(crate) fn compose(generator: &str, tiles: glam::UVec3) -> String {
    let mut material = if generator.contains("fn planet_material(") {
        String::new()
    } else {
        bare_material()
    };
    if !generator.contains("fn stamp_volume(") {
        material.push('\n');
        material.push_str(crate::volume::NO_VOLUMES);
    }
    format!(
        "const TILES_X: u32 = {}u;\nconst TILES_Y: u32 = {}u;\nconst TILE_DIM: u32 = {TILE_SAMPLES}u;\n\
         const LAYERS: u32 = {LAYERS}u;\n\
         {PLANET_INPUT_WGSL}{generator}\n{material}\n{INT64_WGSL}\n{GENERATE_WGSL}",
        tiles.x, tiles.y
    )
}

fn validate(source: &str) -> Result<(), String> {
    let module = naga::front::wgsl::parse_str(source).map_err(|e| e.emit_to_string(source))?;
    naga::valid::Validator::new(
        naga::valid::ValidationFlags::all(),
        naga::valid::Capabilities::all(),
    )
    .validate(&module)
    .map_err(|e| e.emit_to_string(source))?;
    Ok(())
}

/// One block to generate. Mirrors `Job` in `planet_generate.wgsl`.
#[repr(C)]
#[derive(Clone, Copy, Pod, Zeroable, Debug, PartialEq)]
pub struct Job {
    /// The tile's first sample on the planet's grid, in voxels of its level: neighbours derive a
    /// shared sample's position from the same integers, so they agree on it bit for bit (#1933).
    pub index: [i32; 3],
    pub voxel: f32,
    pub radius: f32,
    pub slot: u32,
    pub planet: u32,
    /// 1 for a plane, whose altitude is `y`: see [`crate::lod::Base`].
    pub plane: u32,
    /// `(radius / unit)²`: low and high words, then what they leave.
    pub square: [u32; 2],
    pub square_rest: f32,
    /// The voxel [`UNIT_LEVELS`] levels below, or the finest: what altitudes are measured in.
    pub unit: f32,
    /// The finest level's voxel, which the paint passes measure slope over at every level.
    pub fine: f32,
    /// Its terrain's range of the stamp buffer (#1954); see [`crate::StampBuffer::range`].
    pub stamps: [u32; 2],
    /// The block's level: a sample's index times `2^level` is its finest voxel, which stamps are
    /// placed in.
    pub level: u32,
}

impl Job {
    /// `key`'s block in `slot`.
    /// The tile starts one voxel before the block's corner.
    pub fn new(key: BlockKey, slot: u32, shape: &Shape) -> Self {
        let voxel = voxel_size(shape, key.level);
        let index = key.cell * BLOCK_SAMPLES as i32 - 1;
        let unit = voxel_size(shape, key.level - key.level.min(UNIT_LEVELS));
        let (square, square_rest) = square_of(shape.radius / unit);
        Self {
            index: index.to_array(),
            voxel: voxel as f32,
            radius: shape.radius as f32,
            slot,
            planet: key.planet,
            plane: u32::from(shape.base == crate::lod::Base::Plane),
            square,
            square_rest,
            unit: unit as f32,
            fine: shape.voxel as f32,
            stamps: [0, 0],
            level: u32::from(key.level),
        }
    }
}

/// Levels below a tile's own whose grid its points are measured on: enough for the finest one's
/// precision near the ground, few enough that a whole planet's index fits an `i32`. Mirrors `UNIT_LEVELS`
/// in `generate.wgsl` and `block.wgsl`.
const UNIT_LEVELS: u8 = 12;

/// `length²` as an integer, low and high words, and what it leaves.
pub(crate) fn square_of(length: f64) -> ([u32; 2], f32) {
    let square = length * length;
    let whole = square.floor();
    let bits = whole.min(u64::MAX as f64) as u64;
    ([bits as u32, (bits >> 32) as u32], (square - whole) as f32)
}

/// Slots waiting for their block, each once; a batch takes the nearest visible first.
#[cfg(test)]
#[derive(Default)]
pub struct Backlog {
    queue: VecDeque<u32>,
    queued: Vec<bool>,
    ranked: Vec<(f64, u32)>,
}

#[cfg(test)]
impl Backlog {
    /// Queues what the pool just allocated.
    pub fn push(&mut self, residency: &Residency) {
        for &slot in &residency.added {
            let i = slot as usize;
            if self.queued.len() <= i {
                self.queued.resize(i + 1, false);
            }
            if !self.queued[i] {
                self.queued[i] = true;
                self.queue.push_back(slot);
            }
        }
    }

    pub fn len(&self) -> usize {
        self.queue.len()
    }

    /// Queues one slot again, as for a block whose mesh did not fit its batch.
    pub fn retry(&mut self, slot: u32) {
        self.push(&Residency {
            added: vec![slot],
            ..Residency::default()
        });
    }

    /// Whether `slot` waits in the queue.
    pub fn holds(&self, slot: u32) -> bool {
        self.queued.get(slot as usize).copied().unwrap_or(false)
    }

    /// Every slot waiting.
    pub fn slots(&self) -> impl Iterator<Item = u32> + '_ {
        self.queue.iter().copied()
    }

    /// The oldest slot, out of the queue.
    pub fn pop(&mut self) -> Option<u32> {
        let slot = self.queue.pop_front()?;
        if let Some(flag) = self.queued.get_mut(slot as usize) {
            *flag = false;
        }
        Some(slot)
    }

    /// Up to `max` jobs, the most urgent first (`sight::urgency`), built from what each slot holds
    /// now: a slot freed since it was queued is dropped, one reused is generated for its new block.
    pub fn take(&mut self, pool: &BlockPool, planets: &Planets, max: usize, out: &mut Vec<Job>) {
        out.clear();
        self.ranked.clear();
        let queued = &mut self.queued;
        self.ranked.extend(
            self.queue
                .drain(..)
                .filter_map(|slot| match pool.key(slot) {
                    Some(key) => Some((crate::sight::urgency(planets, key), slot)),
                    None => {
                        // Freed since it was queued: nothing to generate, and free to queue again.
                        if let Some(flag) = queued.get_mut(slot as usize) {
                            *flag = false;
                        }
                        None
                    }
                }),
        );
        // Ranked again every batch: the camera moves while the backlog waits.
        let cut = max.min(self.ranked.len());
        if cut < self.ranked.len() {
            self.ranked
                .select_nth_unstable_by(cut, |a, b| a.0.total_cmp(&b.0));
        }
        self.ranked[..cut].sort_unstable_by(|a, b| a.0.total_cmp(&b.0));
        self.queue
            .extend(self.ranked[cut..].iter().map(|&(_, slot)| slot));
        for i in 0..cut {
            let slot = self.ranked[i].1;
            if let Some(flag) = self.queued.get_mut(slot as usize) {
                *flag = false;
            }
            let Some(key) = pool.key(slot) else {
                continue;
            };
            let Some(shape) = planets.shape.get(key.planet as usize) else {
                continue;
            };
            out.push(Job::new(key, slot, shape));
        }
    }
}

/// The pipeline that fills tiles with one generator's distance, and room for a batch of jobs.
pub struct GeneratePass {
    pipeline: wgpu::ComputePipeline,
    layout: wgpu::BindGroupLayout,
    jobs: wgpu::Buffer,
    /// `[0, jobs]` for a CPU batch: the shader reads its jobs through a slice (#2076).
    slice: wgpu::Buffer,
    batch: u32,
}

impl GeneratePass {
    /// `generator` defines `fn planet(input: PlanetInput) -> f32`; `batch` is the most blocks one
    /// [`record`](Self::record) generates. `tiles` is the atlas's layout. A generator that does not
    /// compile is an error here, never a wgpu validation panic.
    pub fn new(
        device: &wgpu::Device,
        cache: Option<&wgpu::PipelineCache>,
        generator: &str,
        tiles: glam::UVec3,
        batch: u32,
    ) -> Result<Self, String> {
        let source = compose(generator, tiles);
        validate(&source)?;
        let jobs_entry = wgpu::BindGroupLayoutEntry {
            binding: 0,
            visibility: wgpu::ShaderStages::COMPUTE,
            ty: wgpu::BindingType::Buffer {
                ty: wgpu::BufferBindingType::Storage { read_only: true },
                has_dynamic_offset: false,
                min_binding_size: None,
            },
            count: None,
        };
        let stamps_entry = wgpu::BindGroupLayoutEntry {
            binding: 4,
            ..jobs_entry
        };
        let fields_entry = wgpu::BindGroupLayoutEntry {
            binding: 5,
            ..jobs_entry
        };
        let slice_entry = wgpu::BindGroupLayoutEntry {
            binding: 6,
            ..jobs_entry
        };
        let atlas_entry = wgpu::BindGroupLayoutEntry {
            binding: 1,
            visibility: wgpu::ShaderStages::COMPUTE,
            ty: wgpu::BindingType::StorageTexture {
                access: wgpu::StorageTextureAccess::WriteOnly,
                format: POOL_TEXTURE_FORMAT,
                view_dimension: wgpu::TextureViewDimension::D3,
            },
            count: None,
        };
        let layout = device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
            label: Some("kooch_terrain::generate"),
            entries: &[
                jobs_entry,
                atlas_entry,
                stamps_entry,
                fields_entry,
                slice_entry,
            ],
        });
        let module = device.create_shader_module(wgpu::ShaderModuleDescriptor {
            label: Some("kooch_terrain::generate"),
            source: wgpu::ShaderSource::Wgsl(source.into()),
        });
        let pipeline = compute(device, cache, &module, &layout, "generate_main");
        let batch = batch.max(1);
        let jobs = device.create_buffer(&wgpu::BufferDescriptor {
            label: Some("kooch_terrain::generate::jobs"),
            size: u64::from(batch) * size_of::<Job>() as u64,
            usage: wgpu::BufferUsages::STORAGE | wgpu::BufferUsages::COPY_DST,
            mapped_at_creation: false,
        });
        let slice = device.create_buffer(&wgpu::BufferDescriptor {
            label: Some("kooch_terrain::generate::slice"),
            size: 16,
            usage: wgpu::BufferUsages::STORAGE | wgpu::BufferUsages::COPY_DST,
            mapped_at_creation: false,
        });
        Ok(Self {
            pipeline,
            layout,
            jobs,
            slice,
            batch,
        })
    }

    pub(crate) fn pipeline(&self) -> &wgpu::ComputePipeline {
        &self.pipeline
    }

    /// A bind group over `jobs`, of which `slice` names the ones a dispatch runs.
    pub(crate) fn group(
        &self,
        device: &wgpu::Device,
        jobs: wgpu::BindingResource<'_>,
        slice: wgpu::BindingResource<'_>,
        atlas: &BlockAtlas,
        stamps: &crate::StampBuffer,
    ) -> wgpu::BindGroup {
        let entry = |binding, resource| wgpu::BindGroupEntry { binding, resource };
        device.create_bind_group(&wgpu::BindGroupDescriptor {
            label: Some("kooch_terrain::generate"),
            layout: &self.layout,
            entries: &[
                entry(0, jobs),
                entry(1, wgpu::BindingResource::TextureView(atlas.view())),
                entry(4, stamps.buffer().as_entire_binding()),
                entry(5, stamps.fields().as_entire_binding()),
                entry(6, slice),
            ],
        })
    }

    /// The most jobs one record takes.
    pub fn batch(&self) -> u32 {
        self.batch
    }

    /// [`record`](Self::record) in an encoder of its own, submitted: for a caller with no frame to
    /// put it in.
    pub fn submit(
        &self,
        device: &wgpu::Device,
        queue: &wgpu::Queue,
        atlas: &BlockAtlas,
        jobs: &[Job],
        stamps: &crate::StampBuffer,
    ) {
        if jobs.is_empty() {
            return;
        }
        let mut encoder = device.create_command_encoder(&wgpu::CommandEncoderDescriptor {
            label: Some("kooch_terrain::generate"),
        });
        self.record(device, queue, &mut encoder, atlas, jobs, stamps, None);
        queue.submit([encoder.finish()]);
    }

    /// Generates `jobs` into `atlas`, each with its range of `stamps` (a [`crate::StampBuffer`]);
    /// anything past [`batch`](Self::batch) is left out. `timestamps` times the pass when the
    /// device can.
    #[allow(clippy::too_many_arguments)]
    pub fn record(
        &self,
        device: &wgpu::Device,
        queue: &wgpu::Queue,
        encoder: &mut wgpu::CommandEncoder,
        atlas: &BlockAtlas,
        jobs: &[Job],
        stamps: &crate::StampBuffer,
        timestamps: Option<wgpu::ComputePassTimestampWrites<'_>>,
    ) {
        let jobs = &jobs[..jobs.len().min(self.batch as usize)];
        if jobs.is_empty() {
            return;
        }
        queue.write_buffer(&self.jobs, 0, bytemuck::cast_slice(jobs));
        let n = jobs.len() as u32;
        queue.write_buffer(&self.slice, 0, bytemuck::cast_slice(&[0, n, 0, 0]));
        let group = self.group(
            device,
            self.jobs.as_entire_binding(),
            self.slice.as_entire_binding(),
            atlas,
            stamps,
        );
        let mut pass = encoder.begin_compute_pass(&wgpu::ComputePassDescriptor {
            label: Some("kooch_terrain::generate"),
            timestamp_writes: timestamps,
        });
        pass.set_pipeline(&self.pipeline);
        pass.set_bind_group(0, &group, &[]);
        pass.dispatch_counted(jobs.len() as u32, 1, 1);
    }
}

fn compute(
    device: &wgpu::Device,
    cache: Option<&wgpu::PipelineCache>,
    module: &wgpu::ShaderModule,
    layout: &wgpu::BindGroupLayout,
    entry: &str,
) -> wgpu::ComputePipeline {
    let pipeline_layout = device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
        label: Some("kooch_terrain::generate"),
        bind_group_layouts: &[Some(layout)],
        immediate_size: 0,
    });
    device.create_compute_pipeline(&wgpu::ComputePipelineDescriptor {
        label: Some("kooch_terrain::generate"),
        layout: Some(&pipeline_layout),
        module,
        entry_point: Some(entry),
        compilation_options: wgpu::PipelineCompilationOptions {
            constants: &[],
            zero_initialize_workgroup_memory: false,
        },
        cache,
    })
}

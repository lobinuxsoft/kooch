//! The probe tables' passes: which cells the frame needs, a slot for each, and the debug paint.

use glam::{DVec3, Mat4, Vec3};
use kooch_core::gpu::count::CountedCompute as _;
use kooch_lighting::BodySpace;

use super::bodies::SLOTS;
use super::pool::{probes_of, scale_of};
use super::{CASCADES, SplitPool};
use crate::gi::GiSettings;

const SOURCE: &str = concat!(
    include_str!("../../../shaders/gi_split.wgsl"),
    include_str!("../../../shaders/gi_split_table.wgsl"),
    include_str!("../../../shaders/gi_split_paint.wgsl"),
);
const GROUP: u32 = 64;
/// Pixels a side an 8×8 group of tiles covers, `SPLIT_TILE` × 8.
const TILES: u32 = 32;
/// Frames a probe outlives its last tile: a thin edge the tiles step over keeps its probe.
const LIFETIME: u32 = 8;
/// The distance over which a level hands over to the next, as a ratio.
const BLEND: f32 = 1.1;

/// One body's space, as `SplitBody` in `gi_split.wgsl`.
#[repr(C)]
#[derive(Clone, Copy, bytemuck::Pod, bytemuck::Zeroable)]
pub(super) struct SplitBody {
    pub(super) centre: [f32; 4],
    pub(super) turn: [f32; 4],
    pub(super) eye: [f32; 4],
}

impl SplitBody {
    /// The world's own space, which is also an empty index's: its zero reach holds no point.
    pub(super) fn world(eye: Vec3) -> Self {
        Self {
            centre: [0.0; 4],
            turn: [0.0, 0.0, 0.0, 1.0],
            eye: eye.extend(0.0).to_array(),
        }
    }
}

/// Mirrors `SplitFrame` in `gi_split.wgsl`, field for field.
#[repr(C)]
#[derive(Clone, Copy, bytemuck::Pod, bytemuck::Zeroable)]
pub(super) struct SplitFrame {
    world_from_clip: [[f32; 4]; 4],
    eye: [f32; 4],
    size: [u32; 4],
    clock: [u32; 4],
    tune: [f32; 4],
    paint: [f32; 4],
    mode: [u32; 4],
    cascades: [[u32; 4]; CASCADES],
    bodies: [SplitBody; SLOTS],
}

/// Which probe view paints over the frame.
#[derive(Copy, Clone, Debug, PartialEq, Eq)]
pub enum SplitPaint {
    /// Each pixel's probe, by level and slot.
    Probes = 1,
    /// How long each pixel's probe has lived.
    Age = 2,
}

/// What one camera's frame hands the tables.
pub struct SplitView<'a> {
    /// The visibility buffer's depth, reversed-Z.
    pub depth: &'a wgpu::TextureView,
    /// The frame's final colour, which the debug view paints over.
    pub color: &'a wgpu::TextureView,
    pub render_size: (u32, u32),
    /// The colour target's size, which is the output's and not the depth's.
    pub size: (u32, u32),
    /// The matrix the depth was rasterised with, jitter included.
    pub clip_from_world: Mat4,
    pub eye: Vec3,
    /// The scene epoch and the floating origin.
    pub world: (u32, DVec3),
    /// The bodies whose spaces hold probes, nearest ground first.
    pub bodies: &'a [BodySpace],
    pub paint: SplitPaint,
}

/// The pipelines, shared by every camera's pool.
pub struct SplitPass {
    layout: wgpu::BindGroupLayout,
    reset: wgpu::ComputePipeline,
    clear: wgpu::ComputePipeline,
    insert: wgpu::ComputePipeline,
    keep: wgpu::ComputePipeline,
    assign: [wgpu::ComputePipeline; CASCADES],
    /// From the second cascade: the finest is filled by the tiles.
    fill: [wgpu::ComputePipeline; CASCADES - 1],
    free: wgpu::ComputePipeline,
    touch: wgpu::ComputePipeline,
    paint: wgpu::ComputePipeline,
}

fn layout(device: &wgpu::Device) -> wgpu::BindGroupLayout {
    let entry = |binding, ty| wgpu::BindGroupLayoutEntry {
        binding,
        visibility: wgpu::ShaderStages::COMPUTE,
        ty,
        count: None,
    };
    let buffer = |ty| wgpu::BindingType::Buffer {
        ty,
        has_dynamic_offset: false,
        min_binding_size: None,
    };
    let mut entries = vec![entry(0, buffer(wgpu::BufferBindingType::Uniform))];
    let words = wgpu::BufferBindingType::Storage { read_only: false };
    entries.extend((1..=8).map(|i| entry(i, buffer(words))));
    entries.push(entry(
        9,
        wgpu::BindingType::Texture {
            sample_type: wgpu::TextureSampleType::Depth,
            view_dimension: wgpu::TextureViewDimension::D2,
            multisampled: false,
        },
    ));
    entries.push(entry(
        10,
        wgpu::BindingType::StorageTexture {
            access: wgpu::StorageTextureAccess::WriteOnly,
            format: wgpu::TextureFormat::Rgba8Unorm,
            view_dimension: wgpu::TextureViewDimension::D2,
        },
    ));
    device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
        label: Some("gi_split"),
        entries: &entries,
    })
}

fn bind(
    device: &wgpu::Device,
    layout: &wgpu::BindGroupLayout,
    pool: &SplitPool,
    view: &SplitView<'_>,
) -> wgpu::BindGroup {
    let texture = |binding, view| wgpu::BindGroupEntry {
        binding,
        resource: wgpu::BindingResource::TextureView(view),
    };
    let mut entries = vec![wgpu::BindGroupEntry {
        binding: 0,
        resource: pool.uniform.as_entire_binding(),
    }];
    entries.extend(
        (1..)
            .zip(&pool.buffers)
            .map(|(binding, buffer)| wgpu::BindGroupEntry {
                binding,
                resource: buffer.as_entire_binding(),
            }),
    );
    entries.extend([texture(9, view.depth), texture(10, view.color)]);
    device.create_bind_group(&wgpu::BindGroupDescriptor {
        label: Some("gi_split"),
        layout,
        entries: &entries,
    })
}

impl SplitPass {
    pub fn new(device: &wgpu::Device) -> Self {
        let module = device.create_shader_module(wgpu::ShaderModuleDescriptor {
            label: Some("gi_split"),
            source: wgpu::ShaderSource::Wgsl(SOURCE.into()),
        });
        let layout = layout(device);
        let pipeline_layout = device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
            label: Some("gi_split"),
            bind_group_layouts: &[Some(&layout)],
            immediate_size: 0,
        });
        let pipeline = |entry: &str, cascade: usize| {
            device.create_compute_pipeline(&wgpu::ComputePipelineDescriptor {
                label: Some(entry),
                layout: Some(&pipeline_layout),
                module: &module,
                entry_point: Some(entry),
                compilation_options: wgpu::PipelineCompilationOptions {
                    constants: &[("CASCADE", cascade as f64)],
                    ..Default::default()
                },
                cache: None,
            })
        };
        Self {
            reset: pipeline("split_reset", 0),
            clear: pipeline("split_clear", 0),
            insert: pipeline("split_insert", 0),
            keep: pipeline("split_keep", 0),
            assign: std::array::from_fn(|n| pipeline("split_assign", n)),
            fill: std::array::from_fn(|n| pipeline("split_fill", n + 1)),
            free: pipeline("split_free", 0),
            touch: pipeline("split_touch", 0),
            paint: pipeline("split_paint", 0),
            layout,
        }
    }

    /// One frame of the tables, after the raster that fills the depth. Builds the pool into `slot`
    /// on first use, and rebuilds it when its size setting changes.
    pub fn record_update(
        &self,
        device: &wgpu::Device,
        queue: &wgpu::Queue,
        encoder: &mut wgpu::CommandEncoder,
        slot: &mut Option<SplitPool>,
        view: &SplitView<'_>,
        settings: &GiSettings,
    ) {
        let probes = probes_of(settings);
        if slot.as_ref().is_some_and(|p| p.probes != probes) {
            *slot = None;
        }
        let pool = slot.get_or_insert_with(|| SplitPool::new(device, probes));
        let reset = pool.advance(view.world, settings);
        let (spacing, reach) = scale_of(settings);
        let (width, height) = (view.render_size.0.max(1), view.render_size.1.max(1));
        let frame = SplitFrame {
            world_from_clip: view.clip_from_world.inverse().to_cols_array_2d(),
            eye: view.eye.extend(0.0).to_array(),
            size: [width, height, pool.entries, pool.slots],
            bodies: pool.bodies.fit(view.bodies, view.eye, pool.tick),
            clock: [pool.tick, pool.tick & 1, LIFETIME, pool.bodies.world()],
            tune: [spacing, reach, BLEND.log2(), pool.bias],
            paint: [
                view.size.0 as f32 / width as f32,
                view.size.1 as f32 / height as f32,
                view.size.0 as f32,
                view.size.1 as f32,
            ],
            mode: [view.paint as u32, 0, 0, 0],
            cascades: pool
                .spans
                .map(|s| [s.slots, s.entries, s.table_at, s.slots_at]),
        };
        queue.write_buffer(&pool.uniform, 0, bytemuck::bytes_of(&frame));
        // Every frame: the depth and colour views are replaced on a resize.
        let bound = bind(device, &self.layout, pool, view);
        {
            let mut pass = encoder.begin_compute_pass(&wgpu::ComputePassDescriptor {
                label: Some("gi: probes"),
                timestamp_writes: None,
            });
            pass.set_bind_group(0, &bound, &[]);
            let mut run = |pipeline: &wgpu::ComputePipeline, x: u32, y: u32| {
                pass.set_pipeline(pipeline);
                pass.dispatch_counted(x, y, 1);
            };
            if reset {
                let words = (pool.entries * 2).max(pool.slots);
                run(&self.reset, words.div_ceil(GROUP), 1);
            }
            let tiles = (width.div_ceil(TILES), height.div_ceil(TILES));
            run(&self.clear, pool.entries.div_ceil(GROUP), 1);
            run(&self.insert, tiles.0, tiles.1);
            run(&self.keep, pool.spans[0].slots.div_ceil(GROUP), 1);
            for (n, assign) in self.assign.iter().enumerate() {
                // A coarser cascade holds the cells of the finer one's probes, so after its slots.
                if n > 0 {
                    let finer = pool.spans[n - 1].slots;
                    run(&self.fill[n - 1], finer.div_ceil(GROUP), 1);
                }
                run(assign, pool.spans[n].entries.div_ceil(GROUP), 1);
            }
            run(&self.free, pool.slots.div_ceil(GROUP), 1);
            run(&self.touch, tiles.0, tiles.1);
        }
        pool.bound = Some(bound);
        pool.copy_counts(encoder);
    }

    /// The debug view over the frame's final colour, after the shading and any upscaler cut.
    pub fn record_paint(
        &self,
        encoder: &mut wgpu::CommandEncoder,
        pool: &SplitPool,
        render_size: (u32, u32),
    ) {
        let Some(bound) = pool.bound.as_ref() else {
            return;
        };
        let mut pass = encoder.begin_compute_pass(&wgpu::ComputePassDescriptor {
            label: Some("gi: probe paint"),
            timestamp_writes: None,
        });
        pass.set_bind_group(0, bound, &[]);
        pass.set_pipeline(&self.paint);
        pass.dispatch_counted(render_size.0.div_ceil(8), render_size.1.div_ceil(8), 1);
    }
}

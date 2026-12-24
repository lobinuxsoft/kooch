//! The split cascades' passes: which cells the frame needs, a slot for each, their rays, what the
//! bins keep of them, the merge the shading reads, and the debug paint.

use glam::{DVec3, Mat4, Vec3};
use kooch_core::gpu::count::CountedCompute as _;
use kooch_core::gpu::{GpuQuery, GpuScopes};
use kooch_lighting::BodySpace;

use super::bindings::{RayFrame, SplitFrame, Turns, bind, layout};
use super::module::modules;
use super::normals::{Normals, SplitGeometry};
use super::pool::{ARGS, GROUP, Screen, scale_of, size_of_pool};
use super::{CASCADES, EXTRA_MOST, SplitPool};
use crate::gi::GiSettings;
use crate::gi::scene::{Blank, RayScene, ambient_sky, sky_up};

/// Frames a probe outlives its last tile: a tile looks at one of its pixels a frame, and a sliver
/// it steps over must not lose its light.
const LIFETIME: u32 = 8;
/// The distance over which a level hands over to the next, as a ratio.
const BLEND: f32 = 1.1;
/// Where the finest cascade's interval ends, in spacings; each coarser one is four times longer.
const INTERVAL: f32 = 4.0;
/// Rays a bin's mean never decays under.
const LEAST_WEIGHT: f32 = 2.0;

/// Which probe view paints over the frame.
#[derive(Copy, Clone, Debug, PartialEq, Eq)]
pub enum SplitPaint {
    /// Each pixel's probe, by level and slot.
    Probes = 1,
    /// How long each pixel's probe has lived.
    Age = 2,
    /// The light the probes give a white surface.
    Light = 3,
    /// The probes' cells, every cascade's.
    Cells = 4,
}

/// What one camera's frame hands the probes.
pub struct SplitView<'a> {
    /// The visibility buffer's depth, reversed-Z.
    pub depth: &'a wgpu::TextureView,
    pub geometry: SplitGeometry<'a>,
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
    pub paint: Option<SplitPaint>,
    /// What a missed ray sees.
    pub ambient: kooch_lighting::AmbientLight,
    /// The atmosphere's sky radiance, over the ambient's, when one drew last frame.
    pub sky: Option<&'a wgpu::Buffer>,
    /// The casting sun: where its light travels, and its colour times its intensity.
    pub sun: Option<(Vec3, Vec3)>,
    /// The point and spot lights.
    pub lamps: &'a [kooch_lighting::GpuLight],
    pub exposure: f32,
    pub scene: RayScene<'a>,
}

/// Pixels each way of a ray's tile and of a gathered point.
fn strides_of(settings: &GiSettings) -> [u32; 2] {
    [
        settings.probe_tile.clamp(1, 16),
        settings.probe_grid.clamp(1, 8),
    ]
}

/// The pipelines, shared by every camera's pool.
pub struct SplitPass {
    /// Built from the hardware rays' module; its views must hand it a TLAS.
    hardware: bool,
    layout: wgpu::BindGroupLayout,
    turns: Turns,
    normals: Normals,
    reset: wgpu::ComputePipeline,
    clear: wgpu::ComputePipeline,
    insert: wgpu::ComputePipeline,
    insert_hits: wgpu::ComputePipeline,
    keep: wgpu::ComputePipeline,
    assign: [wgpu::ComputePipeline; CASCADES],
    /// From the second cascade: the finest is filled by the tiles.
    fill: [wgpu::ComputePipeline; CASCADES - 1],
    args: wgpu::ComputePipeline,
    free: wgpu::ComputePipeline,
    count: wgpu::ComputePipeline,
    /// From the second cascade: each adds up, then splits, the rays of the finer one.
    count_up: [wgpu::ComputePipeline; CASCADES - 1],
    offset: [wgpu::ComputePipeline; CASCADES - 1],
    /// From the second cascade: whichever is the last one running.
    offset_top: [wgpu::ComputePipeline; CASCADES - 1],
    trace_hits: wgpu::ComputePipeline,
    trace: wgpu::ComputePipeline,
    accumulate: wgpu::ComputePipeline,
    quality: wgpu::ComputePipeline,
    /// From the second cascade: the finest merges into its maps.
    merge: [wgpu::ComputePipeline; CASCADES - 1],
    map: wgpu::ComputePipeline,
    points: wgpu::ComputePipeline,
    resolve: wgpu::ComputePipeline,
    paint: wgpu::ComputePipeline,
    blank: Blank,
}

impl SplitPass {
    pub fn new(device: &wgpu::Device, hardware: bool) -> Self {
        let [tables, readers] = modules(device, hardware);
        let layout = layout(device, hardware);
        let turns = Turns::new(device);
        let over = |second: Option<&wgpu::BindGroupLayout>| {
            let groups = [Some(&layout), second];
            device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
                label: Some("gi_split"),
                bind_group_layouts: &groups[..1 + usize::from(second.is_some())],
                immediate_size: 0,
            })
        };
        let alone = over(None);
        let [args, store, sample, resolve] =
            [&turns.args, &turns.store, &turns.sample, &turns.resolve].map(|t| over(Some(t)));
        let build = |module, layout, entry: &str, cascade: usize| {
            device.create_compute_pipeline(&wgpu::ComputePipelineDescriptor {
                label: Some(entry),
                layout: Some(layout),
                module,
                entry_point: Some(entry),
                compilation_options: wgpu::PipelineCompilationOptions {
                    constants: &[("CASCADE", cascade as f64)],
                    ..Default::default()
                },
                cache: None,
            })
        };
        let table = |entry: &str, cascade| build(&tables, &alone, entry, cascade);
        let pipeline = |entry: &str, cascade| build(&readers, &sample, entry, cascade);
        Self {
            hardware,
            normals: Normals::new(device),
            reset: table("split_reset", 0),
            clear: table("split_clear", 0),
            insert: table("split_insert", 0),
            insert_hits: table("split_insert_hits", 0),
            keep: table("split_keep", 0),
            assign: std::array::from_fn(|n| table("split_assign", n)),
            fill: std::array::from_fn(|n| table("split_fill", n + 1)),
            args: build(&tables, &args, "split_args", 0),
            free: table("split_free", 0),
            count: pipeline("split_count", 0),
            count_up: std::array::from_fn(|n| pipeline("split_count_up", n + 1)),
            offset: std::array::from_fn(|n| pipeline("split_offset", n + 1)),
            offset_top: std::array::from_fn(|n| pipeline("split_offset_top", n + 1)),
            trace_hits: pipeline("split_trace_hits", 0),
            trace: pipeline("split_trace", 0),
            accumulate: pipeline("split_accumulate", 0),
            quality: pipeline("split_quality", 0),
            merge: std::array::from_fn(|n| pipeline("split_merge", n + 1)),
            map: build(&readers, &store, "split_map", 0),
            points: pipeline("split_points", 0),
            resolve: build(&readers, &resolve, "split_resolve", 0),
            paint: pipeline("split_paint", 0),
            layout,
            turns,
            blank: Blank::new(device),
        }
    }

    /// Whether it traces with hardware rays.
    pub fn hardware(&self) -> bool {
        self.hardware
    }

    /// Builds the pool into `slot` on first use, again when its size settings change, and grows what
    /// follows the render size. `sibling` is any other camera's, to share what it can.
    pub fn fit_pool(
        &self,
        device: &wgpu::Device,
        slot: &mut Option<SplitPool>,
        sibling: Option<&SplitPool>,
        view: &SplitView<'_>,
        settings: &GiSettings,
    ) {
        // The stage rebuilds the pass when the provider changes; a frame between is skipped.
        if self.hardware != view.scene.rays.is_some() {
            *slot = None;
            return;
        }
        let size = size_of_pool(settings, device);
        if slot.as_ref().is_some_and(|p| p.size != size) {
            *slot = None;
        }
        let pool = slot.get_or_insert_with(|| SplitPool::new(device, &self.turns, size, sibling));
        let (width, height) = (view.render_size.0.max(1), view.render_size.1.max(1));
        let [tile, grid] = strides_of(settings);
        let over = |side: u32| (width.div_ceil(side), height.div_ceil(side));
        let tiles = over(tile);
        let share = settings.probe_extra.clamp(0.0, EXTRA_MOST);
        let screen = Screen {
            size: (width, height),
            tiles,
            points: over(grid),
            extra: ((tiles.0 * tiles.1) as f32 * share) as u32,
        };
        pool.fit_screen(device, &self.turns, screen);
    }

    /// Every pixel's normal, after the raster that fills the visibility buffer.
    pub fn record_normals(
        &self,
        device: &wgpu::Device,
        queue: &wgpu::Queue,
        encoder: &mut wgpu::CommandEncoder,
        pool: &SplitPool,
        view: &SplitView<'_>,
    ) {
        self.normals.record(device, queue, encoder, pool, view);
    }

    /// One frame of the tables, after [`Self::record_normals`].
    pub fn record_table(
        &self,
        device: &wgpu::Device,
        queue: &wgpu::Queue,
        encoder: &mut wgpu::CommandEncoder,
        pool: &mut SplitPool,
        view: &SplitView<'_>,
        settings: &GiSettings,
    ) {
        let reset = pool.advance(view.world, settings);
        self.write_frame(queue, encoder, pool, view, settings);
        // Every frame: the depth and colour views are replaced on a resize.
        let bound = bind(device, &self.layout, pool, view, &self.blank);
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
        let tiles = (
            pool.screen.tiles.0.div_ceil(8),
            pool.screen.tiles.1.div_ceil(8),
        );
        run(&self.clear, pool.entries.div_ceil(GROUP), 1);
        run(&self.insert, tiles.0, tiles.1);
        if settings.probe_bounce > 0 {
            run(&self.insert_hits, tiles.0, tiles.1);
        }
        run(&self.keep, pool.spans[0].slots.div_ceil(GROUP), 1);
        for (n, assign) in self.assign.iter().enumerate().take(pool.cascades()) {
            // A coarser cascade holds the cells of the finer one's probes, so after its slots.
            if n > 0 {
                let finer = pool.spans[n - 1].slots;
                run(&self.fill[n - 1], finer.div_ceil(GROUP), 1);
            }
            run(assign, pool.spans[n].entries.div_ceil(GROUP), 1);
        }
        run(&self.free, pool.slots.div_ceil(GROUP), 1);
        pass.set_bind_group(1, &pool.turned.args, &[]);
        pass.set_pipeline(&self.args);
        pass.dispatch_counted(1, 1, 1);
        drop(pass);
        pool.bound = Some(bound);
    }

    fn write_frame(
        &self,
        queue: &wgpu::Queue,
        encoder: &mut wgpu::CommandEncoder,
        pool: &mut SplitPool,
        view: &SplitView<'_>,
        settings: &GiSettings,
    ) {
        let [tile, grid] = strides_of(settings);
        let (spacing, reach) = scale_of(settings);
        let (width, height) = (view.render_size.0.max(1), view.render_size.1.max(1));
        // Under any exposure a frame draws with, and never a zero to divide by.
        let exposure = view.exposure.clamp(1e-9, 1e9);
        let [stamps, lit] = pool.parts();
        let frame = SplitFrame {
            world_from_clip: view.clip_from_world.inverse().to_cols_array_2d(),
            eye: view.eye.extend(0.0).to_array(),
            size: [width, height, pool.entries, pool.slots],
            bodies: pool.bodies.fit(view.bodies, view.eye, spacing, pool.tick),
            clock: [pool.tick, pool.tick & 1, LIFETIME, pool.bodies.world()],
            tune: [spacing, reach, BLEND.log2(), pool.bias],
            paint: [
                view.size.0 as f32 / width as f32,
                view.size.1 as f32 / height as f32,
                view.size.0 as f32,
                view.size.1 as f32,
            ],
            mode: [
                view.paint.map_or(0, |p| p as u32),
                grid,
                pool.screen.extra,
                pool.screen.points.0,
            ],
            tiles: [
                pool.screen.tiles.0,
                pool.screen.tiles.1,
                pool.size.cascades,
                tile,
            ],
            light: [
                exposure,
                settings.probe_decay.clamp(0.5, 0.999),
                INTERVAL,
                LEAST_WEIGHT,
            ],
            cascades: pool
                .spans
                .map(|s| [s.slots, s.entries, s.table_at, s.slots_at]),
            bins: pool
                .spans
                .map(|s| [s.bins, s.bins_at, s.theta, s.merged_at]),
            parts: [stamps, lit, pool.bodies.end(), 0],
        };
        queue.write_buffer(&pool.uniform, 0, bytemuck::bytes_of(&frame));
        // The bodies come nearest first.
        let body = view.bodies.first().map_or([0.0; 4], |b| b.sphere);
        let up = sky_up((body[3] > 0.0).then_some(body), view.eye);
        let scene = &view.scene;
        let flag = |on: bool| if on { 1.0 } else { 0.0 };
        let (lamps, count) = super::lamps::nearest(view.lamps, view.eye);
        let rays = RayFrame {
            sky: ambient_sky(&view.ambient, up),
            sun: view
                .sun
                .map_or([0.0, -1.0, 0.0, 0.0], |(d, _)| [d.x, d.y, d.z, 1.0]),
            sun_color: view.sun.map_or([0.0; 4], |(_, c)| c.extend(0.0).to_array()),
            hardware: [
                0.0,
                settings.hardware_reach.clamp(1.0, 10_000.0),
                flag(scene.terrain.is_some() && scene.field.is_some()),
                flag(scene.pages.is_some()),
            ],
            body,
            lamps_at: [count, settings.probe_bounce.min(64), 0, 0],
            lamps,
        };
        queue.write_buffer(&pool.rays, 0, bytemuck::bytes_of(&rays));
        // The atmosphere's sky, projected on the GPU last frame, over the two colours.
        if let Some(sky) = view.sky {
            let size = size_of::<[[f32; 4]; 4]>() as u64;
            encoder.copy_buffer_to_buffer(sky, 0, &pool.rays, 0, size);
        }
    }

    /// The rays of this frame's probes and the light they leave, after [`Self::record_table`].
    pub fn record_rays(
        &self,
        encoder: &mut wgpu::CommandEncoder,
        pool: &mut SplitPool,
        scopes: Option<&GpuScopes>,
        parent: Option<&GpuQuery>,
    ) {
        let Some(bound) = pool.bound.as_ref() else {
            return;
        };
        {
            let mut pass = encoder.begin_compute_pass(&wgpu::ComputePassDescriptor {
                label: Some("gi: probe rays"),
                timestamp_writes: None,
            });
            pass.set_bind_group(0, bound, &[]);
            pass.set_bind_group(1, &pool.turned.sample, &[]);
            let (tiles_x, tiles_y) = pool.screen.tiles;
            let (tiles_x, tiles_y) = (tiles_x.div_ceil(8), tiles_y.div_ceil(8));
            // The extra rays take rows of their own below the tiles'.
            let shots_y = tiles_y + pool.screen.extra.div_ceil(GROUP).div_ceil(tiles_x);
            let groups = |n: usize| pool.spans[n].slots.div_ceil(GROUP);
            let top = pool.cascades() - 1;
            timed(&mut pass, scopes, parent, "gi rays: share", |pass| {
                run(pass, &self.count, tiles_x, tiles_y);
                for n in 1..=top {
                    run(pass, &self.count_up[n - 1], groups(n - 1), 1);
                }
                run(pass, &self.offset_top[top - 1], groups(top), 1);
                for n in (1..=top).rev() {
                    run(pass, &self.offset[n - 1], groups(n), 1);
                }
            });
            // Before the trace, which writes this frame's hits over the last's.
            timed(&mut pass, scopes, parent, "gi rays: bounce", |pass| {
                run(pass, &self.trace_hits, tiles_x, tiles_y);
            });
            timed(&mut pass, scopes, parent, "gi rays: tiles", |pass| {
                run(pass, &self.trace, tiles_x, shots_y);
            });
            timed(&mut pass, scopes, parent, "gi rays: keep", |pass| {
                run(pass, &self.accumulate, tiles_x, shots_y);
                run(pass, &self.quality, pool.slots.div_ceil(GROUP), 1);
            });
        }
        pool.copy_counts(encoder);
    }

    /// The cascades merged from the coarsest, and the light every pixel reads, after
    /// [`Self::record_rays`].
    pub fn record_merge(
        &self,
        encoder: &mut wgpu::CommandEncoder,
        pool: &SplitPool,
        scopes: Option<&GpuScopes>,
        parent: Option<&GpuQuery>,
    ) {
        let Some(bound) = pool.bound.as_ref() else {
            return;
        };
        let mut pass = encoder.begin_compute_pass(&wgpu::ComputePassDescriptor {
            label: Some("gi: probe merge"),
            timestamp_writes: None,
        });
        pass.set_bind_group(0, bound, &[]);
        pass.set_bind_group(1, &pool.turned.sample, &[]);
        let live = |n: usize| n as u64 * ARGS;
        timed(&mut pass, scopes, parent, "gi merge: cascades", |pass| {
            for n in (1..pool.cascades()).rev() {
                pass.set_pipeline(&self.merge[n - 1]);
                pass.dispatch_indirect_counted(&pool.args, live(n));
            }
        });
        timed(&mut pass, scopes, parent, "gi merge: maps", |pass| {
            pass.set_bind_group(1, &pool.turned.store, &[]);
            pass.set_pipeline(&self.map);
            pass.dispatch_indirect_counted(&pool.args, live(0));
            pass.set_bind_group(1, &pool.turned.sample, &[]);
        });
        let screen = pool.screen;
        timed(&mut pass, scopes, parent, "gi merge: points", |pass| {
            // A point a pixel is the resolve's own gather.
            if screen.points != screen.size {
                let (x, y) = screen.points;
                run(pass, &self.points, x.div_ceil(8), y.div_ceil(8));
            }
        });
        timed(&mut pass, scopes, parent, "gi merge: pixels", |pass| {
            let (x, y) = screen.size;
            pass.set_bind_group(1, &pool.turned.resolve, &[]);
            run(pass, &self.resolve, x.div_ceil(8), y.div_ceil(8));
        });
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
        pass.set_bind_group(1, &pool.turned.paint, &[]);
        pass.set_pipeline(&self.paint);
        pass.dispatch_counted(render_size.0.div_ceil(8), render_size.1.div_ceil(8), 1);
    }
}

fn run(pass: &mut wgpu::ComputePass<'_>, pipeline: &wgpu::ComputePipeline, x: u32, y: u32) {
    pass.set_pipeline(pipeline);
    pass.dispatch_counted(x, y, 1);
}

/// Some of a pass's dispatches as a row of their own in a capture, under `parent`.
fn timed<'p>(
    pass: &mut wgpu::ComputePass<'p>,
    scopes: Option<&GpuScopes>,
    parent: Option<&GpuQuery>,
    label: &str,
    record: impl FnOnce(&mut wgpu::ComputePass<'p>),
) {
    let query = scopes.map(|s| s.begin_in(label, pass, parent));
    record(pass);
    if let (Some(scopes), Some(query)) = (scopes, query) {
        scopes.end_in(pass, query);
    }
}

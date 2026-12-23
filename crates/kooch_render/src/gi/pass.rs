//! The surfel passes, after Wicked Engine's surfel GI: reset, update, the froxel binning, the
//! per-pixel gather and spawn (#2149, #2150), the rays (#2151), and the debug paint.

use glam::{DVec3, Mat4, Vec3};
use kooch_core::gpu::count::CountedCompute as _;

use super::{GiSettings, SURFELS_RANGE, SurfelPool};

const SOURCE: &str = concat!(
    include_str!("../../shaders/gi_surfels.wgsl"),
    include_str!("../../shaders/gi_surfels_depth.wgsl"),
    include_str!("../../shaders/gi_surfels_guide.wgsl"),
    include_str!("../../shaders/gi_surfels_cover.wgsl"),
    include_str!("../../shaders/gi_surfels_light.wgsl"),
    include_str!("../../shaders/gi_surfels_paint.wgsl"),
    include_str!("../../shaders/gi_surfels_terrain.wgsl"),
    include_str!("../../shaders/gi_far_common.wgsl"),
    include_str!("../../shaders/gi_surfels_far.wgsl"),
    include_str!("../../../kooch_lighting/shaders/page_table.wgsl"),
    include_str!("../../shaders/gi_surfels_pages.wgsl"),
    include_str!("../../shaders/gi_surfels_screen.wgsl"),
    include_str!("../../shaders/gi_surfels_cascades.wgsl"),
);
/// The same passes with hardware rays: compiled only on a device that has them, since naga rejects
/// a ray query without the feature.
const HARDWARE: &str = concat!(
    include_str!("../../shaders/gi_surfels_enable.wgsl"),
    include_str!("../../shaders/gi_surfels.wgsl"),
    include_str!("../../shaders/gi_surfels_depth.wgsl"),
    include_str!("../../shaders/gi_surfels_guide.wgsl"),
    include_str!("../../shaders/gi_surfels_cover.wgsl"),
    include_str!("../../shaders/gi_surfels_light.wgsl"),
    include_str!("../../shaders/gi_surfels_paint.wgsl"),
    include_str!("../../shaders/gi_surfels_terrain.wgsl"),
    include_str!("../../shaders/gi_far_common.wgsl"),
    include_str!("../../shaders/gi_surfels_far.wgsl"),
    include_str!("../../../kooch_lighting/shaders/page_table.wgsl"),
    include_str!("../../shaders/gi_surfels_pages.wgsl"),
    include_str!("../../shaders/gi_surfels_rays.wgsl"),
    include_str!("../../shaders/gi_surfels_cascades.wgsl"),
);
const FILTER: &str = include_str!("../../shaders/gi_irradiance_filter.wgsl");
const GROUP: u32 = 64;
const TILE: u32 = 16;

/// Mirrors `SurfelFrame` in `gi_surfels.wgsl`, field for field.
#[repr(C)]
#[derive(Clone, Copy, bytemuck::Pod, bytemuck::Zeroable)]
pub(super) struct SurfelFrame {
    clip_from_world: [[f32; 4]; 4],
    world_from_clip: [[f32; 4]; 4],
    last_clip: [[f32; 4]; 4],
    last_eye: [f32; 4],
    eye: [f32; 4],
    size: [u32; 4],
    life: [u32; 4],
    tune: [f32; 4],
    paint: [f32; 4],
    sky: [[f32; 4]; 4],
    mode: [u32; 4],
    sun: [f32; 4],
    sun_color: [f32; 4],
    hardware: [f32; 4],
    /// The sky's up at the eye: away from the nearest body's centre, world up without one.
    up: [f32; 4],
    /// The nearest body: xyz its centre, w its radius, 0 without one.
    body: [f32; 4],
}

/// Which GI debug view paints over the frame.
#[derive(Copy, Clone, Debug, PartialEq, Eq)]
pub enum SurfelPaint {
    Off = 0,
    /// Each surface in its surfel's colour.
    Surfels = 1,
    /// What the shading's ambient reads.
    Irradiance = 2,
    /// Each surface by how far its surfels are through their fade-in: red newborn, green settled.
    Age = 4,
    /// Where each pixel's rays end: screen, TLAS or sky.
    Rays = 3,
    /// Which cascade lights each surfel (#2178), and where no c1 probe reaches it.
    Cascades = 5,
}

/// What one camera's frame hands the pool.
pub struct SurfelView<'a> {
    /// The visibility buffer's depth, reversed-Z.
    pub depth: &'a wgpu::TextureView,
    /// The frame's final colour, which the debug view paints over.
    pub color: &'a wgpu::TextureView,
    /// Each pixel's shaded base colour, which the surfels learn their albedo from (#2158).
    pub albedo: &'a wgpu::TextureView,
    /// The R64 visibility buffer, its visible meshlets and the scene's instance rows: what a
    /// newborn anchors to, so it rides its mesh as it moves.
    pub vbuf: &'a wgpu::TextureView,
    pub visible: &'a wgpu::Buffer,
    pub instances: &'a wgpu::Buffer,
    pub render_size: (u32, u32),
    /// The colour target's size, which is the output's and not the depth's.
    pub size: (u32, u32),
    /// The matrix the depth was rasterised with, jitter included, so positions land on the pixels.
    pub clip_from_world: Mat4,
    pub eye: Vec3,
    pub frame: u32,
    /// The scene epoch and the floating origin: either moving invalidates every position.
    pub world: (u32, DVec3),
    pub paint: SurfelPaint,
    /// What a missed ray sees, as `inti_ambient` lights it.
    pub ambient: kooch_lighting::AmbientLight,
    pub exposure: f32,
    /// The casting sun: where its light travels, and its colour times its intensity.
    pub sun: Option<(Vec3, Vec3)>,
    /// The body whose ground is nearest the eye: xyz its centre, w its radius.
    pub body: Option<[f32; 4]>,
    /// What the hardware rays query; `None` on the screen's.
    pub rays: Option<HardwareRays<'a>>,
    /// The materials an off-screen hit is coloured by.
    pub materials: Option<&'a wgpu::Buffer>,
    /// The terrain's planets, which colour a hit on its field (#2158).
    pub terrain: Option<&'a crate::meshlet::TerrainField>,
    /// The terrain's SDF cascades, which every provider marches off screen (#2158).
    pub field: Option<&'a super::GiField>,
    /// The far layer, which lights the terrain past the surfels (#2153).
    pub far: Option<&'a super::GiFar>,
    /// This camera's sun shadow pages, which light a hit as the screen's shadow does (#2166).
    pub pages: Option<SurfelPages<'a>>,
    /// The atmosphere's sky radiance in `SurfelFrame::sky`'s layout, when one drew last frame.
    pub sky: Option<&'a wgpu::Buffer>,
}

/// The virtual shadow map's sun pages, as the shading binds them.
#[derive(Clone, Copy)]
pub struct SurfelPages<'a> {
    pub uniform: &'a wgpu::Buffer,
    /// This camera's slice of `uniform`, `(0, 0)` for the whole buffer.
    pub span: (u64, u64),
    pub slots: &'a wgpu::Buffer,
    pub atlas: &'a wgpu::TextureView,
}

/// The scene the hardware rays query.
#[derive(Clone, Copy)]
pub struct HardwareRays<'a> {
    pub tlas: &'a wgpu::Tlas,
}

/// The pipelines, shared by every camera's pool.
pub struct SurfelPass {
    /// Built from the hardware rays' module; its views must hand it [`HardwareRays`].
    hardware: bool,
    layout: wgpu::BindGroupLayout,
    reset: wgpu::ComputePipeline,
    clear: wgpu::ComputePipeline,
    update: wgpu::ComputePipeline,
    offsets: wgpu::ComputePipeline,
    bin: wgpu::ComputePipeline,
    cover: wgpu::ComputePipeline,
    trace: wgpu::ComputePipeline,
    cascade_trace: wgpu::ComputePipeline,
    cascade_merge: wgpu::ComputePipeline,
    paint: wgpu::ComputePipeline,
    filter_layout: wgpu::BindGroupLayout,
    filter: wgpu::ComputePipeline,
    /// What binds in place of an absent terrain or material table.
    blank: bindings::Blank,
}

impl SurfelPass {
    pub fn new(device: &wgpu::Device, hardware: bool) -> Self {
        let module = device.create_shader_module(wgpu::ShaderModuleDescriptor {
            label: Some("gi_surfels"),
            source: wgpu::ShaderSource::Wgsl(if hardware { HARDWARE } else { SOURCE }.into()),
        });
        let layout = layout(device, hardware);
        let filter_layout = filter_layout(device);
        let pipeline_layout = device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
            label: Some("gi_surfels"),
            bind_group_layouts: &[Some(&layout)],
            immediate_size: 0,
        });
        let pipeline = |entry: &str| {
            device.create_compute_pipeline(&wgpu::ComputePipelineDescriptor {
                label: Some(entry),
                layout: Some(&pipeline_layout),
                module: &module,
                entry_point: Some(entry),
                compilation_options: Default::default(),
                cache: None,
            })
        };
        Self {
            reset: pipeline("gi_reset"),
            clear: pipeline("gi_clear"),
            update: pipeline("gi_update"),
            offsets: pipeline("gi_offsets"),
            bin: pipeline("gi_bin"),
            cover: pipeline("gi_cover"),
            trace: pipeline("gi_trace"),
            cascade_trace: pipeline("gi_cascade_trace"),
            cascade_merge: pipeline("gi_cascade_merge"),
            paint: pipeline("gi_paint"),
            hardware,
            layout,
            filter: filter_pipeline(device, &filter_layout),
            filter_layout,
            blank: bindings::Blank::new(device),
        }
    }

    /// Whether it traces with hardware rays.
    pub fn hardware(&self) -> bool {
        self.hardware
    }

    /// One frame of the pool, between the raster and the shading: recycle, rebuild the grid's cell
    /// lists, then per pixel gather the irradiance from the light the rays gathered last frame and
    /// spawn where the surfels are sparse. Builds the
    /// pool into `slot` on first use, and rebuilds it when its size setting changes.
    pub fn record_update(
        &self,
        device: &wgpu::Device,
        queue: &wgpu::Queue,
        encoder: &mut wgpu::CommandEncoder,
        slot: &mut Option<SurfelPool>,
        view: &SurfelView<'_>,
        settings: GiSettings,
    ) {
        // The stage rebuilds the pass when the provider changes; a frame between is skipped.
        if self.hardware != view.rays.is_some() {
            return;
        }
        let capacity = settings.surfels.clamp(SURFELS_RANGE.0, SURFELS_RANGE.1);
        let grid = grid_of(view.render_size);
        if slot.as_ref().is_some_and(|p| p.capacity != capacity) {
            *slot = None;
        }
        let pool = slot.get_or_insert_with(|| SurfelPool::new(device, capacity, view.render_size));
        pool.resize(device, view.render_size);
        // 🔴 Positions are in the frame's world, so a scene change or an origin rebase strands every
        // surfel: reset rather than let them retire one by one over seconds. A new radius too, or
        // the surfels sized with the old one keep their tiles covered and the setting does nothing.
        let pixels = settings.surfel_pixels.clamp(2.0, 256.0);
        let reset = pool.fresh || pool.world != Some(view.world) || pool.pixels != pixels;
        pool.fresh = false;
        pool.world = Some(view.world);
        pool.pixels = pixels;
        pool.cascaded = settings.cascades;
        pool.fit_grid(device, view.render_size, pixels);
        // Last frame's next list is this frame's alive list.
        pool.flip = !pool.flip;
        let (now, next) = if pool.flip {
            (capacity, 0)
        } else {
            (0, capacity)
        };
        // A reset empties the surfels the history was gathered from.
        let history = !reset && pool.last.is_some();
        let last = pool.last.unwrap_or((view.clip_from_world, view.eye));
        pool.last = Some((view.clip_from_world, view.eye));

        let pixel = pixel_angle(view.clip_from_world, view.render_size.1);
        let ambient = view.ambient;
        let up = sky_up(view.body, view.eye);
        let sky = ambient.sky_color * ambient.intensity;
        let ground = ambient.ground_color * ambient.intensity;
        // The two colours' gradient along `up`, as the linear radiance the atmosphere writes.
        let (mean, slope) = ((sky + ground) * 0.5, (sky - ground) * 0.5);
        let column = |axis: f32| (slope * axis).extend(0.0).to_array();
        queue.write_buffer(
            &pool.uniform,
            0,
            bytemuck::bytes_of(&SurfelFrame {
                clip_from_world: view.clip_from_world.to_cols_array_2d(),
                world_from_clip: view.clip_from_world.inverse().to_cols_array_2d(),
                last_clip: last.0.to_cols_array_2d(),
                last_eye: [last.1.x, last.1.y, last.1.z, 0.0],
                eye: [view.eye.x, view.eye.y, view.eye.z, pixel],
                size: [view.render_size.0, view.render_size.1, pool.cells, capacity],
                life: [view.frame, pool.items(), now, next],
                tune: [
                    pixels,
                    view.exposure,
                    settings.surfel_slab.clamp(0.02, 1.0),
                    settings.surfel_spacing.clamp(0.05, 1.0),
                ],
                paint: [
                    view.size.0 as f32 / view.render_size.0.max(1) as f32,
                    view.size.1 as f32 / view.render_size.1.max(1) as f32,
                    view.size.0 as f32,
                    view.size.1 as f32,
                ],
                sky: [
                    mean.extend(0.0).to_array(),
                    column(up.x),
                    column(up.y),
                    column(up.z),
                ],
                mode: [
                    view.paint as u32,
                    settings.rays.clamp(1, 16),
                    u32::from(history),
                    settings.ray_budget.min(1 << 20),
                ],
                sun: view
                    .sun
                    .map_or([0.0, -1.0, 0.0, 0.0], |(d, _)| [d.x, d.y, d.z, 1.0]),
                sun_color: view.sun.map_or([0.0; 4], |(_, c)| [c.x, c.y, c.z, 0.0]),
                hardware: [
                    if settings.cascades { 1.0 } else { 0.0 },
                    settings.hardware_reach.clamp(1.0, 10_000.0),
                    if view.terrain.is_some() && view.field.is_some() {
                        1.0
                    } else {
                        0.0
                    },
                    if view.pages.is_some() { 1.0 } else { 0.0 },
                ],
                up: [up.x, up.y, up.z, 0.0],
                body: view.body.unwrap_or([0.0; 4]),
            }),
        );
        // The atmosphere's sky, projected on the GPU last frame, over the two colours.
        if let Some(sky) = view.sky {
            encoder.copy_buffer_to_buffer(
                sky,
                0,
                &pool.uniform,
                std::mem::offset_of!(SurfelFrame, sky) as u64,
                size_of::<[[f32; 4]; 4]>() as u64,
            );
        }
        // Every frame rather than cached: the depth and colour views are replaced on a
        // resize, and a bind group kept across one reads the dropped texture.
        let bound = bind(device, &self.layout, pool, view, &self.blank);
        let slots = capacity.div_ceil(GROUP);
        let cells = pool.cells.div_ceil(GROUP);
        {
            let mut pass = encoder.begin_compute_pass(&wgpu::ComputePassDescriptor {
                label: Some("gi: surfels"),
                timestamp_writes: None,
            });
            pass.set_bind_group(0, &bound, &[]);
            if reset {
                pass.set_pipeline(&self.reset);
                pass.dispatch_counted(slots.max(cells), 1, 1);
            }
            // Every list is bounded by the capacity, so a dispatch over it with the count checked
            // in the shader needs no indirect arguments.
            for (pipeline, groups) in [
                (&self.clear, cells),
                (&self.update, slots),
                (&self.offsets, cells),
                (&self.bin, slots),
            ] {
                pass.set_pipeline(pipeline);
                pass.dispatch_counted(groups, 1, 1);
            }
            pass.set_pipeline(&self.cover);
            pass.dispatch_counted(grid.0, grid.1, 1);
            let filters = [
                self.bind_filter(device, pool, view, 0, (&pool.raw, &pool.irradiance)),
                self.bind_filter(device, pool, view, 1, (&pool.irradiance, &pool.across)),
                self.bind_filter(device, pool, view, 2, (&pool.across, &pool.irradiance)),
            ];
            pass.set_pipeline(&self.filter);
            for bound in &filters {
                pass.set_bind_group(0, bound, &[]);
                pass.dispatch_counted(
                    view.render_size.0.div_ceil(8),
                    view.render_size.1.div_ceil(8),
                    1,
                );
            }
        }
        pool.bound = Some(bound);
    }

    /// One pass of the filter, `from` into `into`.
    fn bind_filter(
        &self,
        device: &wgpu::Device,
        pool: &SurfelPool,
        view: &SurfelView<'_>,
        stride: usize,
        (from, into): (&wgpu::TextureView, &wgpu::TextureView),
    ) -> wgpu::BindGroup {
        device.create_bind_group(&wgpu::BindGroupDescriptor {
            label: Some("gi_filter"),
            layout: &self.filter_layout,
            entries: &[
                buffer(0, &pool.hops[stride]),
                wgpu::BindGroupEntry {
                    binding: 1,
                    resource: wgpu::BindingResource::TextureView(view.depth),
                },
                wgpu::BindGroupEntry {
                    binding: 2,
                    resource: wgpu::BindingResource::TextureView(from),
                },
                wgpu::BindGroupEntry {
                    binding: 3,
                    resource: wgpu::BindingResource::TextureView(into),
                },
            ],
        })
    }

    /// The rays, after the shading, which is when the albedo the surfels learn is drawn (#2158).
    pub fn record_trace(&self, encoder: &mut wgpu::CommandEncoder, pool: &SurfelPool) {
        let Some(bound) = pool.bound.as_ref() else {
            return;
        };
        let mut pass = encoder.begin_compute_pass(&wgpu::ComputePassDescriptor {
            label: Some("gi: rays"),
            timestamp_writes: None,
        });
        pass.set_bind_group(0, bound, &[]);
        let groups = pool.capacity.div_ceil(GROUP);
        if pool.cascaded {
            // Every interval traced before any merges: a c0 surfel reads its c1 neighbours'.
            pass.set_pipeline(&self.cascade_trace);
            pass.dispatch_counted(groups, 1, 1);
            pass.set_pipeline(&self.cascade_merge);
        } else {
            pass.set_pipeline(&self.trace);
        }
        pass.dispatch_counted(groups, 1, 1);
    }

    /// The debug view over the frame's final colour, after the shading and any upscaler cut.
    pub fn record_paint(&self, encoder: &mut wgpu::CommandEncoder, pool: &SurfelPool) {
        let Some(bound) = pool.bound.as_ref() else {
            return;
        };
        let mut pass = encoder.begin_compute_pass(&wgpu::ComputePassDescriptor {
            label: Some("gi: paint"),
            timestamp_writes: None,
        });
        pass.set_bind_group(0, bound, &[]);
        pass.set_pipeline(&self.paint);
        let grid = grid_of(pool.render_size());
        pass.dispatch_counted(grid.0, grid.1, 1);
    }
}

fn grid_of(render_size: (u32, u32)) -> (u32, u32) {
    (
        render_size.0.div_ceil(TILE).max(1),
        render_size.1.div_ceil(TILE).max(1),
    )
}

/// World size of one pixel one metre away: `2 tan(fov/2) / height`. Row 1 of `clip_from_world` is
/// the projection's y scale over a rotation; a degenerate camera falls back to 90°.
fn pixel_angle(clip_from_world: Mat4, height: u32) -> f32 {
    let focal = clip_from_world.row(1).truncate().length();
    let lens = if focal > 0.0 && focal.is_finite() {
        1.0 / focal
    } else {
        1.0
    };
    2.0 * lens / height.max(1) as f32
}

mod bindings;
#[cfg(test)]
mod tests;

use bindings::{bind, buffer, filter_layout, filter_pipeline, layout};

/// The sky's up at `eye`: away from the nearest body's centre, world up without one. The night
/// side keeps the authored ambient, as `inti_sky_frame`, until an atmosphere replaces it (#248).
fn sky_up(body: Option<[f32; 4]>, eye: Vec3) -> Vec3 {
    body.map_or(Vec3::Y, |b| {
        (eye - Vec3::new(b[0], b[1], b[2])).normalize_or(Vec3::Y)
    })
}

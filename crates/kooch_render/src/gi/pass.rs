//! The surfel passes, after Wicked Engine's surfel GI: reset, update, the world grid's binning, the
//! per-pixel gather and spawn (#2149, #2150), the rays (#2151), and the debug paint.

use glam::{DVec3, Mat4, Vec3};

use super::{GiSettings, SURFELS_RANGE, SurfelPool};

const SOURCE: &str = concat!(
    include_str!("../../shaders/gi_surfels.wgsl"),
    include_str!("../../shaders/gi_surfels_cover.wgsl"),
    include_str!("../../shaders/gi_surfels_light.wgsl"),
    include_str!("../../shaders/gi_surfels_paint.wgsl"),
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
    sky: [f32; 4],
    ground: [f32; 4],
    mode: [u32; 4],
}

/// Which GI debug view paints over the frame.
#[derive(Copy, Clone, Debug, PartialEq, Eq)]
pub enum SurfelPaint {
    Off = 0,
    /// Each surface in its surfel's colour.
    Surfels = 1,
    /// What the shading's ambient reads.
    Irradiance = 2,
}

/// What one camera's frame hands the pool.
pub struct SurfelView<'a> {
    /// The visibility buffer's depth, reversed-Z.
    pub depth: &'a wgpu::TextureView,
    /// The frame's final colour, which the debug view paints over.
    pub color: &'a wgpu::TextureView,
    /// The frame's linear radiance, which the rays read once the shading has drawn it.
    pub radiance: &'a wgpu::TextureView,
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
}

/// The pipelines, shared by every camera's pool.
pub struct SurfelPass {
    layout: wgpu::BindGroupLayout,
    reset: wgpu::ComputePipeline,
    clear: wgpu::ComputePipeline,
    update: wgpu::ComputePipeline,
    offsets: wgpu::ComputePipeline,
    bin: wgpu::ComputePipeline,
    cover: wgpu::ComputePipeline,
    trace: wgpu::ComputePipeline,
    paint: wgpu::ComputePipeline,
    filter_layout: wgpu::BindGroupLayout,
    filter: wgpu::ComputePipeline,
}

impl SurfelPass {
    pub fn new(device: &wgpu::Device) -> Self {
        let module = device.create_shader_module(wgpu::ShaderModuleDescriptor {
            label: Some("gi_surfels"),
            source: wgpu::ShaderSource::Wgsl(SOURCE.into()),
        });
        let layout = layout(device);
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
            paint: pipeline("gi_paint"),
            layout,
            filter: filter_pipeline(device, &filter_layout),
            filter_layout,
        }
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
        let sky = ambient.sky_color * ambient.intensity;
        let ground = ambient.ground_color * ambient.intensity;
        queue.write_buffer(
            &pool.uniform,
            0,
            bytemuck::bytes_of(&SurfelFrame {
                clip_from_world: view.clip_from_world.to_cols_array_2d(),
                world_from_clip: view.clip_from_world.inverse().to_cols_array_2d(),
                last_clip: last.0.to_cols_array_2d(),
                last_eye: [last.1.x, last.1.y, last.1.z, 0.0],
                eye: [view.eye.x, view.eye.y, view.eye.z, pixel],
                size: [view.render_size.0, view.render_size.1, pool.table, capacity],
                life: [view.frame, pool.items(), now, next],
                tune: [
                    pixels,
                    view.exposure,
                    settings.ray_reach.clamp(0.5, 200.0),
                    settings.surfel_spacing.clamp(0.05, 1.0),
                ],
                paint: [
                    view.size.0 as f32 / view.render_size.0.max(1) as f32,
                    view.size.1 as f32 / view.render_size.1.max(1) as f32,
                    view.size.0 as f32,
                    view.size.1 as f32,
                ],
                sky: [sky.x, sky.y, sky.z, 0.0],
                ground: [ground.x, ground.y, ground.z, 0.0],
                mode: [
                    view.paint as u32,
                    settings.rays.clamp(1, 16),
                    u32::from(history),
                    settings.ray_budget.min(1 << 20),
                ],
            }),
        );
        // Every frame rather than cached: the depth, colour and radiance views are replaced on a
        // resize, and a bind group kept across one reads the dropped texture.
        let bound = bind(device, &self.layout, pool, view);
        let slots = capacity.div_ceil(GROUP);
        let cells = pool.cells().div_ceil(GROUP);
        {
            let mut pass = encoder.begin_compute_pass(&wgpu::ComputePassDescriptor {
                label: Some("gi: surfels"),
                timestamp_writes: None,
            });
            pass.set_bind_group(0, &bound, &[]);
            if reset {
                pass.set_pipeline(&self.reset);
                pass.dispatch_workgroups(slots.max(cells), 1, 1);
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
                pass.dispatch_workgroups(groups, 1, 1);
            }
            pass.set_pipeline(&self.cover);
            pass.dispatch_workgroups(grid.0, grid.1, 1);
            let filters = [
                self.bind_filter(device, pool, view, 0, (&pool.raw, &pool.irradiance)),
                self.bind_filter(device, pool, view, 1, (&pool.irradiance, &pool.across)),
                self.bind_filter(device, pool, view, 2, (&pool.across, &pool.irradiance)),
            ];
            pass.set_pipeline(&self.filter);
            for bound in &filters {
                pass.set_bind_group(0, bound, &[]);
                pass.dispatch_workgroups(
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

    /// The rays, after the shading: 🔴 the raster clears the radiance they read, so before the
    /// shading every hit read black.
    pub fn record_trace(&self, encoder: &mut wgpu::CommandEncoder, pool: &SurfelPool) {
        let Some(bound) = pool.bound.as_ref() else {
            return;
        };
        let mut pass = encoder.begin_compute_pass(&wgpu::ComputePassDescriptor {
            label: Some("gi: rays"),
            timestamp_writes: None,
        });
        pass.set_bind_group(0, bound, &[]);
        pass.set_pipeline(&self.trace);
        pass.dispatch_workgroups(pool.capacity.div_ceil(GROUP), 1, 1);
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
        pass.dispatch_workgroups(grid.0, grid.1, 1);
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

fn bind(
    device: &wgpu::Device,
    layout: &wgpu::BindGroupLayout,
    pool: &SurfelPool,
    view: &SurfelView<'_>,
) -> wgpu::BindGroup {
    device.create_bind_group(&wgpu::BindGroupDescriptor {
        label: Some("gi_surfels"),
        layout,
        entries: &[
            buffer(0, &pool.uniform),
            buffer(1, &pool.place),
            buffer(2, &pool.meta),
            buffer(3, &pool.lists),
            buffer(4, &pool.state),
            buffer(5, &pool.grid),
            buffer(6, &pool.items),
            buffer(7, &pool.sh),
            wgpu::BindGroupEntry {
                binding: 8,
                resource: wgpu::BindingResource::TextureView(view.depth),
            },
            wgpu::BindGroupEntry {
                binding: 9,
                resource: wgpu::BindingResource::TextureView(view.color),
            },
            wgpu::BindGroupEntry {
                binding: 10,
                resource: wgpu::BindingResource::TextureView(view.radiance),
            },
            wgpu::BindGroupEntry {
                binding: 11,
                resource: wgpu::BindingResource::TextureView(&pool.raw),
            },
            buffer(12, &pool.anchor),
            wgpu::BindGroupEntry {
                binding: 13,
                resource: wgpu::BindingResource::TextureView(view.vbuf),
            },
            buffer(14, view.visible),
            buffer(15, view.instances),
            buffer(16, &pool.estimate),
            wgpu::BindGroupEntry {
                binding: 17,
                resource: wgpu::BindingResource::TextureView(&pool.history[usize::from(pool.flip)]),
            },
            wgpu::BindGroupEntry {
                binding: 18,
                resource: wgpu::BindingResource::TextureView(
                    &pool.history[usize::from(!pool.flip)],
                ),
            },
        ],
    })
}

fn buffer(binding: u32, buffer: &wgpu::Buffer) -> wgpu::BindGroupEntry<'_> {
    wgpu::BindGroupEntry {
        binding,
        resource: buffer.as_entire_binding(),
    }
}

fn layout(device: &wgpu::Device) -> wgpu::BindGroupLayout {
    let read_write = |binding: u32, read_only: bool| wgpu::BindGroupLayoutEntry {
        binding,
        visibility: wgpu::ShaderStages::COMPUTE,
        ty: wgpu::BindingType::Buffer {
            ty: wgpu::BufferBindingType::Storage { read_only },
            has_dynamic_offset: false,
            min_binding_size: None,
        },
        count: None,
    };
    let storage = |binding: u32| read_write(binding, false);
    let read_only = |binding: u32| read_write(binding, true);
    device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
        label: Some("gi_surfels"),
        entries: &[
            wgpu::BindGroupLayoutEntry {
                binding: 0,
                visibility: wgpu::ShaderStages::COMPUTE,
                ty: wgpu::BindingType::Buffer {
                    ty: wgpu::BufferBindingType::Uniform,
                    has_dynamic_offset: false,
                    min_binding_size: None,
                },
                count: None,
            },
            storage(1),
            storage(2),
            storage(3),
            storage(4),
            storage(5),
            storage(6),
            storage(7),
            wgpu::BindGroupLayoutEntry {
                binding: 8,
                visibility: wgpu::ShaderStages::COMPUTE,
                ty: wgpu::BindingType::Texture {
                    sample_type: wgpu::TextureSampleType::Depth,
                    view_dimension: wgpu::TextureViewDimension::D2,
                    multisampled: false,
                },
                count: None,
            },
            wgpu::BindGroupLayoutEntry {
                binding: 9,
                visibility: wgpu::ShaderStages::COMPUTE,
                ty: wgpu::BindingType::StorageTexture {
                    access: wgpu::StorageTextureAccess::WriteOnly,
                    format: crate::meshlet::deferred::DEFERRED_COLOR_FORMAT,
                    view_dimension: wgpu::TextureViewDimension::D2,
                },
                count: None,
            },
            wgpu::BindGroupLayoutEntry {
                binding: 10,
                visibility: wgpu::ShaderStages::COMPUTE,
                ty: wgpu::BindingType::Texture {
                    sample_type: wgpu::TextureSampleType::Float { filterable: false },
                    view_dimension: wgpu::TextureViewDimension::D2,
                    multisampled: false,
                },
                count: None,
            },
            wgpu::BindGroupLayoutEntry {
                binding: 11,
                visibility: wgpu::ShaderStages::COMPUTE,
                ty: wgpu::BindingType::StorageTexture {
                    access: wgpu::StorageTextureAccess::WriteOnly,
                    format: super::pool::IRRADIANCE_FORMAT,
                    view_dimension: wgpu::TextureViewDimension::D2,
                },
                count: None,
            },
            storage(12),
            wgpu::BindGroupLayoutEntry {
                binding: 13,
                visibility: wgpu::ShaderStages::COMPUTE,
                ty: wgpu::BindingType::StorageTexture {
                    access: wgpu::StorageTextureAccess::ReadOnly,
                    format: wgpu::TextureFormat::R64Uint,
                    view_dimension: wgpu::TextureViewDimension::D2,
                },
                count: None,
            },
            read_only(14),
            read_only(15),
            storage(16),
            wgpu::BindGroupLayoutEntry {
                binding: 17,
                visibility: wgpu::ShaderStages::COMPUTE,
                ty: wgpu::BindingType::Texture {
                    sample_type: wgpu::TextureSampleType::Float { filterable: false },
                    view_dimension: wgpu::TextureViewDimension::D2,
                    multisampled: false,
                },
                count: None,
            },
            wgpu::BindGroupLayoutEntry {
                binding: 18,
                visibility: wgpu::ShaderStages::COMPUTE,
                ty: wgpu::BindingType::StorageTexture {
                    access: wgpu::StorageTextureAccess::WriteOnly,
                    format: super::pool::IRRADIANCE_FORMAT,
                    view_dimension: wgpu::TextureViewDimension::D2,
                },
                count: None,
            },
        ],
    })
}

fn filter_pipeline(device: &wgpu::Device, layout: &wgpu::BindGroupLayout) -> wgpu::ComputePipeline {
    let module = device.create_shader_module(wgpu::ShaderModuleDescriptor {
        label: Some("gi_irradiance_filter"),
        source: wgpu::ShaderSource::Wgsl(FILTER.into()),
    });
    let pipeline_layout = device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
        label: Some("gi_irradiance_filter"),
        bind_group_layouts: &[Some(layout)],
        immediate_size: 0,
    });
    device.create_compute_pipeline(&wgpu::ComputePipelineDescriptor {
        label: Some("gi_filter"),
        layout: Some(&pipeline_layout),
        module: &module,
        entry_point: Some("gi_filter"),
        compilation_options: Default::default(),
        cache: None,
    })
}

fn filter_layout(device: &wgpu::Device) -> wgpu::BindGroupLayout {
    let texture = |binding: u32, sample_type: wgpu::TextureSampleType| wgpu::BindGroupLayoutEntry {
        binding,
        visibility: wgpu::ShaderStages::COMPUTE,
        ty: wgpu::BindingType::Texture {
            sample_type,
            view_dimension: wgpu::TextureViewDimension::D2,
            multisampled: false,
        },
        count: None,
    };
    device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
        label: Some("gi_irradiance_filter"),
        entries: &[
            wgpu::BindGroupLayoutEntry {
                binding: 0,
                visibility: wgpu::ShaderStages::COMPUTE,
                ty: wgpu::BindingType::Buffer {
                    ty: wgpu::BufferBindingType::Uniform,
                    has_dynamic_offset: false,
                    min_binding_size: None,
                },
                count: None,
            },
            texture(1, wgpu::TextureSampleType::Depth),
            texture(2, wgpu::TextureSampleType::Float { filterable: false }),
            wgpu::BindGroupLayoutEntry {
                binding: 3,
                visibility: wgpu::ShaderStages::COMPUTE,
                ty: wgpu::BindingType::StorageTexture {
                    access: wgpu::StorageTextureAccess::WriteOnly,
                    format: super::pool::IRRADIANCE_FORMAT,
                    view_dimension: wgpu::TextureViewDimension::D2,
                },
                count: None,
            },
        ],
    })
}

#[cfg(test)]
mod tests;

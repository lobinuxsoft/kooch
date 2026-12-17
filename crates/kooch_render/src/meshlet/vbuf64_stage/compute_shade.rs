//! Compute shading over the visibility buffer (#824) — the tile's light list, read once.

use bytemuck::bytes_of;
use kooch_core::gpu::count::CountedCompute as _;

use crate::contact_shadow::ContactShadowUbo;
use crate::material::{MaterialPipeline, MaterialTexturePool};
use crate::meshlet::dispatcher::MeshletCull;
use crate::meshlet::scene::MeshletScene;
use crate::meshlet::{
    MATERIAL_COMPUTE_FRAME, MATERIAL_PASS_CONTACT_DEPTH_BINDING, MATERIAL_PASS_CONTACT_UBO_BINDING,
    SHADING_TILE_SIZE, compose_material_shader,
};

use super::shader_cache::ShaderPipelines;
use super::tile_bins::TileBins;

use super::upsample::SHADED_ID_FORMAT;
use super::{CameraUbo, ScreenUbo, ShadingRate, VBUF64_FORMAT};
use crate::meshlet::deferred::HDR_COLOR_FORMAT;

/// Upper bound on shading slots the per-frame screen UBO can address.
/// Matches the fragment path's, and `MaterialPipeline::DEFAULT_CAPACITY`.
const MAX_SHADING_SLOTS: u32 = 256;

/// Group-0 binding of the shading target. The vbuf, camera, screen and
/// the contact-shadow pair hold 0..4; this is the next free index and
/// the shader declares it at the same one.
const COLOR_OUT_BINDING: u32 = 5;

/// Group-0 binding of the per-sample surface id (#825). Written only at
/// reduced rate, bound always: a bind group layout cannot depend on a
/// setting the player changes between frames.
const SHADED_IDS_BINDING: u32 = 6;

/// Group-0 binding of each material's tile list (#1157).
const TILE_BINS_BINDING: u32 = 7;

/// Group-0 binding of each pixel's shaded base colour, which the GI learns albedo from (#2158).
const ALBEDO_OUT_BINDING: u32 = 8;

/// `KOOCH_COMPUTE_SHADING=on` (or `1`, or `true`), read once.
pub(crate) fn enabled_by_environment() -> Option<bool> {
    static ON: std::sync::OnceLock<Option<bool>> = std::sync::OnceLock::new();
    *ON.get_or_init(|| {
        let on = parse_enabled(std::env::var("KOOCH_COMPUTE_SHADING").ok().as_deref());
        if on == Some(true) {
            tracing::info!(
                target: "kooch_render::vbuf64_stage",
                "KOOCH_COMPUTE_SHADING=on: shading runs as a compute pass over the \
                 visibility buffer, with each tile's froxel lights in workgroup memory",
            );
        }
        on
    })
}

/// The parse, apart from the read, so a test can exercise it without touching the process
/// environment. Three tests fighting over one variable is a bug this repository has already shipped
/// twice (`KOOCH_PACK_KEY`, `KOOCH_ENGINE_HOME`) and a pure function cannot have it.
fn parse_enabled(raw: Option<&str>) -> Option<bool> {
    match raw {
        Some("on") | Some("1") | Some("true") => Some(true),
        Some("off") | Some("0") | Some("false") => Some(false),
        _ => None,
    }
}

fn build_pipeline(
    device: &wgpu::Device,
    layout: &wgpu::PipelineLayout,
    params: &str,
    surface: &str,
    debug: bool,
) -> wgpu::ComputePipeline {
    let src = compose_material_shader(MATERIAL_COMPUTE_FRAME, params, surface, debug);
    let module = device.create_shader_module(wgpu::ShaderModuleDescriptor {
        label: Some(if debug {
            "material_compute_shader_debug"
        } else {
            "material_compute_shader"
        }),
        source: wgpu::ShaderSource::Wgsl(src.into()),
    });
    device.create_compute_pipeline(&wgpu::ComputePipelineDescriptor {
        label: Some("compute_shading_pipeline"),
        layout: Some(layout),
        module: &module,
        entry_point: Some("cs_shade_tile"),
        compilation_options: Default::default(),
        cache: None,
    })
}

pub(super) struct ComputeShading {
    /// Bind groups kept between frames (#1869).
    pub(crate) kept: kooch_core::gpu::KeptGroups,
    pipeline: wgpu::ComputePipeline,
    /// The same pipeline with the debug views concatenated in (#743). Built on the frame somebody
    /// first opens one, for the reasons `MaterialTwoPass` documents at length: a shipped game
    /// compiles neither this nor a byte of what is inside it.
    pipeline_debug: std::sync::OnceLock<wgpu::ComputePipeline>,
    layout: wgpu::PipelineLayout,
    /// Materials with a `.shader` of their own (#1157).
    custom: ShaderPipelines<wgpu::ComputePipeline>,
    bins: TileBins,
    frame_bgl: wgpu::BindGroupLayout,
    materials_bgl: wgpu::BindGroupLayout,
    scene_bgl: wgpu::BindGroupLayout,
    camera_buffer: wgpu::Buffer,
    screen_buffer: wgpu::Buffer,
    screen_stride: u64,
    contact_buffer: wgpu::Buffer,
}

impl ComputeShading {
    pub(super) fn new(device: &wgpu::Device, meshlet_bgl: &wgpu::BindGroupLayout) -> Self {
        let storage_read = |binding: u32| wgpu::BindGroupLayoutEntry {
            binding,
            visibility: wgpu::ShaderStages::COMPUTE,
            ty: wgpu::BindingType::Buffer {
                ty: wgpu::BufferBindingType::Storage { read_only: true },
                has_dynamic_offset: false,
                min_binding_size: None,
            },
            count: None,
        };
        let uniform = |binding: u32, dynamic: bool, min: u64| wgpu::BindGroupLayoutEntry {
            binding,
            visibility: wgpu::ShaderStages::COMPUTE,
            ty: wgpu::BindingType::Buffer {
                ty: wgpu::BufferBindingType::Uniform,
                has_dynamic_offset: dynamic,
                min_binding_size: std::num::NonZeroU64::new(min),
            },
            count: None,
        };

        // Group 0: vbuf(read) + camera + dynamic-offset screen + the
        // contact-shadow pair + the shading target.
        let frame_bgl = device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
            label: Some("compute_shading_frame_bgl"),
            entries: &[
                wgpu::BindGroupLayoutEntry {
                    binding: 0,
                    visibility: wgpu::ShaderStages::COMPUTE,
                    ty: wgpu::BindingType::StorageTexture {
                        access: wgpu::StorageTextureAccess::ReadOnly,
                        format: VBUF64_FORMAT,
                        view_dimension: wgpu::TextureViewDimension::D2,
                    },
                    count: None,
                },
                uniform(1, false, 64),
                uniform(2, true, std::mem::size_of::<ScreenUbo>() as u64),
                uniform(
                    MATERIAL_PASS_CONTACT_UBO_BINDING,
                    false,
                    std::mem::size_of::<ContactShadowUbo>() as u64,
                ),
                wgpu::BindGroupLayoutEntry {
                    binding: MATERIAL_PASS_CONTACT_DEPTH_BINDING,
                    visibility: wgpu::ShaderStages::COMPUTE,
                    ty: wgpu::BindingType::Texture {
                        sample_type: wgpu::TextureSampleType::Depth,
                        view_dimension: wgpu::TextureViewDimension::D2,
                        multisampled: false,
                    },
                    count: None,
                },
                wgpu::BindGroupLayoutEntry {
                    binding: COLOR_OUT_BINDING,
                    visibility: wgpu::ShaderStages::COMPUTE,
                    ty: wgpu::BindingType::StorageTexture {
                        access: wgpu::StorageTextureAccess::WriteOnly,
                        // Linear radiance, not a picture (#732). The
                        // tonemap is a pass of its own so TAA can sit
                        // between the two.
                        format: HDR_COLOR_FORMAT,
                        view_dimension: wgpu::TextureViewDimension::D2,
                    },
                    count: None,
                },
                wgpu::BindGroupLayoutEntry {
                    binding: SHADED_IDS_BINDING,
                    visibility: wgpu::ShaderStages::COMPUTE,
                    ty: wgpu::BindingType::StorageTexture {
                        access: wgpu::StorageTextureAccess::WriteOnly,
                        format: SHADED_ID_FORMAT,
                        view_dimension: wgpu::TextureViewDimension::D2,
                    },
                    count: None,
                },
                storage_read(TILE_BINS_BINDING),
                wgpu::BindGroupLayoutEntry {
                    binding: ALBEDO_OUT_BINDING,
                    visibility: wgpu::ShaderStages::COMPUTE,
                    ty: wgpu::BindingType::StorageTexture {
                        access: wgpu::StorageTextureAccess::WriteOnly,
                        format: super::ALBEDO_FORMAT,
                        view_dimension: wgpu::TextureViewDimension::D2,
                    },
                    count: None,
                },
            ],
        });
        let materials_bgl = device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
            label: Some("compute_shading_materials_bgl"),
            entries: &[storage_read(0), storage_read(1)],
        });
        let scene_bgl = device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
            label: Some("compute_shading_scene_bgl"),
            entries: &[storage_read(0), storage_read(1)],
        });
        let texture_bgl = MaterialTexturePool::bind_group_layout(device);
        let lights_bgl = kooch_lighting::GpuLights::bind_group_layout(device);

        let layout = device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
            label: Some("compute_shading_layout"),
            bind_group_layouts: &[
                Some(&frame_bgl),
                Some(meshlet_bgl),
                Some(&materials_bgl),
                Some(&scene_bgl),
                Some(&texture_bgl),
                Some(&lights_bgl),
            ],
            immediate_size: 0,
        });
        let default = crate::material::Shader::default_surface();
        let pipeline = build_pipeline(
            device,
            &layout,
            &default.params_wgsl(),
            &default.source,
            false,
        );

        let align = device.limits().min_uniform_buffer_offset_alignment as u64;
        let screen_stride = align.max(std::mem::size_of::<ScreenUbo>() as u64);
        let camera_buffer = device.create_buffer(&wgpu::BufferDescriptor {
            label: Some("compute_shading_camera_ubo"),
            size: std::mem::size_of::<CameraUbo>() as u64,
            usage: wgpu::BufferUsages::UNIFORM | wgpu::BufferUsages::COPY_DST,
            mapped_at_creation: false,
        });
        let screen_buffer = device.create_buffer(&wgpu::BufferDescriptor {
            label: Some("compute_shading_screen_ubo"),
            size: screen_stride * MAX_SHADING_SLOTS as u64,
            usage: wgpu::BufferUsages::UNIFORM | wgpu::BufferUsages::COPY_DST,
            mapped_at_creation: false,
        });
        let contact_buffer = device.create_buffer(&wgpu::BufferDescriptor {
            label: Some("compute_shading_contact_shadow_ubo"),
            size: std::mem::size_of::<ContactShadowUbo>() as u64,
            usage: wgpu::BufferUsages::UNIFORM | wgpu::BufferUsages::COPY_DST,
            mapped_at_creation: false,
        });

        Self {
            kept: Default::default(),
            pipeline,
            pipeline_debug: std::sync::OnceLock::new(),
            layout,
            custom: ShaderPipelines::new(super::shader_cache::OPAQUE),
            bins: TileBins::new(device),
            frame_bgl,
            materials_bgl,
            scene_bgl,
            camera_buffer,
            screen_buffer,
            screen_stride,
            contact_buffer,
        }
    }

    fn pipeline_for(&self, device: &wgpu::Device, debug_mode: u32) -> &wgpu::ComputePipeline {
        if debug_mode == 0 {
            return &self.pipeline;
        }
        self.pipeline_debug.get_or_init(|| {
            let default = crate::material::Shader::default_surface();
            build_pipeline(
                device,
                &self.layout,
                &default.params_wgsl(),
                &default.source,
                true,
            )
        })
    }

    /// One indirect dispatch per shading slot, over the 16x16 tiles that slot covers.
    #[allow(clippy::too_many_arguments)]
    pub(super) fn shade(
        &self,
        device: &wgpu::Device,
        queue: &wgpu::Queue,
        encoder: &mut wgpu::CommandEncoder,
        vbuf_view: &wgpu::TextureView,
        depth_sample_view: &wgpu::TextureView,
        color_view: &wgpu::TextureView,
        ids_view: &wgpu::TextureView,
        albedo_view: &wgpu::TextureView,
        meshlet_bg: &wgpu::BindGroup,
        cull: &MeshletCull,
        scene: &MeshletScene,
        material_pipeline: &MaterialPipeline,
        lights_bg: &wgpu::BindGroup,
        view_proj: glam::Mat4,
        contact: &ContactShadowUbo,
        screen_size: (u32, u32),
        rate: ShadingRate,
        // `exp2(mip_bias)`; see `ScreenUbo::mip_bias_scale` (#881).
        mip_bias_scale: f32,
        // Seconds since the engine started, for a surface that moves (#1159).
        time: f32,
        debug_mode: u32,
        // One scope per material, inside the shading pass (#1159).
        scopes: Option<&kooch_core::gpu::GpuScopes>,
        parent: Option<&kooch_core::gpu::GpuQuery>,
    ) {
        let pipeline = self.pipeline_for(device, debug_mode);

        queue.write_buffer(
            &self.camera_buffer,
            0,
            bytes_of(&CameraUbo {
                view_proj: view_proj.to_cols_array_2d(),
            }),
        );
        queue.write_buffer(&self.contact_buffer, 0, bytes_of(contact));
        let slots = material_pipeline.shading_slots();
        debug_assert!(
            slots.end <= MAX_SHADING_SLOTS,
            "shading slot count exceeds MAX_SHADING_SLOTS",
        );
        // `KOOCH_SHADING_PAD`, applied here so the loop below writes a
        // `ScreenUbo` for the padded slots too. Zero unless a
        // measurement run asked for it (#885).
        let slots = super::shading_pad::padded_slots(slots, MAX_SHADING_SLOTS);
        for slot in slots.clone() {
            queue.write_buffer(
                &self.screen_buffer,
                slot as u64 * self.screen_stride,
                bytes_of(&ScreenUbo {
                    size: [screen_size.0, screen_size.1],
                    material_id: slot,
                    debug_mode,
                    shading_rate: rate.factor(),
                    mip_bias_scale,
                    time,
                    _pad: [0; 1],
                }),
            );
        }

        // The background. A dispatch writes only the pixels it owns, so without this the previous
        // frame's colour survives wherever nothing is drawn — and the blit composes this target
        // over the sky expecting alpha to say what was covered.
        encoder.begin_render_pass(&wgpu::RenderPassDescriptor {
            label: Some("compute_shading_clear"),
            color_attachments: &[Some(wgpu::RenderPassColorAttachment {
                view: color_view,
                depth_slice: None,
                resolve_target: None,
                ops: wgpu::Operations {
                    load: wgpu::LoadOp::Clear(wgpu::Color::TRANSPARENT),
                    store: wgpu::StoreOp::Store,
                },
            })],
            depth_stencil_attachment: None,
            timestamp_writes: None,
            occlusion_query_set: None,
            multiview_mask: None,
        });

        // The dispatch covers the shaded target, not the screen: at half
        // rate that is a quarter of the threads, which is the entire
        // point of #825.
        let shaded_size = rate.target_size(screen_size);
        let tiles = (
            shaded_size.0.div_ceil(SHADING_TILE_SIZE),
            shaded_size.1.div_ceil(SHADING_TILE_SIZE),
        );
        let binned = self.bins.bin(
            device,
            queue,
            encoder,
            vbuf_view,
            cull.visible_meshlets_buffer(),
            scene.instance_buffer(),
            screen_size,
            tiles,
            rate.factor(),
            slots.end,
            scopes,
            parent,
        );

        let frame_bg =
            self.kept.get(
                device,
                &wgpu::BindGroupDescriptor {
                    label: Some("compute_shading_frame_bg"),
                    layout: &self.frame_bgl,
                    entries: &[
                        wgpu::BindGroupEntry {
                            binding: 0,
                            resource: wgpu::BindingResource::TextureView(vbuf_view),
                        },
                        wgpu::BindGroupEntry {
                            binding: 1,
                            resource: self.camera_buffer.as_entire_binding(),
                        },
                        wgpu::BindGroupEntry {
                            binding: 2,
                            resource: wgpu::BindingResource::Buffer(wgpu::BufferBinding {
                                buffer: &self.screen_buffer,
                                offset: 0,
                                size: std::num::NonZeroU64::new(
                                    std::mem::size_of::<ScreenUbo>() as u64
                                ),
                            }),
                        },
                        wgpu::BindGroupEntry {
                            binding: MATERIAL_PASS_CONTACT_UBO_BINDING,
                            resource: self.contact_buffer.as_entire_binding(),
                        },
                        wgpu::BindGroupEntry {
                            binding: MATERIAL_PASS_CONTACT_DEPTH_BINDING,
                            resource: wgpu::BindingResource::TextureView(depth_sample_view),
                        },
                        wgpu::BindGroupEntry {
                            binding: COLOR_OUT_BINDING,
                            resource: wgpu::BindingResource::TextureView(color_view),
                        },
                        wgpu::BindGroupEntry {
                            binding: SHADED_IDS_BINDING,
                            resource: wgpu::BindingResource::TextureView(ids_view),
                        },
                        wgpu::BindGroupEntry {
                            binding: TILE_BINS_BINDING,
                            resource: binned.bins.as_entire_binding(),
                        },
                        wgpu::BindGroupEntry {
                            binding: ALBEDO_OUT_BINDING,
                            resource: wgpu::BindingResource::TextureView(albedo_view),
                        },
                    ],
                },
            );
        let materials_bg = self.kept.get(
            device,
            &wgpu::BindGroupDescriptor {
                label: Some("compute_shading_materials_bg"),
                layout: &self.materials_bgl,
                entries: &[
                    wgpu::BindGroupEntry {
                        binding: 0,
                        resource: material_pipeline.pool().buffer().as_entire_binding(),
                    },
                    wgpu::BindGroupEntry {
                        binding: 1,
                        resource: material_pipeline.pool().values().as_entire_binding(),
                    },
                ],
            },
        );
        let scene_bg = self.kept.get(
            device,
            &wgpu::BindGroupDescriptor {
                label: Some("compute_shading_scene_bg"),
                layout: &self.scene_bgl,
                entries: &[
                    wgpu::BindGroupEntry {
                        binding: 0,
                        resource: cull.visible_meshlets_buffer().as_entire_binding(),
                    },
                    wgpu::BindGroupEntry {
                        binding: 1,
                        resource: scene.instance_buffer().as_entire_binding(),
                    },
                ],
            },
        );

        let texture_pool = material_pipeline.texture_pool();
        let mut pass = encoder.begin_compute_pass(&wgpu::ComputePassDescriptor {
            label: Some("compute_shading_pass"),
            timestamp_writes: None,
        });
        pass.set_bind_group(1, meshlet_bg, &[]);
        pass.set_bind_group(2, &materials_bg, &[]);
        pass.set_bind_group(3, &scene_bg, &[]);
        pass.set_bind_group(5, lights_bg, &[]);
        for slot in slots {
            let refs = material_pipeline.slot_texture_refs(slot);
            let texture_bg = texture_pool.material_bind_group(device, slot, &refs);
            let offset = (slot as u64 * self.screen_stride) as u32;
            pass.set_bind_group(0, &frame_bg, &[offset]);
            pass.set_bind_group(4, &texture_bg, &[]);
            let custom = material_pipeline
                .slot_surface(slot)
                .and_then(|(guid, surface)| {
                    self.custom.get(guid, surface, debug_mode != 0, |surface| {
                        build_pipeline(
                            device,
                            &self.layout,
                            &surface.params_wgsl,
                            &surface.source,
                            debug_mode != 0,
                        )
                    })
                });
            pass.set_pipeline(custom.as_ref().unwrap_or(pipeline));
            let shader = material_pipeline.slot_surface(slot).map(|(guid, _)| guid);
            let query =
                scopes.map(|s| s.begin_in(crate::meshlet::shader_scope(shader), &mut pass, parent));
            // Only the tiles this material covers (#1157).
            pass.dispatch_indirect_counted(&binned.args, u64::from(slot) * 12);
            if let (Some(scopes), Some(query)) = (scopes, query) {
                scopes.end_in(&mut pass, query);
            }
        }
    }
}

#[cfg(test)]
mod tests;

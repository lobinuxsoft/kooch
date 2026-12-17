//! Bevy's `render_sky` node, plus the shells of the planets the camera is not inside (#248): one
//! render pass that lays every atmosphere over the HDR target, far to near, before the temporal
//! resolve and the tonemap.

use kooch_core::gpu::count::CountedRender as _;

use super::luts::{AtmosphereFrame, AtmosphereLuts, COMMON, read_entry};
use super::medium::ScatteringMedium;
use super::uniforms::AtmosphereSettings;

pub(super) const SCREEN: &str = include_str!("../../shaders/atmosphere_screen.wgsl");
pub(super) const RENDER_SKY: &str = include_str!("../../shaders/atmosphere_render_sky.wgsl");
pub(super) const SHELL: &str = include_str!("../../shaders/atmosphere_shell.wgsl");

/// The scene depth, where the LUT passes bind their output.
pub(super) const DEPTH: u32 = 13;

/// Every LUT and medium binding: the raymarched method reads all of them.
pub(super) const RENDER_SKY_READS: &[u32] = &[0, 1, 2, 3, 4, 5, 6, 7, 8, 9, 10, 11, 12];
pub(super) const SHELL_READS: &[u32] = &[0, 1, 3, 4, 5, 6, 7, 8, 9, 12];

struct Layer {
    pipeline: wgpu::RenderPipeline,
    layout: wgpu::BindGroupLayout,
    reads: &'static [u32],
}

/// The LUTs and the passes that read them, for one view.
pub struct AtmosphereSky {
    luts: AtmosphereLuts,
    backdrop: wgpu::RenderPipeline,
    sky: Layer,
    shell: Layer,
}

/// Premultiplied over, as the present blit composes: what is behind keeps `1 - alpha` of itself,
/// which each layer writes as its mean transmittance.
const OVER: wgpu::BlendComponent = wgpu::BlendComponent {
    src_factor: wgpu::BlendFactor::One,
    dst_factor: wgpu::BlendFactor::OneMinusSrcAlpha,
    operation: wgpu::BlendOperation::Add,
};

fn raster(
    device: &wgpu::Device,
    module: &wgpu::ShaderModule,
    entry: &str,
    layout: Option<&wgpu::BindGroupLayout>,
    target: wgpu::ColorTargetState,
) -> wgpu::RenderPipeline {
    let pipeline_layout = device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
        label: Some("atmosphere"),
        bind_group_layouts: &[layout],
        immediate_size: 0,
    });
    device.create_render_pipeline(&wgpu::RenderPipelineDescriptor {
        label: Some("atmosphere"),
        layout: Some(&pipeline_layout),
        vertex: wgpu::VertexState {
            module,
            entry_point: Some("vs_fullscreen"),
            buffers: &[],
            compilation_options: Default::default(),
        },
        fragment: Some(wgpu::FragmentState {
            module,
            entry_point: Some(entry),
            targets: &[Some(target)],
            compilation_options: Default::default(),
        }),
        primitive: wgpu::PrimitiveState::default(),
        depth_stencil: None,
        multisample: wgpu::MultisampleState::default(),
        multiview_mask: None,
        cache: None,
    })
}

fn layer(
    device: &wgpu::Device,
    source: &str,
    reads: &'static [u32],
    label: &str,
    format: wgpu::TextureFormat,
) -> (Layer, wgpu::ShaderModule) {
    let mut entries: Vec<wgpu::BindGroupLayoutEntry> = reads
        .iter()
        .map(|&b| read_entry(b, wgpu::ShaderStages::FRAGMENT))
        .collect();
    entries.push(wgpu::BindGroupLayoutEntry {
        binding: DEPTH,
        visibility: wgpu::ShaderStages::FRAGMENT,
        ty: wgpu::BindingType::Texture {
            sample_type: wgpu::TextureSampleType::Depth,
            view_dimension: wgpu::TextureViewDimension::D2,
            multisampled: false,
        },
        count: None,
    });
    let layout = device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
        label: Some(label),
        entries: &entries,
    });
    let module = device.create_shader_module(wgpu::ShaderModuleDescriptor {
        label: Some(label),
        source: wgpu::ShaderSource::Wgsl(format!("{COMMON}\n{SCREEN}\n{source}").into()),
    });
    let target = wgpu::ColorTargetState {
        format,
        blend: Some(wgpu::BlendState {
            color: OVER,
            alpha: OVER,
        }),
        write_mask: wgpu::ColorWrites::ALL,
    };
    let pipeline = raster(device, &module, "main", Some(&layout), target);
    (
        Layer {
            pipeline,
            layout,
            reads,
        },
        module,
    )
}

impl AtmosphereSky {
    pub fn new(device: &wgpu::Device, queue: &wgpu::Queue, format: wgpu::TextureFormat) -> Self {
        let luts = AtmosphereLuts::new(
            device,
            queue,
            AtmosphereSettings::default(),
            &ScatteringMedium::default(),
        );
        let (sky, module) = layer(
            device,
            RENDER_SKY,
            RENDER_SKY_READS,
            "atmosphere_render_sky",
            format,
        );
        let (shell, _) = layer(device, SHELL, SHELL_READS, "atmosphere_shell", format);
        let backdrop = raster(
            device,
            &module,
            "backdrop",
            None,
            wgpu::ColorTargetState {
                format,
                blend: None,
                write_mask: wgpu::ColorWrites::ALPHA,
            },
        );
        Self {
            luts,
            backdrop,
            sky,
            shell,
        }
    }

    /// Rebuilds the LUTs and draws every atmosphere over `target`, which must hold the frame's
    /// opaque radiance with the empty sky at zero. `depth` is the reversed-Z depth of the same
    /// `size`. Returns whether the primary drew the sky.
    #[allow(clippy::too_many_arguments)]
    pub fn draw(
        &mut self,
        device: &wgpu::Device,
        queue: &wgpu::Queue,
        encoder: &mut wgpu::CommandEncoder,
        frame: &AtmosphereFrame,
        depth: &wgpu::TextureView,
        target: &wgpu::TextureView,
        (width, height): (u32, u32),
    ) -> bool {
        let slots = self.luts.record(device, queue, encoder, frame);
        let group = |layer: &Layer, slot: usize| {
            let planet = self.luts.planet(slot)?;
            let mut entries: Vec<wgpu::BindGroupEntry> = layer
                .reads
                .iter()
                .filter_map(|&binding| {
                    self.luts
                        .reads(planet, binding)
                        .map(|resource| wgpu::BindGroupEntry { binding, resource })
                })
                .collect();
            entries.push(wgpu::BindGroupEntry {
                binding: DEPTH,
                resource: wgpu::BindingResource::TextureView(depth),
            });
            Some(device.create_bind_group(&wgpu::BindGroupDescriptor {
                label: Some("atmosphere"),
                layout: &layer.layout,
                entries: &entries,
            }))
        };
        let shells: Vec<(wgpu::BindGroup, [u32; 4])> = slots
            .shells
            .iter()
            .zip(&frame.shells)
            .filter_map(|(&slot, shell)| {
                let rect = scissor(shell.bounds, width, height)?;
                Some((group(&self.shell, slot)?, rect))
            })
            .collect();
        let sky = slots.primary.and_then(|slot| group(&self.sky, slot));

        let mut pass = encoder.begin_render_pass(&wgpu::RenderPassDescriptor {
            label: Some("atmosphere"),
            color_attachments: &[Some(wgpu::RenderPassColorAttachment {
                view: target,
                depth_slice: None,
                resolve_target: None,
                ops: wgpu::Operations {
                    load: wgpu::LoadOp::Load,
                    store: wgpu::StoreOp::Store,
                },
            })],
            depth_stencil_attachment: None,
            timestamp_writes: None,
            occlusion_query_set: None,
            multiview_mask: None,
        });
        if sky.is_some() {
            pass.set_pipeline(&self.backdrop);
            pass.draw_counted(0..3, 0..1);
        }
        pass.set_pipeline(&self.shell.pipeline);
        for (group, [x, y, w, h]) in &shells {
            pass.set_scissor_rect(*x, *y, *w, *h);
            pass.set_bind_group(0, group, &[]);
            pass.draw_counted(0..3, 0..1);
        }
        let Some(sky) = sky else {
            return false;
        };
        pass.set_scissor_rect(0, 0, width, height);
        pass.set_pipeline(&self.sky.pipeline);
        pass.set_bind_group(0, &sky, &[]);
        pass.draw_counted(0..3, 0..1);
        true
    }
}

/// `bounds` in uv, as pixels `[x, y, width, height]`; `None` when nothing of it is on screen.
fn scissor([u0, v0, u1, v1]: [f32; 4], width: u32, height: u32) -> Option<[u32; 4]> {
    if u1 < 0.0 || v1 < 0.0 || u0 > 1.0 || v0 > 1.0 {
        return None;
    }
    let px = |u: f32, size: u32| (u.clamp(0.0, 1.0) * size as f32) as u32;
    let (x0, y0) = (px(u0, width), px(v0, height));
    let x1 = (px(u1, width) + 1).min(width);
    let y1 = (px(v1, height) + 1).min(height);
    (x1 > x0 && y1 > y0).then_some([x0, y0, x1 - x0, y1 - y0])
}

//! Bevy's `render_sky` node: one fullscreen pass that lays the sky behind the scene and the aerial
//! perspective over it, straight into the HDR target before the temporal resolve and the tonemap.

use kooch_core::gpu::count::CountedRender as _;

use super::luts::{AtmosphereFrame, AtmosphereLuts, COMMON, read_entry};
use super::medium::ScatteringMedium;
use super::uniforms::AtmosphereSettings;

pub(super) const RENDER_SKY: &str = include_str!("../../shaders/atmosphere_render_sky.wgsl");

/// Every LUT and medium binding: the raymarched method reads all of them.
/// The scene depth, where the LUT passes bind their output.
pub(super) const DEPTH: u32 = 13;

pub(super) const RENDER_SKY_READS: &[u32] = &[0, 1, 2, 3, 4, 5, 6, 7, 8, 9, 10, 11, 12];

/// The LUTs and the pass that reads them, for one view.
pub struct AtmosphereSky {
    luts: AtmosphereLuts,
    pipeline: wgpu::RenderPipeline,
    layout: wgpu::BindGroupLayout,
}

impl AtmosphereSky {
    pub fn new(device: &wgpu::Device, queue: &wgpu::Queue, target: wgpu::TextureFormat) -> Self {
        let luts = AtmosphereLuts::new(
            device,
            queue,
            AtmosphereSettings::default(),
            &ScatteringMedium::default(),
        );
        let mut entries: Vec<wgpu::BindGroupLayoutEntry> = RENDER_SKY_READS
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
            label: Some("atmosphere_render_sky"),
            entries: &entries,
        });
        let module = device.create_shader_module(wgpu::ShaderModuleDescriptor {
            label: Some("atmosphere_render_sky"),
            source: wgpu::ShaderSource::Wgsl(format!("{COMMON}\n{RENDER_SKY}").into()),
        });
        let pipeline_layout = device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
            label: Some("atmosphere_render_sky"),
            bind_group_layouts: &[Some(&layout)],
            immediate_size: 0,
        });
        // Bevy's non-dual-source blend: radiance + target × transmittance. Alpha keeps the larger,
        // so geometry stays opaque and the sky (alpha 1) is covered for the present blit.
        let blend = wgpu::BlendState {
            color: wgpu::BlendComponent {
                src_factor: wgpu::BlendFactor::One,
                dst_factor: wgpu::BlendFactor::SrcAlpha,
                operation: wgpu::BlendOperation::Add,
            },
            alpha: wgpu::BlendComponent {
                src_factor: wgpu::BlendFactor::One,
                dst_factor: wgpu::BlendFactor::One,
                operation: wgpu::BlendOperation::Max,
            },
        };
        let pipeline = device.create_render_pipeline(&wgpu::RenderPipelineDescriptor {
            label: Some("atmosphere_render_sky"),
            layout: Some(&pipeline_layout),
            vertex: wgpu::VertexState {
                module: &module,
                entry_point: Some("vs_fullscreen"),
                buffers: &[],
                compilation_options: Default::default(),
            },
            fragment: Some(wgpu::FragmentState {
                module: &module,
                entry_point: Some("main"),
                targets: &[Some(wgpu::ColorTargetState {
                    format: target,
                    blend: Some(blend),
                    write_mask: wgpu::ColorWrites::ALL,
                })],
                compilation_options: Default::default(),
            }),
            primitive: wgpu::PrimitiveState::default(),
            depth_stencil: None,
            multisample: wgpu::MultisampleState::default(),
            multiview_mask: None,
            cache: None,
        });
        Self {
            luts,
            pipeline,
            layout,
        }
    }

    /// Rebuilds the LUTs, then draws over `target`, which must already hold the frame's opaque
    /// radiance with the sky cleared to zero. `depth` is the reversed-Z depth of the same size.
    pub fn draw(
        &self,
        device: &wgpu::Device,
        queue: &wgpu::Queue,
        encoder: &mut wgpu::CommandEncoder,
        frame: &AtmosphereFrame,
        depth: &wgpu::TextureView,
        target: &wgpu::TextureView,
    ) {
        let luts = &self.luts;
        luts.record(device, queue, encoder, frame);
        let mut entries: Vec<wgpu::BindGroupEntry> = RENDER_SKY_READS
            .iter()
            .filter_map(|&binding| {
                luts.reads(binding)
                    .map(|resource| wgpu::BindGroupEntry { binding, resource })
            })
            .collect();
        entries.push(wgpu::BindGroupEntry {
            binding: DEPTH,
            resource: wgpu::BindingResource::TextureView(depth),
        });
        let group = device.create_bind_group(&wgpu::BindGroupDescriptor {
            label: Some("atmosphere_render_sky"),
            layout: &self.layout,
            entries: &entries,
        });
        let mut pass = encoder.begin_render_pass(&wgpu::RenderPassDescriptor {
            label: Some("atmosphere_render_sky"),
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
        pass.set_pipeline(&self.pipeline);
        pass.set_bind_group(0, &group, &[]);
        pass.draw_counted(0..3, 0..1);
    }
}

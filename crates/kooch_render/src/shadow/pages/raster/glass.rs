//! The glass atlas (#2134): per page texel, the optical depth of the panes in front of its opaque
//! depth, so a transparent caster's shadow fades with its opacity instead of dithering.

use super::*;
use kooch_core::gpu::count::CountedRender as _;

pub(super) const GLASS_FORMAT: wgpu::TextureFormat = wgpu::TextureFormat::R8Unorm;

const ADD: wgpu::BlendComponent = wgpu::BlendComponent {
    src_factor: wgpu::BlendFactor::One,
    dst_factor: wgpu::BlendFactor::One,
    operation: wgpu::BlendOperation::Add,
};

/// Additive optical depth, so the panes need no sort.
pub(super) const GLASS_TARGET: [Option<wgpu::ColorTargetState>; 1] =
    [Some(wgpu::ColorTargetState {
        format: GLASS_FORMAT,
        blend: Some(wgpu::BlendState {
            color: ADD,
            alpha: ADD,
        }),
        write_mask: wgpu::ColorWrites::RED,
    })];

/// The page depth test. Panes test against the opaque depth without writing it, so only glass in
/// front of the nearest opaque caster counts.
pub(super) fn depth_state(write: bool) -> wgpu::DepthStencilState {
    wgpu::DepthStencilState {
        format: PAGE_DEPTH_FORMAT,
        depth_write_enabled: Some(write),
        // Reversed-Z, like every other depth test in the engine.
        depth_compare: Some(wgpu::CompareFunction::Greater),
        stencil: wgpu::StencilState::default(),
        bias: wgpu::DepthBiasState::default(),
    }
}

pub(super) struct PageGlass {
    texture: wgpu::Texture,
    view: wgpu::TextureView,
    layers: Vec<wgpu::TextureView>,
    /// The panes over the opaque depth, instanced.
    draw: wgpu::RenderPipeline,
    /// One quad per dirty page back to no glass, as `page_clear` does for depth.
    clear: wgpu::RenderPipeline,
}

impl PageGlass {
    pub(super) fn new(
        device: &wgpu::Device,
        texture: wgpu::Texture,
        module: &wgpu::ShaderModule,
        layouts: (&wgpu::PipelineLayout, &wgpu::PipelineLayout),
        clip: (bool, bool),
    ) -> Self {
        let (view, layers) = layer_views(&texture);
        let (alpha_layout, clear_layout) = layouts;
        let clear = device.create_render_pipeline(&wgpu::RenderPipelineDescriptor {
            label: Some("page_glass_clear"),
            layout: Some(clear_layout),
            vertex: wgpu::VertexState {
                module,
                entry_point: Some("vs_page_clear"),
                buffers: &[],
                compilation_options: Default::default(),
            },
            fragment: Some(wgpu::FragmentState {
                module,
                entry_point: Some("fs_page_glass_clear"),
                targets: &[Some(wgpu::ColorTargetState {
                    format: GLASS_FORMAT,
                    blend: None,
                    write_mask: wgpu::ColorWrites::RED,
                })],
                compilation_options: Default::default(),
            }),
            primitive: wgpu::PrimitiveState {
                topology: wgpu::PrimitiveTopology::TriangleStrip,
                cull_mode: None,
                ..Default::default()
            },
            depth_stencil: Some(wgpu::DepthStencilState {
                depth_compare: Some(wgpu::CompareFunction::Always),
                ..depth_state(false)
            }),
            multisample: wgpu::MultisampleState::default(),
            multiview_mask: None,
            cache: None,
        });
        Self {
            draw: alpha::depth_alpha(device, module, alpha_layout, clip, true),
            texture,
            view,
            layers,
            clear,
        }
    }
}

impl PageRasterizer {
    /// The glass atlas, layered like [`Self::atlas`].
    pub fn glass(&self) -> &wgpu::TextureView {
        &self.glass.view
    }

    pub(super) fn glass_bytes(&self) -> u64 {
        kooch_core::gpu::texture_bytes(&self.glass.texture)
    }

    /// After the depth pass: the dirty pages' glass cleared, then the panes in front of the opaque
    /// depth added. 🔴 The clear runs with no pane too, or a page keeps glass that left.
    pub(super) fn record_glass(
        &self,
        encoder: &mut wgpu::CommandEncoder,
        bound: &Bound,
        view: u32,
        meshlet_bg: &wgpu::BindGroup,
        alpha: Option<&wgpu::BindGroup>,
    ) {
        for layer in 0..self.pool.layers() {
            let layer_offset = self.layer_span(self.uniform_of(view, layer)).0 as u32;
            let mut pass = encoder.begin_render_pass(&wgpu::RenderPassDescriptor {
                label: Some("shadow pages: glass"),
                color_attachments: &[Some(wgpu::RenderPassColorAttachment {
                    view: &self.glass.layers[layer as usize],
                    depth_slice: None,
                    resolve_target: None,
                    ops: wgpu::Operations {
                        load: wgpu::LoadOp::Load,
                        store: wgpu::StoreOp::Store,
                    },
                })],
                // Read-only: the panes test against the opaque depth the pass above wrote.
                depth_stencil_attachment: Some(wgpu::RenderPassDepthStencilAttachment {
                    view: &self.layers[layer as usize],
                    depth_ops: None,
                    stencil_ops: None,
                }),
                timestamp_writes: None,
                occlusion_query_set: None,
                multiview_mask: None,
            });
            pass.set_pipeline(&self.glass.clear);
            pass.set_bind_group(0, &bound.clear, &[layer_offset]);
            pass.draw_indirect_counted(&self.draw_args, 16);
            let Some(alpha) = alpha else {
                continue;
            };
            pass.set_bind_group(0, &bound.depth, &[layer_offset]);
            pass.set_bind_group(1, meshlet_bg, &[]);
            pass.set_bind_group(2, &bound.instances, &[]);
            pass.set_bind_group(3, alpha, &[]);
            match self.mesh.as_ref().filter(|m| m.on) {
                Some(mesh) => {
                    pass.set_pipeline(&mesh.glass);
                    pass.set_bind_group(4, &mesh.args, &[]);
                    pass.draw_tasks_indirect_counted(&self.draw_args, mesh::MESH_ARGS);
                }
                None => {
                    pass.set_pipeline(&self.glass.draw);
                    pass.draw_indirect_counted(&self.draw_args, 0);
                }
            }
        }
    }
}

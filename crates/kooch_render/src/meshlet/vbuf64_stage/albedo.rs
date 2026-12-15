//! The shaded base colour of each pixel (#2158), which the GI's surfels learn their albedo from: an
//! off-screen ray hit then bounces the colour that was drawn there, whatever the material computes.

use crate::meshlet::render_stage::create_2d_attachment;

/// Linear base colour, alpha 1 where a pixel was shaded this frame and 0 where it was not.
pub(crate) const ALBEDO_FORMAT: wgpu::TextureFormat = wgpu::TextureFormat::Rgba8Unorm;

pub(super) struct AlbedoTarget {
    _texture: wgpu::Texture,
    view: wgpu::TextureView,
}

impl AlbedoTarget {
    pub(super) fn new(device: &wgpu::Device, size: (u32, u32)) -> Self {
        let (_texture, view) = create_2d_attachment(
            device,
            "shading_albedo",
            size,
            ALBEDO_FORMAT,
            wgpu::TextureUsages::STORAGE_BINDING
                | wgpu::TextureUsages::TEXTURE_BINDING
                | wgpu::TextureUsages::RENDER_ATTACHMENT,
        );
        Self { _texture, view }
    }

    pub(super) fn view(&self) -> &wgpu::TextureView {
        &self.view
    }

    /// Cleared every frame: half rate and the fragment path leave pixels unwritten, and a stale
    /// colour there would teach a surfel last frame's surface.
    pub(super) fn clear(&self, encoder: &mut wgpu::CommandEncoder) {
        encoder.begin_render_pass(&wgpu::RenderPassDescriptor {
            label: Some("shading_albedo_clear"),
            color_attachments: &[Some(wgpu::RenderPassColorAttachment {
                view: &self.view,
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
    }
}

//! One camera's occlusion targets, sized to its render size.

/// Mips of the depth the trace reads; the fourth is an eighth of the screen.
pub(super) const DEPTH_MIPS: u32 = 5;

/// One camera's targets; each camera keeps its own, since their sizes differ.
pub struct AoTargets {
    pub(super) size: (u32, u32),
    pub(super) depth: wgpu::TextureView,
    pub(super) depth_mips: [wgpu::TextureView; DEPTH_MIPS as usize],
    pub(super) noisy: wgpu::TextureView,
    pub(super) edges: wgpu::TextureView,
    pub(super) occlusion: wgpu::TextureView,
}

fn target(
    device: &wgpu::Device,
    label: &str,
    size: (u32, u32),
    format: wgpu::TextureFormat,
    mips: u32,
) -> wgpu::Texture {
    device.create_texture(&wgpu::TextureDescriptor {
        label: Some(label),
        size: wgpu::Extent3d {
            // Five mips need sixteen texels a side.
            width: size.0.max(16),
            height: size.1.max(16),
            depth_or_array_layers: 1,
        },
        mip_level_count: mips,
        sample_count: 1,
        dimension: wgpu::TextureDimension::D2,
        format,
        usage: wgpu::TextureUsages::STORAGE_BINDING | wgpu::TextureUsages::TEXTURE_BINDING,
        view_formats: &[],
    })
}

fn view(texture: &wgpu::Texture) -> wgpu::TextureView {
    texture.create_view(&wgpu::TextureViewDescriptor::default())
}

impl AoTargets {
    /// The occlusion the shading reads.
    pub fn occlusion(&self) -> &wgpu::TextureView {
        &self.occlusion
    }

    pub(super) fn new(device: &wgpu::Device, size: (u32, u32)) -> Self {
        let r32 = wgpu::TextureFormat::R32Float;
        let depth = target(device, "ao_depth", size, r32, DEPTH_MIPS);
        let depth_mips = std::array::from_fn(|mip| {
            depth.create_view(&wgpu::TextureViewDescriptor {
                base_mip_level: mip as u32,
                mip_level_count: Some(1),
                ..Default::default()
            })
        });
        Self {
            size,
            depth: view(&depth),
            depth_mips,
            noisy: view(&target(device, "ao_noisy", size, r32, 1)),
            edges: view(&target(
                device,
                "ao_edges",
                size,
                wgpu::TextureFormat::R32Uint,
                1,
            )),
            occlusion: view(&target(device, "ao_occlusion", size, r32, 1)),
        }
    }
}

//! The far field (#2026): camera-centred SDF cascades the sun's shadow marches past the clipmap's
//! reach. Owned here because shading reads it; whoever has the geometry (the terrain) fills it.
//!
//! Each cascade is addressed by ABSOLUTE texel, wrapped by a Repeat sampler, so the camera moving a
//! texel rewrites one slab instead of the whole volume.

use bytemuck::{Pod, Zeroable};

/// Cascades in the field. Mirrors `FAR_CASCADES` in `inti_pbr.wgsl`.
pub const FAR_CASCADES: usize = 3;
/// Texels along each side of a cascade.
pub const FAR_SIDE: u32 = 128;
/// Side of each cascade in metres: texels of 1, 4 and 16 km.
pub const FAR_EXTENTS: [f64; FAR_CASCADES] = [128_000.0, 512_000.0, 2_048_000.0];
/// The format of a cascade: distance in metres, a few metres of precision at a kilometre.
pub const FAR_FORMAT: wgpu::TextureFormat = wgpu::TextureFormat::R16Float;

/// One cascade as shading reads it.
#[repr(C)]
#[derive(Clone, Copy, Debug, Default, PartialEq, Pod, Zeroable)]
pub struct FarCascade {
    /// The window's lowest corner in render space (from the world origin).
    pub lo_render: [f32; 3],
    /// Metres a texel spans.
    pub texel: f32,
    /// The window's lowest texel, wrapped into `0..FAR_SIDE`: where it sits in the texture.
    pub wrap: [f32; 3],
    /// `1` once every texel of the window holds the current geometry.
    pub ready: u32,
}

/// The field's uniform. Mirrors `IntiFar` in `inti_pbr.wgsl`.
#[repr(C)]
#[derive(Clone, Copy, Debug, Default, PartialEq, Pod, Zeroable)]
pub struct FarUniform {
    pub cascades: [FarCascade; FAR_CASCADES],
    /// Cascades filled, `0` when nothing feeds the field.
    pub count: u32,
    /// The march's step cap.
    pub steps: u32,
    /// The penumbra's `k`: larger is harder.
    pub softness: f32,
    pub _pad: u32,
}

/// The cascades and their uniform, made by the producer and inserted as a resource; the renderer
/// binds them each frame through [`crate::GpuLights::bind_far_field`].
pub struct FarField {
    textures: [wgpu::Texture; FAR_CASCADES],
    views: [wgpu::TextureView; FAR_CASCADES],
    uniform: wgpu::Buffer,
}

impl FarField {
    pub fn new(device: &wgpu::Device) -> Self {
        let textures = std::array::from_fn(|_| {
            device.create_texture(&wgpu::TextureDescriptor {
                label: Some("inti_far_cascade"),
                size: wgpu::Extent3d {
                    width: FAR_SIDE,
                    height: FAR_SIDE,
                    depth_or_array_layers: FAR_SIDE,
                },
                mip_level_count: 1,
                sample_count: 1,
                dimension: wgpu::TextureDimension::D3,
                format: FAR_FORMAT,
                usage: wgpu::TextureUsages::TEXTURE_BINDING | wgpu::TextureUsages::STORAGE_BINDING,
                view_formats: &[],
            })
        });
        let views = std::array::from_fn(|i: usize| textures[i].create_view(&Default::default()));
        let uniform = device.create_buffer(&wgpu::BufferDescriptor {
            label: Some("inti_far_uniform"),
            size: std::mem::size_of::<FarUniform>() as u64,
            usage: wgpu::BufferUsages::UNIFORM | wgpu::BufferUsages::COPY_DST,
            mapped_at_creation: false,
        });
        Self {
            textures,
            views,
            uniform,
        }
    }

    /// Cascade `i`, as a storage target for the fill or a sampled view for shading.
    pub fn view(&self, i: usize) -> Option<&wgpu::TextureView> {
        self.views.get(i)
    }

    pub fn uniform(&self) -> &wgpu::Buffer {
        &self.uniform
    }

    pub fn write(&self, queue: &wgpu::Queue, uniform: &FarUniform) {
        queue.write_buffer(&self.uniform, 0, bytemuck::bytes_of(uniform));
    }

    /// GPU bytes the cascades hold.
    pub fn bytes(&self) -> u64 {
        self.textures.len() as u64 * u64::from(FAR_SIDE).pow(3) * 2
    }
}

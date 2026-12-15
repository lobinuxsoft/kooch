//! The GI field (#2158): camera-centred SDF cascades of the terrain that the surfels' rays march
//! off screen, one texture read a step instead of a walk down the terrain's octree. Lumen's global
//! distance field and Brixelizer's cascades, filled from the terrain's own block atlas.
//!
//! Each cascade is addressed by ABSOLUTE texel and wrapped by a Repeat sampler, so the camera moving
//! a texel rewrites one slab instead of the whole volume. Owned here because the GI reads it; the
//! terrain, which has the geometry, fills it.

use bytemuck::{Pod, Zeroable};

/// Cascades in the field. Mirrors `FIELD_CASCADES` in `gi_surfels_terrain.wgsl`.
pub const FIELD_CASCADES: usize = 4;
/// Texels along each side of a cascade.
pub const FIELD_SIDE: u32 = 128;
/// Each cascade is this many times as wide as the one inside it.
pub const FIELD_GROWTH: f64 = 4.0;
/// Distance in metres; a few centimetres of precision near the ground, where the march reads it.
pub const FIELD_FORMAT: wgpu::TextureFormat = wgpu::TextureFormat::R16Float;

/// One cascade as the march reads it.
#[repr(C)]
#[derive(Clone, Copy, Debug, Default, PartialEq, Pod, Zeroable)]
pub struct FieldCascade {
    /// The window's lowest corner in render space (from the world origin).
    pub lo_render: [f32; 3],
    /// Metres a texel spans.
    pub texel: f32,
    /// The window's lowest texel, wrapped into `0..FIELD_SIDE`: where it sits in the texture.
    pub wrap: [f32; 3],
    /// `1` once every texel of the window holds the terrain.
    pub ready: u32,
}

/// The field's uniform. Mirrors `GiField` in `gi_surfels_terrain.wgsl`.
#[repr(C)]
#[derive(Clone, Copy, Debug, Default, PartialEq, Pod, Zeroable)]
pub struct FieldUniform {
    pub cascades: [FieldCascade; FIELD_CASCADES],
    /// Cascades filled, `0` when nothing feeds the field.
    pub count: u32,
    pub _pad: [u32; 3],
}

/// The cascades and their uniform, made by the producer and inserted as a resource.
pub struct GiField {
    textures: [wgpu::Texture; FIELD_CASCADES],
    views: [wgpu::TextureView; FIELD_CASCADES],
    uniform: wgpu::Buffer,
    /// The finest cascade's side in metres.
    reach: f64,
}

impl GiField {
    pub fn new(device: &wgpu::Device, reach: f64) -> Self {
        let textures = std::array::from_fn(|_| {
            device.create_texture(&wgpu::TextureDescriptor {
                label: Some("gi_field_cascade"),
                size: wgpu::Extent3d {
                    width: FIELD_SIDE,
                    height: FIELD_SIDE,
                    depth_or_array_layers: FIELD_SIDE,
                },
                mip_level_count: 1,
                sample_count: 1,
                dimension: wgpu::TextureDimension::D3,
                format: FIELD_FORMAT,
                usage: wgpu::TextureUsages::TEXTURE_BINDING | wgpu::TextureUsages::STORAGE_BINDING,
                view_formats: &[],
            })
        });
        let views = std::array::from_fn(|i: usize| textures[i].create_view(&Default::default()));
        let uniform = device.create_buffer(&wgpu::BufferDescriptor {
            label: Some("gi_field_uniform"),
            size: std::mem::size_of::<FieldUniform>() as u64,
            usage: wgpu::BufferUsages::UNIFORM | wgpu::BufferUsages::COPY_DST,
            mapped_at_creation: false,
        });
        Self {
            textures,
            views,
            uniform,
            reach,
        }
    }

    /// The finest cascade's side in metres, as made.
    pub fn reach(&self) -> f64 {
        self.reach
    }

    /// Cascade `i`'s side in metres.
    pub fn extent(&self, i: usize) -> f64 {
        self.reach * FIELD_GROWTH.powi(i as i32)
    }

    /// Cascade `i`, as a storage target for the fill or a sampled view for the march.
    pub fn view(&self, i: usize) -> Option<&wgpu::TextureView> {
        self.views.get(i)
    }

    pub fn uniform(&self) -> &wgpu::Buffer {
        &self.uniform
    }

    pub fn write(&self, queue: &wgpu::Queue, uniform: &FieldUniform) {
        queue.write_buffer(&self.uniform, 0, bytemuck::bytes_of(uniform));
    }

    /// GPU bytes the cascades hold.
    pub fn bytes(&self) -> u64 {
        self.textures.len() as u64 * u64::from(FIELD_SIDE).pow(3) * 2
    }
}

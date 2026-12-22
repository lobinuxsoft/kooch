//! The GI's far layer (#2153): the light past the surfels, with no rays. A camera-centred 2D clipmap
//! over the nearest planet's surface: the terrain fills each texel's ground height, and
//! [`super::FarPass`] marches horizons over them into sky visibility and a one-bounce sun term, as
//! Stewart's horizon maps and rreusser's line-sweep terrain lighting.
//!
//! A window is addressed by absolute texel and wrapped, as the GI field's cascades: the camera
//! moving a texel refills one strip. Texels sit on a gnomonic projection of the planet onto the
//! tangent plane at an anchor, which moves only when the camera travels far.

use bytemuck::{Pod, Zeroable};

/// Levels in the clipmap. Mirrors `FAR_LEVELS` in `gi_far_common.wgsl`.
pub const FAR_LEVELS: usize = 4;
/// Texels along each side of a level.
pub const FAR_SIDE: u32 = 128;
/// Each level is this many times as wide as the one inside it.
pub const FAR_GROWTH: f64 = 4.0;
/// x sky visibility, y the sun bounce per unit of sun irradiance, z the ground's own sunlit cosine
/// (what its neighbours' bounce reads), w 1 once lit.
pub const FAR_FORMAT: wgpu::TextureFormat = wgpu::TextureFormat::Rgba16Float;
/// Altitude in metres over the planet's radius: f16 would round a 5 km peak to 4 m.
const HEIGHT_FORMAT: wgpu::TextureFormat = wgpu::TextureFormat::R32Float;

/// One level's window.
#[repr(C)]
#[derive(Clone, Copy, Debug, Default, PartialEq, Pod, Zeroable)]
pub struct FarLevel {
    /// The window's lowest absolute texel.
    pub lo: [f32; 2],
    /// Metres a texel spans on the tangent plane.
    pub texel: f32,
    /// `1` once every texel of the window holds its height.
    pub ready: u32,
}

/// The clipmap's uniform. Mirrors `GiFar` in `gi_far_common.wgsl`.
#[repr(C)]
#[derive(Clone, Copy, Debug, Default, PartialEq, Pod, Zeroable)]
pub struct FarUniform {
    pub levels: [FarLevel; FAR_LEVELS],
    /// Render space to planet space, by column, the planet's scale undone.
    pub to_planet: [[f32; 4]; 3],
    /// xyz the render origin in planet space.
    pub origin: [f32; 4],
    /// The anchor's up in planet space, w the planet's radius.
    pub up: [f32; 4],
    /// The anchor's first tangent, w `1` on a flat planet.
    pub east: [f32; 4],
    /// The anchor's second tangent, w the render distance past which the far layer lights.
    pub north: [f32; 4],
    /// Levels filled, `0` while no planet feeds the layer.
    pub count: u32,
    pub _pad: [u32; 3],
}

/// The heights, the light and their uniform, made by the terrain and inserted as a resource.
pub struct GiFar {
    height_layers: [wgpu::TextureView; FAR_LEVELS],
    height_view: wgpu::TextureView,
    light: wgpu::Texture,
    light_view: wgpu::TextureView,
    /// Where the light pass writes a level before it is copied over `light`: a texture is never
    /// read and written in one dispatch.
    scratch: wgpu::Texture,
    scratch_layers: [wgpu::TextureView; FAR_LEVELS],
    uniform: wgpu::Buffer,
    /// The finest level's side in metres.
    reach: f64,
}

impl GiFar {
    pub fn new(device: &wgpu::Device, reach: f64) -> Self {
        let array = |label: &str, format, usage| {
            device.create_texture(&wgpu::TextureDescriptor {
                label: Some(label),
                size: wgpu::Extent3d {
                    width: FAR_SIDE,
                    height: FAR_SIDE,
                    depth_or_array_layers: FAR_LEVELS as u32,
                },
                mip_level_count: 1,
                sample_count: 1,
                dimension: wgpu::TextureDimension::D2,
                format,
                usage,
                view_formats: &[],
            })
        };
        let layers = |texture: &wgpu::Texture| {
            std::array::from_fn(|i| {
                texture.create_view(&wgpu::TextureViewDescriptor {
                    dimension: Some(wgpu::TextureViewDimension::D2),
                    base_array_layer: i as u32,
                    array_layer_count: Some(1),
                    ..Default::default()
                })
            })
        };
        let whole = |texture: &wgpu::Texture| {
            texture.create_view(&wgpu::TextureViewDescriptor {
                dimension: Some(wgpu::TextureViewDimension::D2Array),
                ..Default::default()
            })
        };
        let heights = array(
            "gi_far_heights",
            HEIGHT_FORMAT,
            wgpu::TextureUsages::TEXTURE_BINDING | wgpu::TextureUsages::STORAGE_BINDING,
        );
        let light = array(
            "gi_far_light",
            FAR_FORMAT,
            wgpu::TextureUsages::TEXTURE_BINDING | wgpu::TextureUsages::COPY_DST,
        );
        let scratch = array(
            "gi_far_scratch",
            FAR_FORMAT,
            wgpu::TextureUsages::STORAGE_BINDING | wgpu::TextureUsages::COPY_SRC,
        );
        let uniform = device.create_buffer(&wgpu::BufferDescriptor {
            label: Some("gi_far_uniform"),
            size: std::mem::size_of::<FarUniform>() as u64,
            usage: wgpu::BufferUsages::UNIFORM | wgpu::BufferUsages::COPY_DST,
            mapped_at_creation: false,
        });
        Self {
            height_layers: layers(&heights),
            height_view: whole(&heights),
            light_view: whole(&light),
            scratch_layers: layers(&scratch),
            light,
            scratch,
            uniform,
            reach,
        }
    }

    /// The finest level's side in metres, as made.
    pub fn reach(&self) -> f64 {
        self.reach
    }

    /// Level `i`'s side in metres.
    pub fn extent(&self, i: usize) -> f64 {
        self.reach * FAR_GROWTH.powi(i as i32)
    }

    /// Level `i`'s heights, as the terrain's fill writes them.
    pub fn height_target(&self, i: usize) -> Option<&wgpu::TextureView> {
        self.height_layers.get(i)
    }

    pub(super) fn heights(&self) -> &wgpu::TextureView {
        &self.height_view
    }

    /// Every level's light, as the GI reads it.
    pub fn light(&self) -> &wgpu::TextureView {
        &self.light_view
    }

    pub(super) fn scratch(&self, i: usize) -> Option<&wgpu::TextureView> {
        self.scratch_layers.get(i)
    }

    /// Copies level `i` from the scratch the light pass wrote over the light the GI reads.
    pub(super) fn publish(&self, encoder: &mut wgpu::CommandEncoder, i: usize) {
        let layer = |texture| wgpu::TexelCopyTextureInfo {
            texture,
            mip_level: 0,
            origin: wgpu::Origin3d {
                x: 0,
                y: 0,
                z: i as u32,
            },
            aspect: wgpu::TextureAspect::All,
        };
        encoder.copy_texture_to_texture(
            layer(&self.scratch),
            layer(&self.light),
            wgpu::Extent3d {
                width: FAR_SIDE,
                height: FAR_SIDE,
                depth_or_array_layers: 1,
            },
        );
    }

    /// Zeroes every level's light, so a window refilled from scratch reads unlit until its turn
    /// instead of the light of where it used to be.
    pub fn forget(&self, queue: &wgpu::Queue) {
        let zeros = vec![0u8; (FAR_SIDE * FAR_SIDE * 8) as usize];
        for i in 0..FAR_LEVELS as u32 {
            queue.write_texture(
                wgpu::TexelCopyTextureInfo {
                    texture: &self.light,
                    mip_level: 0,
                    origin: wgpu::Origin3d { x: 0, y: 0, z: i },
                    aspect: wgpu::TextureAspect::All,
                },
                &zeros,
                wgpu::TexelCopyBufferLayout {
                    offset: 0,
                    bytes_per_row: Some(FAR_SIDE * 8),
                    rows_per_image: Some(FAR_SIDE),
                },
                wgpu::Extent3d {
                    width: FAR_SIDE,
                    height: FAR_SIDE,
                    depth_or_array_layers: 1,
                },
            );
        }
    }

    pub fn uniform(&self) -> &wgpu::Buffer {
        &self.uniform
    }

    pub fn write(&self, queue: &wgpu::Queue, uniform: &FarUniform) {
        queue.write_buffer(&self.uniform, 0, bytemuck::bytes_of(uniform));
    }

    /// GPU bytes the clipmap holds: heights, light and scratch.
    pub fn bytes(&self) -> u64 {
        u64::from(FAR_SIDE).pow(2) * FAR_LEVELS as u64 * (4 + 8 + 8)
    }
}

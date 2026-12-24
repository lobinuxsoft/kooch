//! What the split cascades' shaders read: their two uniforms, and every buffer's binding.

use glam::Vec3;

use super::bodies::SLOTS;
use super::lamps::Lamp;
use super::pass::SplitView;
use super::{CASCADES, LAMPS, SplitPool};
use crate::gi::scene::{Blank, buffer, scene_entries, scene_layout};

/// One body's space, as `SplitBody` in `gi_split.wgsl`.
#[repr(C)]
#[derive(Clone, Copy, bytemuck::Pod, bytemuck::Zeroable)]
pub(super) struct SplitBody {
    pub(super) centre: [f32; 4],
    pub(super) turn: [f32; 4],
    pub(super) eye: [f32; 4],
}

impl SplitBody {
    /// The world's own space, which is also an empty index's: its zero reach holds no point.
    pub(super) fn world(eye: Vec3) -> Self {
        Self {
            centre: [0.0; 4],
            turn: [0.0, 0.0, 0.0, 1.0],
            eye: eye.extend(0.0).to_array(),
        }
    }
}

/// Mirrors `SplitFrame` in `gi_split.wgsl`, field for field.
#[repr(C)]
#[derive(Clone, Copy, bytemuck::Pod, bytemuck::Zeroable)]
pub(super) struct SplitFrame {
    pub(super) world_from_clip: [[f32; 4]; 4],
    pub(super) eye: [f32; 4],
    pub(super) size: [u32; 4],
    pub(super) clock: [u32; 4],
    pub(super) tune: [f32; 4],
    pub(super) paint: [f32; 4],
    pub(super) mode: [u32; 4],
    pub(super) tiles: [u32; 4],
    pub(super) light: [f32; 4],
    pub(super) cascades: [[u32; 4]; CASCADES],
    pub(super) bins: [[u32; 4]; CASCADES],
    pub(super) bodies: [SplitBody; SLOTS],
}

/// Mirrors `RayFrame` in `gi_split_rays.wgsl`; the sky first, where the atmosphere's is copied.
#[repr(C)]
#[derive(Clone, Copy, bytemuck::Pod, bytemuck::Zeroable)]
pub(super) struct RayFrame {
    pub(super) sky: [[f32; 4]; 4],
    pub(super) sun: [f32; 4],
    pub(super) sun_color: [f32; 4],
    pub(super) hardware: [f32; 4],
    pub(super) body: [f32; 4],
    pub(super) lamps_at: [u32; 4],
    pub(super) lamps: [Lamp; LAMPS],
}

/// Bindings of [`SplitPool`]'s `light`, in its order; the records take 13.
const LIGHT: [u32; 6] = [11, 12, 14, 17, 18, 30];

pub(super) fn layout(device: &wgpu::Device, hardware: bool) -> wgpu::BindGroupLayout {
    let entry = |binding, ty| wgpu::BindGroupLayoutEntry {
        binding,
        visibility: wgpu::ShaderStages::COMPUTE,
        ty,
        count: None,
    };
    let bytes = |ty| wgpu::BindingType::Buffer {
        ty,
        has_dynamic_offset: false,
        min_binding_size: None,
    };
    let words = wgpu::BufferBindingType::Storage { read_only: false };
    let mut entries: Vec<_> = (1..=8)
        .chain(LIGHT)
        .chain([13])
        .map(|binding| entry(binding, bytes(words)))
        .collect();
    entries.extend([0, 16].map(|i| entry(i, bytes(wgpu::BufferBindingType::Uniform))));
    entries.push(entry(
        9,
        wgpu::BindingType::Texture {
            sample_type: wgpu::TextureSampleType::Depth,
            view_dimension: wgpu::TextureViewDimension::D2,
            multisampled: false,
        },
    ));
    entries.push(entry(
        32,
        wgpu::BindingType::Texture {
            sample_type: wgpu::TextureSampleType::Uint,
            view_dimension: wgpu::TextureViewDimension::D2,
            multisampled: false,
        },
    ));
    let target = |format| wgpu::BindingType::StorageTexture {
        access: wgpu::StorageTextureAccess::WriteOnly,
        format,
        view_dimension: wgpu::TextureViewDimension::D2,
    };
    entries.push(entry(10, target(wgpu::TextureFormat::Rgba8Unorm)));
    entries.push(entry(31, target(wgpu::TextureFormat::Rgba16Float)));
    entries.extend(scene_layout(hardware));
    device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
        label: Some("gi_split"),
        entries: &entries,
    })
}

pub(super) fn bind(
    device: &wgpu::Device,
    layout: &wgpu::BindGroupLayout,
    pool: &SplitPool,
    view: &SplitView<'_>,
    blank: &Blank,
) -> wgpu::BindGroup {
    let texture = |binding, view| wgpu::BindGroupEntry {
        binding,
        resource: wgpu::BindingResource::TextureView(view),
    };
    let mut entries = vec![
        buffer(0, &pool.uniform),
        texture(9, view.depth),
        texture(10, view.color),
        texture(32, &pool.normals),
        texture(31, &pool.irradiance),
        buffer(13, &pool.records),
        buffer(16, &pool.rays),
    ];
    entries.extend((1..).zip(&pool.buffers).map(|(i, b)| buffer(i, b)));
    entries.extend(
        LIGHT
            .into_iter()
            .zip(&pool.light)
            .map(|(i, b)| buffer(i, b)),
    );
    scene_entries(&mut entries, &view.scene, blank);
    device.create_bind_group(&wgpu::BindGroupDescriptor {
        label: Some("gi_split"),
        layout,
        entries: &entries,
    })
}

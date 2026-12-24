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
    pub(super) parts: [u32; 4],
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
    entries.extend(scene_layout(hardware));
    device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
        label: Some("gi_split"),
        entries: &entries,
    })
}

/// Group 1: what a pass writes and a later one reads another way, which one group cannot hold.
pub(super) struct Turns {
    /// `live_args`, storage while it is written and then dispatched from.
    pub(super) args: wgpu::BindGroupLayout,
    /// The finest probes' maps, stored.
    pub(super) store: wgpu::BindGroupLayout,
    /// The same, filtered: or the shading's light, for the paint.
    pub(super) sample: wgpu::BindGroupLayout,
    /// The maps filtered, and the shading's light stored.
    pub(super) resolve: wgpu::BindGroupLayout,
}

impl Turns {
    pub(super) fn new(device: &wgpu::Device) -> Self {
        let layout = |label: &str, types: &[wgpu::BindingType]| {
            let entries: Vec<_> = (0..)
                .zip(types)
                .map(|(binding, &ty)| wgpu::BindGroupLayoutEntry {
                    binding,
                    visibility: wgpu::ShaderStages::COMPUTE,
                    ty,
                    count: None,
                })
                .collect();
            device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
                label: Some(label),
                entries: &entries,
            })
        };
        let view_dimension = wgpu::TextureViewDimension::D2;
        let stored = wgpu::BindingType::StorageTexture {
            access: wgpu::StorageTextureAccess::WriteOnly,
            format: wgpu::TextureFormat::Rgba16Float,
            view_dimension,
        };
        let sampled = wgpu::BindingType::Texture {
            sample_type: wgpu::TextureSampleType::Float { filterable: true },
            view_dimension,
            multisampled: false,
        };
        let sampler = wgpu::BindingType::Sampler(wgpu::SamplerBindingType::Filtering);
        Self {
            args: layout(
                "gi_split_args",
                &[wgpu::BindingType::Buffer {
                    ty: wgpu::BufferBindingType::Storage { read_only: false },
                    has_dynamic_offset: false,
                    min_binding_size: None,
                }],
            ),
            store: layout("gi_split_store", &[stored]),
            sample: layout("gi_split_sample", &[sampled, sampler]),
            resolve: layout("gi_split_resolve", &[sampled, sampler, stored]),
        }
    }
}

/// [`Turns`]' groups for one pool, rebuilt with the light the shading reads.
pub(super) struct Turned {
    pub(super) args: wgpu::BindGroup,
    pub(super) store: wgpu::BindGroup,
    pub(super) sample: wgpu::BindGroup,
    pub(super) resolve: wgpu::BindGroup,
    pub(super) paint: wgpu::BindGroup,
}

impl Turned {
    pub(super) fn new(
        device: &wgpu::Device,
        turns: &Turns,
        args: &wgpu::Buffer,
        maps: &wgpu::TextureView,
        light: &wgpu::TextureView,
    ) -> Self {
        let group = |layout, resources: &[wgpu::BindingResource<'_>]| {
            let entries: Vec<_> = (0..)
                .zip(resources)
                .map(|(binding, resource)| wgpu::BindGroupEntry {
                    binding,
                    resource: resource.clone(),
                })
                .collect();
            device.create_bind_group(&wgpu::BindGroupDescriptor {
                label: Some("gi_split_turned"),
                layout,
                entries: &entries,
            })
        };
        let sampler = device.create_sampler(&wgpu::SamplerDescriptor {
            label: Some("gi_split_maps"),
            mag_filter: wgpu::FilterMode::Linear,
            min_filter: wgpu::FilterMode::Linear,
            ..Default::default()
        });
        let [maps, light] = [maps, light].map(wgpu::BindingResource::TextureView);
        let sampler = wgpu::BindingResource::Sampler(&sampler);
        Self {
            args: group(&turns.args, &[args.as_entire_binding()]),
            store: group(&turns.store, std::slice::from_ref(&maps)),
            sample: group(&turns.sample, &[maps.clone(), sampler.clone()]),
            paint: group(&turns.sample, &[light.clone(), sampler.clone()]),
            resolve: group(&turns.resolve, &[maps, sampler, light]),
        }
    }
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

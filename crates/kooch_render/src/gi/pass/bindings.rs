//! The surfel passes' bind group layouts and bindings.

use super::super::SurfelPool;
use super::{FILTER, SurfelView};
use crate::gi::scene::{Blank, buffer, scene_entries, scene_layout};

pub(super) fn bind(
    device: &wgpu::Device,
    layout: &wgpu::BindGroupLayout,
    pool: &SurfelPool,
    view: &SurfelView<'_>,
    blank: &Blank,
) -> wgpu::BindGroup {
    let mut entries = vec![
        buffer(0, &pool.uniform),
        buffer(1, &pool.place),
        buffer(2, &pool.meta),
        buffer(3, &pool.lists),
        buffer(4, &pool.state),
        buffer(5, &pool.grid),
        buffer(6, &pool.items),
        buffer(7, &pool.sh),
        wgpu::BindGroupEntry {
            binding: 8,
            resource: wgpu::BindingResource::TextureView(view.depth),
        },
        wgpu::BindGroupEntry {
            binding: 9,
            resource: wgpu::BindingResource::TextureView(view.color),
        },
        buffer(10, &pool.guiding),
        wgpu::BindGroupEntry {
            binding: 11,
            resource: wgpu::BindingResource::TextureView(&pool.raw),
        },
        buffer(12, &pool.anchor),
        wgpu::BindGroupEntry {
            binding: 13,
            resource: wgpu::BindingResource::TextureView(view.vbuf),
        },
        buffer(14, view.visible),
        buffer(16, &pool.estimate),
        wgpu::BindGroupEntry {
            binding: 17,
            resource: wgpu::BindingResource::TextureView(&pool.history[usize::from(pool.flip)]),
        },
        wgpu::BindGroupEntry {
            binding: 18,
            resource: wgpu::BindingResource::TextureView(&pool.history[usize::from(!pool.flip)]),
        },
    ];
    entries.extend([
        wgpu::BindGroupEntry {
            binding: 30,
            resource: wgpu::BindingResource::TextureView(view.albedo),
        },
        buffer(31, &pool.albedo),
        buffer(32, &pool.radial),
        buffer(38, &pool.cascades),
    ]);
    entries.extend([
        buffer(36, view.far.map_or(&blank.buffer, |f| f.uniform())),
        wgpu::BindGroupEntry {
            binding: 37,
            resource: wgpu::BindingResource::TextureView(
                view.far.map_or(&blank.far, |f| f.light()),
            ),
        },
    ]);
    scene_entries(&mut entries, &view.scene, blank);
    device.create_bind_group(&wgpu::BindGroupDescriptor {
        label: Some("gi_surfels"),
        layout,
        entries: &entries,
    })
}

pub(super) fn layout(device: &wgpu::Device, hardware: bool) -> wgpu::BindGroupLayout {
    let read_write = |binding: u32, read_only: bool| wgpu::BindGroupLayoutEntry {
        binding,
        visibility: wgpu::ShaderStages::COMPUTE,
        ty: wgpu::BindingType::Buffer {
            ty: wgpu::BufferBindingType::Storage { read_only },
            has_dynamic_offset: false,
            min_binding_size: None,
        },
        count: None,
    };
    let storage = |binding: u32| read_write(binding, false);
    let read_only = |binding: u32| read_write(binding, true);
    let mut entries = vec![
        wgpu::BindGroupLayoutEntry {
            binding: 0,
            visibility: wgpu::ShaderStages::COMPUTE,
            ty: wgpu::BindingType::Buffer {
                ty: wgpu::BufferBindingType::Uniform,
                has_dynamic_offset: false,
                min_binding_size: None,
            },
            count: None,
        },
        storage(1),
        storage(2),
        storage(3),
        storage(4),
        storage(5),
        storage(6),
        storage(7),
        wgpu::BindGroupLayoutEntry {
            binding: 8,
            visibility: wgpu::ShaderStages::COMPUTE,
            ty: wgpu::BindingType::Texture {
                sample_type: wgpu::TextureSampleType::Depth,
                view_dimension: wgpu::TextureViewDimension::D2,
                multisampled: false,
            },
            count: None,
        },
        wgpu::BindGroupLayoutEntry {
            binding: 9,
            visibility: wgpu::ShaderStages::COMPUTE,
            ty: wgpu::BindingType::StorageTexture {
                access: wgpu::StorageTextureAccess::WriteOnly,
                format: crate::meshlet::deferred::DEFERRED_COLOR_FORMAT,
                view_dimension: wgpu::TextureViewDimension::D2,
            },
            count: None,
        },
        storage(10),
        wgpu::BindGroupLayoutEntry {
            binding: 11,
            visibility: wgpu::ShaderStages::COMPUTE,
            ty: wgpu::BindingType::StorageTexture {
                access: wgpu::StorageTextureAccess::WriteOnly,
                format: super::super::pool::IRRADIANCE_FORMAT,
                view_dimension: wgpu::TextureViewDimension::D2,
            },
            count: None,
        },
        storage(12),
        wgpu::BindGroupLayoutEntry {
            binding: 13,
            visibility: wgpu::ShaderStages::COMPUTE,
            ty: wgpu::BindingType::StorageTexture {
                access: wgpu::StorageTextureAccess::ReadOnly,
                format: wgpu::TextureFormat::R64Uint,
                view_dimension: wgpu::TextureViewDimension::D2,
            },
            count: None,
        },
        read_only(14),
        storage(16),
        wgpu::BindGroupLayoutEntry {
            binding: 17,
            visibility: wgpu::ShaderStages::COMPUTE,
            ty: wgpu::BindingType::Texture {
                sample_type: wgpu::TextureSampleType::Float { filterable: false },
                view_dimension: wgpu::TextureViewDimension::D2,
                multisampled: false,
            },
            count: None,
        },
        wgpu::BindGroupLayoutEntry {
            binding: 18,
            visibility: wgpu::ShaderStages::COMPUTE,
            ty: wgpu::BindingType::StorageTexture {
                access: wgpu::StorageTextureAccess::WriteOnly,
                format: super::super::pool::IRRADIANCE_FORMAT,
                view_dimension: wgpu::TextureViewDimension::D2,
            },
            count: None,
        },
    ];
    // Each pixel's albedo and what the surfels learnt of it (#2158).
    entries.push(wgpu::BindGroupLayoutEntry {
        binding: 30,
        visibility: wgpu::ShaderStages::COMPUTE,
        ty: wgpu::BindingType::Texture {
            sample_type: wgpu::TextureSampleType::Float { filterable: false },
            view_dimension: wgpu::TextureViewDimension::D2,
            multisampled: false,
        },
        count: None,
    });
    entries.push(storage(31));
    // webgiya's radial depth (#2166).
    entries.push(storage(32));
    // src-dgi's cascade intervals (#2178).
    entries.push(storage(38));
    entries.extend(scene_layout(hardware));
    // The far layer (#2153).
    entries.extend([
        wgpu::BindGroupLayoutEntry {
            binding: 36,
            visibility: wgpu::ShaderStages::COMPUTE,
            ty: wgpu::BindingType::Buffer {
                ty: wgpu::BufferBindingType::Uniform,
                has_dynamic_offset: false,
                min_binding_size: None,
            },
            count: None,
        },
        wgpu::BindGroupLayoutEntry {
            binding: 37,
            visibility: wgpu::ShaderStages::COMPUTE,
            ty: wgpu::BindingType::Texture {
                sample_type: wgpu::TextureSampleType::Float { filterable: true },
                view_dimension: wgpu::TextureViewDimension::D2Array,
                multisampled: false,
            },
            count: None,
        },
    ]);
    device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
        label: Some("gi_surfels"),
        entries: &entries,
    })
}

pub(super) fn filter_pipeline(
    device: &wgpu::Device,
    layout: &wgpu::BindGroupLayout,
) -> wgpu::ComputePipeline {
    let module = device.create_shader_module(wgpu::ShaderModuleDescriptor {
        label: Some("gi_irradiance_filter"),
        source: wgpu::ShaderSource::Wgsl(FILTER.into()),
    });
    let pipeline_layout = device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
        label: Some("gi_irradiance_filter"),
        bind_group_layouts: &[Some(layout)],
        immediate_size: 0,
    });
    device.create_compute_pipeline(&wgpu::ComputePipelineDescriptor {
        label: Some("gi_filter"),
        layout: Some(&pipeline_layout),
        module: &module,
        entry_point: Some("gi_filter"),
        compilation_options: Default::default(),
        cache: None,
    })
}

pub(super) fn filter_layout(device: &wgpu::Device) -> wgpu::BindGroupLayout {
    let texture = |binding: u32, sample_type: wgpu::TextureSampleType| wgpu::BindGroupLayoutEntry {
        binding,
        visibility: wgpu::ShaderStages::COMPUTE,
        ty: wgpu::BindingType::Texture {
            sample_type,
            view_dimension: wgpu::TextureViewDimension::D2,
            multisampled: false,
        },
        count: None,
    };
    device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
        label: Some("gi_irradiance_filter"),
        entries: &[
            wgpu::BindGroupLayoutEntry {
                binding: 0,
                visibility: wgpu::ShaderStages::COMPUTE,
                ty: wgpu::BindingType::Buffer {
                    ty: wgpu::BufferBindingType::Uniform,
                    has_dynamic_offset: false,
                    min_binding_size: None,
                },
                count: None,
            },
            texture(1, wgpu::TextureSampleType::Depth),
            texture(2, wgpu::TextureSampleType::Float { filterable: false }),
            wgpu::BindGroupLayoutEntry {
                binding: 3,
                visibility: wgpu::ShaderStages::COMPUTE,
                ty: wgpu::BindingType::StorageTexture {
                    access: wgpu::StorageTextureAccess::WriteOnly,
                    format: super::super::pool::IRRADIANCE_FORMAT,
                    view_dimension: wgpu::TextureViewDimension::D2,
                },
                count: None,
            },
        ],
    })
}

//! The surfel passes' bind group layouts and bindings.

use super::super::SurfelPool;
use super::{FILTER, SurfelView};

/// One small buffer and a one-texel atlas, bound where a scene has no terrain or no materials: a
/// binding holds at least one record.
pub(super) struct Blank {
    buffer: wgpu::Buffer,
    atlas: wgpu::TextureView,
}

impl Blank {
    pub(super) fn new(device: &wgpu::Device) -> Self {
        let buffer = device.create_buffer(&wgpu::BufferDescriptor {
            label: Some("gi_surfels_blank"),
            size: 256,
            usage: wgpu::BufferUsages::STORAGE,
            mapped_at_creation: false,
        });
        let atlas = device
            .create_texture(&wgpu::TextureDescriptor {
                label: Some("gi_surfels_blank_atlas"),
                size: wgpu::Extent3d {
                    width: 1,
                    height: 1,
                    depth_or_array_layers: 1,
                },
                mip_level_count: 1,
                sample_count: 1,
                dimension: wgpu::TextureDimension::D3,
                format: wgpu::TextureFormat::R16Float,
                usage: wgpu::TextureUsages::TEXTURE_BINDING,
                view_formats: &[],
            })
            .create_view(&wgpu::TextureViewDescriptor::default());
        Self { buffer, atlas }
    }
}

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
        wgpu::BindGroupEntry {
            binding: 10,
            resource: wgpu::BindingResource::TextureView(view.radiance),
        },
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
        buffer(15, view.instances),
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
    if let Some(rays) = view.rays {
        entries.push(wgpu::BindGroupEntry {
            binding: 19,
            resource: rays.tlas.as_binding(),
        });
    }
    entries.push(buffer(20, view.materials.unwrap_or(&blank.buffer)));
    let terrain = view.terrain;
    entries.extend([
        buffer(21, terrain.map_or(&blank.buffer, |t| &t.nodes)),
        buffer(22, terrain.map_or(&blank.buffer, |t| &t.planets)),
        buffer(23, terrain.map_or(&blank.buffer, |t| &t.levels)),
        buffer(24, terrain.map_or(&blank.buffer, |t| &t.held)),
        buffer(25, terrain.map_or(&blank.buffer, |t| &t.templates)),
        wgpu::BindGroupEntry {
            binding: 26,
            resource: wgpu::BindingResource::TextureView(
                terrain.map_or(&blank.atlas, |t| &t.atlas),
            ),
        },
    ]);
    device.create_bind_group(&wgpu::BindGroupDescriptor {
        label: Some("gi_surfels"),
        layout,
        entries: &entries,
    })
}

pub(super) fn buffer(binding: u32, buffer: &wgpu::Buffer) -> wgpu::BindGroupEntry<'_> {
    wgpu::BindGroupEntry {
        binding,
        resource: buffer.as_entire_binding(),
    }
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
        wgpu::BindGroupLayoutEntry {
            binding: 10,
            visibility: wgpu::ShaderStages::COMPUTE,
            ty: wgpu::BindingType::Texture {
                sample_type: wgpu::TextureSampleType::Float { filterable: false },
                view_dimension: wgpu::TextureViewDimension::D2,
                multisampled: false,
            },
            count: None,
        },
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
        read_only(15),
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
    if hardware {
        entries.push(wgpu::BindGroupLayoutEntry {
            binding: 19,
            visibility: wgpu::ShaderStages::COMPUTE,
            ty: wgpu::BindingType::AccelerationStructure {
                vertex_return: true,
            },
            count: None,
        });
    }
    // The materials and the terrain's octree and atlas, on either provider (#2155).
    entries.extend((20..=25).map(read_only));
    entries.push(wgpu::BindGroupLayoutEntry {
        binding: 26,
        visibility: wgpu::ShaderStages::COMPUTE,
        ty: wgpu::BindingType::Texture {
            sample_type: wgpu::TextureSampleType::Float { filterable: false },
            view_dimension: wgpu::TextureViewDimension::D3,
            multisampled: false,
        },
        count: None,
    });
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

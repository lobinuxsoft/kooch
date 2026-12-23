//! The surfel passes' bind group layouts and bindings.

use super::super::SurfelPool;
use super::{FILTER, SurfelView};

/// One small zeroed buffer and a one-texel volume, bound where a scene has no terrain field or no
/// materials: a binding holds at least one record, and a zeroed field uniform counts no cascades.
/// The sampler wraps, as the field's cascades are addressed by absolute texel.
pub(super) struct Blank {
    buffer: wgpu::Buffer,
    atlas: wgpu::TextureView,
    /// Bound for the shadow pages while a camera has none.
    pages: wgpu::TextureView,
    /// Bound for the far layer's light while no planet feeds it; the zeroed uniform counts none.
    far: wgpu::TextureView,
    sampler: wgpu::Sampler,
}

impl Blank {
    pub(super) fn new(device: &wgpu::Device) -> Self {
        let buffer = device.create_buffer(&wgpu::BufferDescriptor {
            label: Some("gi_surfels_blank"),
            size: 256,
            usage: wgpu::BufferUsages::STORAGE | wgpu::BufferUsages::UNIFORM,
            mapped_at_creation: false,
        });
        let sampler = device.create_sampler(&wgpu::SamplerDescriptor {
            label: Some("gi_field_sampler"),
            address_mode_u: wgpu::AddressMode::Repeat,
            address_mode_v: wgpu::AddressMode::Repeat,
            address_mode_w: wgpu::AddressMode::Repeat,
            mag_filter: wgpu::FilterMode::Linear,
            min_filter: wgpu::FilterMode::Linear,
            ..Default::default()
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
        let pages = device
            .create_texture(&wgpu::TextureDescriptor {
                label: Some("gi_surfels_blank_pages"),
                size: wgpu::Extent3d {
                    width: 1,
                    height: 1,
                    depth_or_array_layers: 1,
                },
                mip_level_count: 1,
                sample_count: 1,
                dimension: wgpu::TextureDimension::D2,
                format: wgpu::TextureFormat::Depth32Float,
                usage: wgpu::TextureUsages::TEXTURE_BINDING,
                view_formats: &[],
            })
            .create_view(&wgpu::TextureViewDescriptor {
                dimension: Some(wgpu::TextureViewDimension::D2Array),
                ..Default::default()
            });
        let far = device
            .create_texture(&wgpu::TextureDescriptor {
                label: Some("gi_surfels_blank_far"),
                size: wgpu::Extent3d {
                    width: 1,
                    height: 1,
                    depth_or_array_layers: 1,
                },
                mip_level_count: 1,
                sample_count: 1,
                dimension: wgpu::TextureDimension::D2,
                format: crate::gi::FAR_FORMAT,
                usage: wgpu::TextureUsages::TEXTURE_BINDING,
                view_formats: &[],
            })
            .create_view(&wgpu::TextureViewDescriptor {
                dimension: Some(wgpu::TextureViewDimension::D2Array),
                ..Default::default()
            });
        Self {
            buffer,
            atlas,
            pages,
            far,
            sampler,
        }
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
    entries.extend([
        wgpu::BindGroupEntry {
            binding: 30,
            resource: wgpu::BindingResource::TextureView(view.albedo),
        },
        buffer(31, &pool.albedo),
        buffer(32, &pool.radial),
        buffer(38, &pool.cascades),
    ]);
    entries.push(buffer(20, view.materials.unwrap_or(&blank.buffer)));
    let terrain = view.terrain;
    entries.extend([
        buffer(21, terrain.map_or(&blank.buffer, |t| &t.planets)),
        buffer(22, terrain.map_or(&blank.buffer, |t| &t.levels)),
        buffer(23, terrain.map_or(&blank.buffer, |t| &t.templates)),
        buffer(24, view.field.map_or(&blank.buffer, |f| f.uniform())),
        wgpu::BindGroupEntry {
            binding: 29,
            resource: wgpu::BindingResource::Sampler(&blank.sampler),
        },
    ]);
    let pages = view.pages;
    entries.extend([
        wgpu::BindGroupEntry {
            binding: 33,
            resource: pages.map_or(blank.buffer.as_entire_binding(), |p| {
                wgpu::BindingResource::Buffer(wgpu::BufferBinding {
                    buffer: p.uniform,
                    offset: p.span.0,
                    size: std::num::NonZeroU64::new(p.span.1),
                })
            }),
        },
        buffer(34, pages.map_or(&blank.buffer, |p| p.slots)),
        wgpu::BindGroupEntry {
            binding: 35,
            resource: wgpu::BindingResource::TextureView(pages.map_or(&blank.pages, |p| p.atlas)),
        },
    ]);
    entries.extend([
        buffer(36, view.far.map_or(&blank.buffer, |f| f.uniform())),
        wgpu::BindGroupEntry {
            binding: 37,
            resource: wgpu::BindingResource::TextureView(
                view.far.map_or(&blank.far, |f| f.light()),
            ),
        },
        wgpu::BindGroupEntry {
            binding: 39,
            resource: wgpu::BindingResource::TextureView(
                view.far.map_or(&blank.far, |f| f.heights()),
            ),
        },
    ]);
    for (i, binding) in (25..29).enumerate() {
        let cascade = view.field.and_then(|f| f.view(i)).unwrap_or(&blank.atlas);
        entries.push(wgpu::BindGroupEntry {
            binding,
            resource: wgpu::BindingResource::TextureView(cascade),
        });
    }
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
    // The materials, the terrain's planets and its field's cascades, on either provider (#2158).
    entries.extend((20..=23).map(read_only));
    entries.push(wgpu::BindGroupLayoutEntry {
        binding: 24,
        visibility: wgpu::ShaderStages::COMPUTE,
        ty: wgpu::BindingType::Buffer {
            ty: wgpu::BufferBindingType::Uniform,
            has_dynamic_offset: false,
            min_binding_size: None,
        },
        count: None,
    });
    entries.extend((25..29).map(|binding| wgpu::BindGroupLayoutEntry {
        binding,
        visibility: wgpu::ShaderStages::COMPUTE,
        ty: wgpu::BindingType::Texture {
            sample_type: wgpu::TextureSampleType::Float { filterable: true },
            view_dimension: wgpu::TextureViewDimension::D3,
            multisampled: false,
        },
        count: None,
    }));
    entries.push(wgpu::BindGroupLayoutEntry {
        binding: 29,
        visibility: wgpu::ShaderStages::COMPUTE,
        ty: wgpu::BindingType::Sampler(wgpu::SamplerBindingType::Filtering),
        count: None,
    });
    // The sun's shadow pages, so a hit is shadowed as the screen is (#2166).
    entries.extend([
        wgpu::BindGroupLayoutEntry {
            binding: 33,
            visibility: wgpu::ShaderStages::COMPUTE,
            ty: wgpu::BindingType::Buffer {
                ty: wgpu::BufferBindingType::Uniform,
                has_dynamic_offset: false,
                min_binding_size: None,
            },
            count: None,
        },
        read_only(34),
        wgpu::BindGroupLayoutEntry {
            binding: 35,
            visibility: wgpu::ShaderStages::COMPUTE,
            ty: wgpu::BindingType::Texture {
                sample_type: wgpu::TextureSampleType::Depth,
                view_dimension: wgpu::TextureViewDimension::D2Array,
                multisampled: false,
            },
            count: None,
        },
    ]);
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
        wgpu::BindGroupLayoutEntry {
            binding: 39,
            visibility: wgpu::ShaderStages::COMPUTE,
            ty: wgpu::BindingType::Texture {
                sample_type: wgpu::TextureSampleType::Float { filterable: false },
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

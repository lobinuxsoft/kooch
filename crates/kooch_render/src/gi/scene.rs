//! What the GI's rays trace and how they are bound, shared by the surfels and the split cascades:
//! the instance rows, the TLAS, the materials, the terrain's field and the sun's shadow pages.

use glam::Vec3;

/// The scene as a ray sees it; an absent part binds a blank.
#[derive(Clone, Copy)]
pub struct RayScene<'a> {
    pub instances: &'a wgpu::Buffer,
    /// What the hardware rays query; `None` on the screen's.
    pub rays: Option<HardwareRays<'a>>,
    /// The materials an off-screen hit is coloured by.
    pub materials: Option<&'a wgpu::Buffer>,
    /// The terrain's planets, which colour a hit on its field (#2158).
    pub terrain: Option<&'a crate::meshlet::TerrainField>,
    /// The terrain's SDF cascades, which every provider marches off screen (#2158).
    pub field: Option<&'a super::GiField>,
    /// This camera's sun shadow pages, which light a hit as the screen's shadow does (#2166).
    pub pages: Option<SurfelPages<'a>>,
}

/// The virtual shadow map's sun pages, as the shading binds them.
#[derive(Clone, Copy)]
pub struct SurfelPages<'a> {
    pub uniform: &'a wgpu::Buffer,
    /// This camera's slice of `uniform`, `(0, 0)` for the whole buffer.
    pub span: (u64, u64),
    pub slots: &'a wgpu::Buffer,
    pub atlas: &'a wgpu::TextureView,
}

/// The scene the hardware rays query.
#[derive(Clone, Copy)]
pub struct HardwareRays<'a> {
    pub tlas: &'a wgpu::Tlas,
}

/// One small zeroed buffer and a one-texel volume, bound where a scene has no terrain field or no
/// materials: a binding holds at least one record, and a zeroed field uniform counts no cascades.
/// The sampler wraps, as the field's cascades are addressed by absolute texel.
pub(super) struct Blank {
    pub(super) buffer: wgpu::Buffer,
    atlas: wgpu::TextureView,
    /// Bound for the shadow pages while a camera has none.
    pages: wgpu::TextureView,
    /// Bound for the far layer's light while no planet feeds it; the zeroed uniform counts none.
    pub(super) far: wgpu::TextureView,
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

pub(super) fn buffer(binding: u32, buffer: &wgpu::Buffer) -> wgpu::BindGroupEntry<'_> {
    wgpu::BindGroupEntry {
        binding,
        resource: buffer.as_entire_binding(),
    }
}

/// The scene's bindings, 15, 19 to 29 and 33 to 35, as the ray shaders declare them.
pub(super) fn scene_entries<'a>(
    entries: &mut Vec<wgpu::BindGroupEntry<'a>>,
    scene: &RayScene<'a>,
    blank: &'a Blank,
) {
    let texture = |binding, view| wgpu::BindGroupEntry {
        binding,
        resource: wgpu::BindingResource::TextureView(view),
    };
    if let Some(rays) = scene.rays {
        entries.push(wgpu::BindGroupEntry {
            binding: 19,
            resource: rays.tlas.as_binding(),
        });
    }
    let (terrain, pages) = (scene.terrain, scene.pages);
    entries.extend([
        buffer(15, scene.instances),
        buffer(20, scene.materials.unwrap_or(&blank.buffer)),
        buffer(21, terrain.map_or(&blank.buffer, |t| &t.planets)),
        buffer(22, terrain.map_or(&blank.buffer, |t| &t.levels)),
        buffer(23, terrain.map_or(&blank.buffer, |t| &t.templates)),
        buffer(24, scene.field.map_or(&blank.buffer, |f| f.uniform())),
        wgpu::BindGroupEntry {
            binding: 29,
            resource: wgpu::BindingResource::Sampler(&blank.sampler),
        },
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
        texture(35, pages.map_or(&blank.pages, |p| p.atlas)),
    ]);
    entries.extend((25..29).enumerate().map(|(i, binding)| {
        let cascade = scene.field.and_then(|f| f.view(i));
        texture(binding, cascade.unwrap_or(&blank.atlas))
    }));
}

/// [`scene_entries`]' layout; the TLAS only where the module queries it.
pub(super) fn scene_layout(hardware: bool) -> Vec<wgpu::BindGroupLayoutEntry> {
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
    let read = wgpu::BufferBindingType::Storage { read_only: true };
    let mut entries: Vec<_> = [15, 20, 21, 22, 23, 34]
        .map(|binding| entry(binding, bytes(read)))
        .into();
    entries.extend([24, 33].map(|i| entry(i, bytes(wgpu::BufferBindingType::Uniform))));
    entries.extend((25..29).map(|binding| {
        entry(
            binding,
            wgpu::BindingType::Texture {
                sample_type: wgpu::TextureSampleType::Float { filterable: true },
                view_dimension: wgpu::TextureViewDimension::D3,
                multisampled: false,
            },
        )
    }));
    entries.push(entry(
        29,
        wgpu::BindingType::Sampler(wgpu::SamplerBindingType::Filtering),
    ));
    entries.push(entry(
        35,
        wgpu::BindingType::Texture {
            sample_type: wgpu::TextureSampleType::Depth,
            view_dimension: wgpu::TextureViewDimension::D2Array,
            multisampled: false,
        },
    ));
    if hardware {
        entries.push(entry(
            19,
            wgpu::BindingType::AccelerationStructure {
                vertex_return: true,
            },
        ));
    }
    entries
}

/// The ambient's two colours as the linear radiance `a + B·d` the atmosphere writes over them.
pub(super) fn ambient_sky(ambient: &kooch_lighting::AmbientLight, up: Vec3) -> [[f32; 4]; 4] {
    let sky = ambient.sky_color * ambient.intensity;
    let ground = ambient.ground_color * ambient.intensity;
    let (mean, slope) = ((sky + ground) * 0.5, (sky - ground) * 0.5);
    let column = |axis: f32| (slope * axis).extend(0.0).to_array();
    [
        mean.extend(0.0).to_array(),
        column(up.x),
        column(up.y),
        column(up.z),
    ]
}

/// The sky's up at `eye`: away from the nearest body's centre, world up without one. The night
/// side keeps the authored ambient, as `inti_sky_frame`, until an atmosphere replaces it (#248).
pub(super) fn sky_up(body: Option<[f32; 4]>, eye: Vec3) -> Vec3 {
    body.map_or(Vec3::Y, |b| {
        (eye - Vec3::new(b[0], b[1], b[2])).normalize_or(Vec3::Y)
    })
}

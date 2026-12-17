//! The four LUTs of Bevy's `atmosphere_luts` node: transmittance, multiscattering, sky-view and
//! the aerial-view froxel volume, rebuilt by compute every frame.

use kooch_core::gpu::count::CountedCompute as _;

use super::medium::ScatteringMedium;
use super::uniforms::{
    AtmosphereSettings, AtmosphereUniform, LightsUniform, TransformsUniform, ViewUniform,
};

pub(super) const COMMON: &str = include_str!("../../shaders/atmosphere_common.wgsl");
pub(super) const TRANSMITTANCE: &str = include_str!("../../shaders/atmosphere_transmittance.wgsl");
pub(super) const MULTISCATTERING: &str =
    include_str!("../../shaders/atmosphere_multiscattering.wgsl");
pub(super) const SKY_VIEW: &str = include_str!("../../shaders/atmosphere_sky_view.wgsl");
pub(super) const AERIAL_VIEW: &str = include_str!("../../shaders/atmosphere_aerial_view.wgsl");

/// Binding 13 is each pass's output.
pub(super) const OUTPUT: u32 = 13;

/// What each pass reads, besides its output. A texture bound as sampled and as storage in one
/// dispatch is a usage conflict, so each pass binds only these (the tests check them against naga).
pub(super) const TRANSMITTANCE_READS: &[u32] = &[0, 1, 5, 7];
pub(super) const MULTISCATTERING_READS: &[u32] = &[0, 1, 5, 7, 8, 12];
pub(super) const SKY_VIEW_READS: &[u32] = &[0, 1, 2, 3, 4, 5, 6, 7, 8, 9, 12];
pub(super) const AERIAL_VIEW_READS: &[u32] = &[0, 1, 3, 4, 5, 6, 7, 8, 9, 12];

const LUT_FORMAT: wgpu::TextureFormat = wgpu::TextureFormat::Rgba16Float;

/// One frame of input for the LUTs.
pub struct AtmosphereFrame {
    pub atmosphere: AtmosphereUniform,
    pub transforms: TransformsUniform,
    pub view: ViewUniform,
    pub lights: LightsUniform,
}

struct Pass {
    pipeline: wgpu::ComputePipeline,
    layout: wgpu::BindGroupLayout,
    reads: &'static [u32],
}

pub struct AtmosphereLuts {
    settings: AtmosphereSettings,
    passes: [Pass; 4],
    uniforms: [wgpu::Buffer; 5],
    medium: [wgpu::TextureView; 2],
    medium_sampler: wgpu::Sampler,
    lut_sampler: wgpu::Sampler,
    /// Transmittance, multiscattering, sky-view, aerial-view.
    views: [wgpu::TextureView; 4],
}

impl AtmosphereLuts {
    pub fn new(
        device: &wgpu::Device,
        queue: &wgpu::Queue,
        settings: AtmosphereSettings,
        medium: &ScatteringMedium,
    ) -> Self {
        let passes = [
            (
                TRANSMITTANCE,
                TRANSMITTANCE_READS,
                "atmosphere_transmittance",
            ),
            (
                MULTISCATTERING,
                MULTISCATTERING_READS,
                "atmosphere_multiscattering",
            ),
            (SKY_VIEW, SKY_VIEW_READS, "atmosphere_sky_view"),
            (AERIAL_VIEW, AERIAL_VIEW_READS, "atmosphere_aerial_view"),
        ]
        .map(|(source, reads, label)| {
            let volume = std::ptr::eq(source, AERIAL_VIEW);
            pass(device, source, reads, volume, label)
        });
        let uniform = |label: &str, size: usize| {
            device.create_buffer(&wgpu::BufferDescriptor {
                label: Some(label),
                size: size as u64,
                usage: wgpu::BufferUsages::UNIFORM | wgpu::BufferUsages::COPY_DST,
                mapped_at_creation: false,
            })
        };
        let uniforms = [
            uniform("atmosphere", size_of::<AtmosphereUniform>()),
            uniform("atmosphere_settings", size_of::<AtmosphereSettings>()),
            uniform("atmosphere_transforms", size_of::<TransformsUniform>()),
            uniform("atmosphere_view", size_of::<ViewUniform>()),
            uniform("atmosphere_lights", size_of::<LightsUniform>()),
        ];
        queue.write_buffer(&uniforms[1], 0, bytemuck::bytes_of(&settings));
        let [t, m, s, a] = [
            (settings.transmittance_lut_size, 1),
            (settings.multiscattering_lut_size, 1),
            (settings.sky_view_lut_size, 1),
            (
                [
                    settings.aerial_view_lut_size[0],
                    settings.aerial_view_lut_size[1],
                ],
                settings.aerial_view_lut_size[2],
            ),
        ];
        let views = [
            lut(device, "atmosphere_transmittance_lut", t.0, t.1),
            lut(device, "atmosphere_multiscattering_lut", m.0, m.1),
            lut(device, "atmosphere_sky_view_lut", s.0, s.1),
            lut(device, "atmosphere_aerial_view_lut", a.0, a.1),
        ];
        let linear = |label: &str| {
            device.create_sampler(&wgpu::SamplerDescriptor {
                label: Some(label),
                mag_filter: wgpu::FilterMode::Linear,
                min_filter: wgpu::FilterMode::Linear,
                ..Default::default()
            })
        };
        Self {
            settings,
            passes,
            uniforms,
            medium: medium_luts(device, queue, medium),
            medium_sampler: linear("atmosphere_medium"),
            lut_sampler: linear("atmosphere_luts"),
            views,
        }
    }

    pub fn transmittance(&self) -> &wgpu::TextureView {
        &self.views[0]
    }

    pub fn multiscattering(&self) -> &wgpu::TextureView {
        &self.views[1]
    }

    pub fn sky_view(&self) -> &wgpu::TextureView {
        &self.views[2]
    }

    pub fn aerial_view(&self) -> &wgpu::TextureView {
        &self.views[3]
    }

    /// Every binding below 13, by number, for a pass that reads the finished LUTs.
    pub(super) fn reads(&self, binding: u32) -> Option<wgpu::BindingResource<'_>> {
        let resource = match binding {
            0..=4 => self.uniforms[binding as usize].as_entire_binding(),
            5 | 6 => wgpu::BindingResource::TextureView(&self.medium[binding as usize - 5]),
            7 => wgpu::BindingResource::Sampler(&self.medium_sampler),
            8..=11 => wgpu::BindingResource::TextureView(&self.views[binding as usize - 8]),
            12 => wgpu::BindingResource::Sampler(&self.lut_sampler),
            _ => return None,
        };
        Some(resource)
    }

    /// Writes the frame's uniforms and records the four LUT passes, in Bevy's order.
    pub fn record(
        &self,
        device: &wgpu::Device,
        queue: &wgpu::Queue,
        encoder: &mut wgpu::CommandEncoder,
        frame: &AtmosphereFrame,
    ) {
        queue.write_buffer(&self.uniforms[0], 0, bytemuck::bytes_of(&frame.atmosphere));
        queue.write_buffer(&self.uniforms[2], 0, bytemuck::bytes_of(&frame.transforms));
        queue.write_buffer(&self.uniforms[3], 0, bytemuck::bytes_of(&frame.view));
        queue.write_buffer(&self.uniforms[4], 0, bytemuck::bytes_of(&frame.lights));
        let s = &self.settings;
        let groups_2d = |[w, h]: [u32; 2]| [w.div_ceil(16), h.div_ceil(16), 1];
        let workgroups = [
            groups_2d(s.transmittance_lut_size),
            [
                s.multiscattering_lut_size[0],
                s.multiscattering_lut_size[1],
                1,
            ],
            groups_2d(s.sky_view_lut_size),
            groups_2d([s.aerial_view_lut_size[0], s.aerial_view_lut_size[1]]),
        ];
        let mut compute = encoder.begin_compute_pass(&wgpu::ComputePassDescriptor {
            label: Some("atmosphere_luts"),
            timestamp_writes: None,
        });
        for ((pass, output), [x, y, z]) in self.passes.iter().zip(&self.views).zip(workgroups) {
            let mut entries: Vec<wgpu::BindGroupEntry> = pass
                .reads
                .iter()
                .filter_map(|&binding| {
                    self.reads(binding)
                        .map(|resource| wgpu::BindGroupEntry { binding, resource })
                })
                .collect();
            entries.push(wgpu::BindGroupEntry {
                binding: OUTPUT,
                resource: wgpu::BindingResource::TextureView(output),
            });
            let group = device.create_bind_group(&wgpu::BindGroupDescriptor {
                label: Some("atmosphere_luts"),
                layout: &pass.layout,
                entries: &entries,
            });
            compute.set_pipeline(&pass.pipeline);
            compute.set_bind_group(0, &group, &[]);
            compute.dispatch_counted(x, y, z);
        }
    }
}

/// The layout entry for a read binding, by its number in `atmosphere_common.wgsl`.
pub(super) fn read_entry(binding: u32, stages: wgpu::ShaderStages) -> wgpu::BindGroupLayoutEntry {
    let filtered = wgpu::TextureSampleType::Float { filterable: true };
    let texture = |view_dimension| wgpu::BindingType::Texture {
        sample_type: filtered,
        view_dimension,
        multisampled: false,
    };
    let ty = match binding {
        0..=4 => wgpu::BindingType::Buffer {
            ty: wgpu::BufferBindingType::Uniform,
            has_dynamic_offset: false,
            min_binding_size: None,
        },
        7 | 12 => wgpu::BindingType::Sampler(wgpu::SamplerBindingType::Filtering),
        11 => texture(wgpu::TextureViewDimension::D3),
        _ => texture(wgpu::TextureViewDimension::D2),
    };
    wgpu::BindGroupLayoutEntry {
        binding,
        visibility: stages,
        ty,
        count: None,
    }
}

fn pass(
    device: &wgpu::Device,
    source: &str,
    reads: &'static [u32],
    volume: bool,
    label: &str,
) -> Pass {
    let mut entries: Vec<wgpu::BindGroupLayoutEntry> = reads
        .iter()
        .map(|&b| read_entry(b, wgpu::ShaderStages::COMPUTE))
        .collect();
    entries.push(wgpu::BindGroupLayoutEntry {
        binding: OUTPUT,
        visibility: wgpu::ShaderStages::COMPUTE,
        ty: wgpu::BindingType::StorageTexture {
            access: wgpu::StorageTextureAccess::WriteOnly,
            format: LUT_FORMAT,
            view_dimension: match volume {
                true => wgpu::TextureViewDimension::D3,
                false => wgpu::TextureViewDimension::D2,
            },
        },
        count: None,
    });
    let layout = device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
        label: Some(label),
        entries: &entries,
    });
    let module = device.create_shader_module(wgpu::ShaderModuleDescriptor {
        label: Some(label),
        source: wgpu::ShaderSource::Wgsl(format!("{COMMON}\n{source}").into()),
    });
    let pipeline_layout = device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
        label: Some(label),
        bind_group_layouts: &[Some(&layout)],
        immediate_size: 0,
    });
    let pipeline = device.create_compute_pipeline(&wgpu::ComputePipelineDescriptor {
        label: Some(label),
        layout: Some(&pipeline_layout),
        module: &module,
        entry_point: Some("main"),
        compilation_options: Default::default(),
        cache: None,
    });
    Pass {
        pipeline,
        layout,
        reads,
    }
}

fn lut(device: &wgpu::Device, label: &str, [w, h]: [u32; 2], depth: u32) -> wgpu::TextureView {
    let texture = device.create_texture(&wgpu::TextureDescriptor {
        label: Some(label),
        size: wgpu::Extent3d {
            width: w.max(1),
            height: h.max(1),
            depth_or_array_layers: depth.max(1),
        },
        mip_level_count: 1,
        sample_count: 1,
        dimension: match depth > 1 {
            true => wgpu::TextureDimension::D3,
            false => wgpu::TextureDimension::D2,
        },
        format: LUT_FORMAT,
        usage: wgpu::TextureUsages::STORAGE_BINDING | wgpu::TextureUsages::TEXTURE_BINDING,
        view_formats: &[],
    });
    texture.create_view(&wgpu::TextureViewDescriptor::default())
}

/// The medium's density and scattering LUTs, `Rgba32Float` as Bevy has them: Rayleigh's
/// coefficients (~1e-5 per metre) sit below `f16`'s normal range.
fn medium_luts(
    device: &wgpu::Device,
    queue: &wgpu::Queue,
    medium: &ScatteringMedium,
) -> [wgpu::TextureView; 2] {
    let n = medium.falloff_resolution.max(1);
    let m = medium.phase_resolution.max(1);
    [
        ("atmosphere_density_lut", medium.density_texels(), 2),
        ("atmosphere_scattering_lut", medium.scattering_texels(), m),
    ]
    .map(|(label, texels, rows)| {
        let size = wgpu::Extent3d {
            width: n,
            height: rows,
            depth_or_array_layers: 1,
        };
        let texture = device.create_texture(&wgpu::TextureDescriptor {
            label: Some(label),
            size,
            mip_level_count: 1,
            sample_count: 1,
            dimension: wgpu::TextureDimension::D2,
            format: wgpu::TextureFormat::Rgba32Float,
            usage: wgpu::TextureUsages::TEXTURE_BINDING | wgpu::TextureUsages::COPY_DST,
            view_formats: &[],
        });
        queue.write_texture(
            texture.as_image_copy(),
            bytemuck::cast_slice(&texels),
            wgpu::TexelCopyBufferLayout {
                offset: 0,
                bytes_per_row: Some(n * 16),
                rows_per_image: Some(rows),
            },
            size,
        );
        texture.create_view(&wgpu::TextureViewDescriptor::default())
    })
}

//! The four LUTs of Bevy's `atmosphere_luts` node: transmittance, multiscattering, sky-view and
//! the aerial-view froxel volume, rebuilt by compute every frame.

use kooch_core::gpu::count::CountedCompute as _;

use glam::Vec3;

use super::medium::{EARTH_ATMOSPHERE_HEIGHT, ScatteringMedium};
use super::uniforms::{
    AtmosphereSettings, AtmosphereUniform, LightsUniform, TransformsUniform, ViewUniform,
};

pub(super) const COMMON: &str = include_str!("../../shaders/atmosphere_common.wgsl");
pub(super) const TRANSMITTANCE: &str = include_str!("../../shaders/atmosphere_transmittance.wgsl");
pub(super) const MULTISCATTERING: &str =
    include_str!("../../shaders/atmosphere_multiscattering.wgsl");
pub(super) const SKY_VIEW: &str = include_str!("../../shaders/atmosphere_sky_view.wgsl");
pub(super) const AERIAL_VIEW: &str = include_str!("../../shaders/atmosphere_aerial_view.wgsl");
pub(super) const AMBIENT: &str = include_str!("../../shaders/atmosphere_ambient.wgsl");

/// Binding 13 is each pass's output.
pub(super) const OUTPUT: u32 = 13;

/// What each pass reads, besides its output. A texture bound as sampled and as storage in one
/// dispatch is a usage conflict, so each pass binds only these (the tests check them against naga).
pub(super) const TRANSMITTANCE_READS: &[u32] = &[0, 1, 5, 7];
pub(super) const MULTISCATTERING_READS: &[u32] = &[0, 1, 5, 7, 8, 12];
pub(super) const SKY_VIEW_READS: &[u32] = &[0, 1, 2, 3, 4, 5, 6, 7, 8, 9, 12];
pub(super) const AERIAL_VIEW_READS: &[u32] = &[0, 1, 3, 4, 5, 6, 7, 8, 9, 12];
pub(super) const AMBIENT_READS: &[u32] = &[0, 1, 2, 3, 10, 12];

const LUT_FORMAT: wgpu::TextureFormat = wgpu::TextureFormat::Rgba16Float;

/// A planet's atmosphere, its sky's colour and where it covers the screen, as
/// `[min_u, min_v, max_u, max_v]`.
#[derive(Clone, Copy, Debug)]
pub struct AtmosphereLayer {
    pub atmosphere: AtmosphereUniform,
    pub sky_color: Vec3,
    pub bounds: [f32; 4],
}

/// One frame of input for the LUTs.
pub struct AtmosphereFrame {
    /// The atmosphere around the camera, which draws the sky.
    pub primary: Option<AtmosphereLayer>,
    /// Every other one, far to near.
    pub shells: Vec<AtmosphereLayer>,
    pub transforms: TransformsUniform,
    pub view: ViewUniform,
    pub lights: LightsUniform,
}

/// Which LUT set each of the frame's atmospheres reads, by index into the pool.
pub(super) struct Slots {
    pub primary: Option<usize>,
    pub shells: Vec<usize>,
}

struct Pass {
    pipeline: wgpu::ComputePipeline,
    layout: wgpu::BindGroupLayout,
    reads: &'static [u32],
}

/// The view-independent LUTs of one atmosphere, rebuilt only when its shape changes.
pub(super) struct PlanetLuts {
    atmosphere: wgpu::Buffer,
    medium: [wgpu::TextureView; 2],
    transmittance: wgpu::TextureView,
    multiscattering: wgpu::TextureView,
    shape: Option<[f32; 9]>,
}

pub struct AtmosphereLuts {
    settings: AtmosphereSettings,
    /// Transmittance, multiscattering, sky-view, aerial-view, then the GI's sky ambient.
    passes: [Pass; 5],
    /// Settings, transforms, view and lights: bindings 1 to 4.
    shared: [wgpu::Buffer; 4],
    medium_sampler: wgpu::Sampler,
    lut_sampler: wgpu::Sampler,
    sky_view: wgpu::TextureView,
    aerial_view: wgpu::TextureView,
    /// The primary's sky as `SurfelFrame::sky`: linear radiance, copied into the GI's uniform.
    ambient: wgpu::Buffer,
    planets: Vec<PlanetLuts>,
}

fn uniform(device: &wgpu::Device, label: &str, size: usize) -> wgpu::Buffer {
    device.create_buffer(&wgpu::BufferDescriptor {
        label: Some(label),
        size: size as u64,
        usage: wgpu::BufferUsages::UNIFORM | wgpu::BufferUsages::COPY_DST,
        mapped_at_creation: false,
    })
}

/// What a planet's medium, transmittance and multiscattering LUTs depend on.
fn shape(layer: &AtmosphereLayer) -> [f32; 9] {
    let a = &layer.atmosphere;
    let [r, g, b] = a.ground_albedo;
    let [sr, sg, sb] = layer.sky_color.to_array();
    [
        a.inner_radius,
        a.outer_radius,
        a.medium_scale,
        r,
        g,
        b,
        sr,
        sg,
        sb,
    ]
}

impl PlanetLuts {
    fn new(device: &wgpu::Device, queue: &wgpu::Queue, settings: &AtmosphereSettings) -> Self {
        let [tw, th] = settings.transmittance_lut_size;
        let [mw, mh] = settings.multiscattering_lut_size;
        Self {
            atmosphere: uniform(device, "atmosphere", size_of::<AtmosphereUniform>()),
            medium: medium_luts(device, queue, &ScatteringMedium::default()),
            transmittance: lut(device, "atmosphere_transmittance_lut", [tw, th], 1),
            multiscattering: lut(device, "atmosphere_multiscattering_lut", [mw, mh], 1),
            shape: None,
        }
    }
}

impl AtmosphereLuts {
    pub fn new(device: &wgpu::Device, queue: &wgpu::Queue, settings: AtmosphereSettings) -> Self {
        let texture = |view_dimension| wgpu::BindingType::StorageTexture {
            access: wgpu::StorageTextureAccess::WriteOnly,
            format: LUT_FORMAT,
            view_dimension,
        };
        let flat = texture(wgpu::TextureViewDimension::D2);
        // Each pass names its output: a `const` is copied at every use, so its address identifies nothing.
        let passes = [
            (
                TRANSMITTANCE,
                TRANSMITTANCE_READS,
                flat,
                "atmosphere_transmittance",
            ),
            (
                MULTISCATTERING,
                MULTISCATTERING_READS,
                flat,
                "atmosphere_multiscattering",
            ),
            (SKY_VIEW, SKY_VIEW_READS, flat, "atmosphere_sky_view"),
            (
                AERIAL_VIEW,
                AERIAL_VIEW_READS,
                texture(wgpu::TextureViewDimension::D3),
                "atmosphere_aerial_view",
            ),
            (
                AMBIENT,
                AMBIENT_READS,
                wgpu::BindingType::Buffer {
                    ty: wgpu::BufferBindingType::Storage { read_only: false },
                    has_dynamic_offset: false,
                    min_binding_size: None,
                },
                "atmosphere_ambient",
            ),
        ]
        .map(|(source, reads, output, label)| pass(device, source, reads, output, label));
        let shared = [
            uniform(
                device,
                "atmosphere_settings",
                size_of::<AtmosphereSettings>(),
            ),
            uniform(
                device,
                "atmosphere_transforms",
                size_of::<TransformsUniform>(),
            ),
            uniform(device, "atmosphere_view", size_of::<ViewUniform>()),
            uniform(device, "atmosphere_lights", size_of::<LightsUniform>()),
        ];
        queue.write_buffer(&shared[0], 0, bytemuck::bytes_of(&settings));
        let [aw, ah, ad] = settings.aerial_view_lut_size;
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
            shared,
            medium_sampler: linear("atmosphere_medium"),
            lut_sampler: linear("atmosphere_luts"),
            sky_view: lut(
                device,
                "atmosphere_sky_view_lut",
                settings.sky_view_lut_size,
                1,
            ),
            aerial_view: lut(device, "atmosphere_aerial_view_lut", [aw, ah], ad),
            ambient: device.create_buffer(&wgpu::BufferDescriptor {
                label: Some("atmosphere_ambient"),
                size: size_of::<[[f32; 4]; 4]>() as u64,
                usage: wgpu::BufferUsages::STORAGE | wgpu::BufferUsages::COPY_SRC,
                mapped_at_creation: false,
            }),
            planets: Vec::new(),
        }
    }

    /// The primary's sky radiance for the GI, rewritten each frame one draws.
    pub(super) fn ambient(&self) -> &wgpu::Buffer {
        &self.ambient
    }

    pub(super) fn planet(&self, slot: usize) -> Option<&PlanetLuts> {
        self.planets.get(slot)
    }

    pub(super) fn reads<'a>(
        &'a self,
        planet: &'a PlanetLuts,
        binding: u32,
    ) -> Option<wgpu::BindingResource<'a>> {
        let view = wgpu::BindingResource::TextureView;
        let resource = match binding {
            0 => planet.atmosphere.as_entire_binding(),
            1..=4 => self.shared[binding as usize - 1].as_entire_binding(),
            5 | 6 => view(&planet.medium[binding as usize - 5]),
            7 => wgpu::BindingResource::Sampler(&self.medium_sampler),
            8 => view(&planet.transmittance),
            9 => view(&planet.multiscattering),
            10 => view(&self.sky_view),
            11 => view(&self.aerial_view),
            12 => wgpu::BindingResource::Sampler(&self.lut_sampler),
            _ => return None,
        };
        Some(resource)
    }

    /// The pool entry for an atmosphere: one already built for its shape, else any left this frame,
    /// else a new one. `taken` marks the entries handed out.
    fn slot(
        &mut self,
        device: &wgpu::Device,
        queue: &wgpu::Queue,
        shape: [f32; 9],
        taken: &mut Vec<bool>,
    ) -> usize {
        taken.resize(self.planets.len(), false);
        let free = |i: &usize| !taken[*i];
        let slot = (0..self.planets.len())
            .filter(free)
            .find(|&i| self.planets[i].shape == Some(shape))
            .or_else(|| (0..self.planets.len()).find(free))
            .unwrap_or_else(|| {
                self.planets
                    .push(PlanetLuts::new(device, queue, &self.settings));
                taken.push(false);
                self.planets.len() - 1
            });
        taken[slot] = true;
        slot
    }

    /// Writes the frame's uniforms and records Bevy's LUT passes: transmittance and
    /// multiscattering for each atmosphere whose shape changed, then the primary's sky-view and
    /// aerial-view.
    pub(super) fn record(
        &mut self,
        device: &wgpu::Device,
        queue: &wgpu::Queue,
        encoder: &mut wgpu::CommandEncoder,
        frame: &AtmosphereFrame,
    ) -> Slots {
        queue.write_buffer(&self.shared[1], 0, bytemuck::bytes_of(&frame.transforms));
        queue.write_buffer(&self.shared[2], 0, bytemuck::bytes_of(&frame.view));
        queue.write_buffer(&self.shared[3], 0, bytemuck::bytes_of(&frame.lights));
        let mut taken = Vec::new();
        let mut assign = |luts: &mut Self, layer: &AtmosphereLayer| {
            let slot = luts.slot(device, queue, shape(layer), &mut taken);
            queue.write_buffer(
                &luts.planets[slot].atmosphere,
                0,
                bytemuck::bytes_of(&layer.atmosphere),
            );
            slot
        };
        let primary = frame.primary.as_ref().map(|a| assign(self, a));
        // Bevy's aerial-view depth is for a 100 km atmosphere; a thinner one gets its froxels closer.
        if let Some(atmosphere) = frame.primary.as_ref().map(|p| &p.atmosphere) {
            let height = atmosphere.outer_radius - atmosphere.inner_radius;
            let settings = AtmosphereSettings {
                aerial_view_lut_max_distance: self.settings.aerial_view_lut_max_distance
                    * (height / EARTH_ATMOSPHERE_HEIGHT).min(1.0),
                ..self.settings
            };
            queue.write_buffer(&self.shared[0], 0, bytemuck::bytes_of(&settings));
        }
        let shells: Vec<usize> = frame
            .shells
            .iter()
            .map(|shell| assign(self, shell))
            .collect();

        let s = &self.settings;
        let groups_2d = |[w, h]: [u32; 2]| [w.div_ceil(16), h.div_ceil(16), 1];
        let [ms_x, ms_y] = s.multiscattering_lut_size;
        let workgroups = [
            groups_2d(s.transmittance_lut_size),
            [ms_x, ms_y, 1],
            groups_2d(s.sky_view_lut_size),
            groups_2d([s.aerial_view_lut_size[0], s.aerial_view_lut_size[1]]),
            [1, 1, 1],
        ];
        let mut work: Vec<(usize, usize)> = Vec::new();
        for (slot, layer) in primary
            .iter()
            .zip(frame.primary.iter())
            .chain(shells.iter().zip(frame.shells.iter()))
        {
            let wanted = Some(shape(layer));
            if let Some(planet) = self.planets.get_mut(*slot)
                && planet.shape != wanted
            {
                planet.shape = wanted;
                let medium = ScatteringMedium::with_sky(layer.sky_color);
                planet.medium = medium_luts(device, queue, &medium);
                work.extend([(0, *slot), (1, *slot)]);
            }
        }
        if let Some(slot) = primary {
            work.extend([(2, slot), (4, slot), (3, slot)]);
        }
        let groups: Vec<wgpu::BindGroup> = work
            .iter()
            .filter_map(|&(pass, slot)| self.group(device, pass, slot))
            .collect();
        let mut compute = encoder.begin_compute_pass(&wgpu::ComputePassDescriptor {
            label: Some("atmosphere_luts"),
            timestamp_writes: None,
        });
        for (&(pass, _), group) in work.iter().zip(&groups) {
            let [x, y, z] = workgroups[pass];
            compute.set_pipeline(&self.passes[pass].pipeline);
            compute.set_bind_group(0, group, &[]);
            compute.dispatch_counted(x, y, z);
        }
        Slots { primary, shells }
    }

    fn group(&self, device: &wgpu::Device, pass: usize, slot: usize) -> Option<wgpu::BindGroup> {
        let planet = self.planets.get(slot)?;
        let layout = &self.passes.get(pass)?;
        let view = wgpu::BindingResource::TextureView;
        let output = match pass {
            0 => view(&planet.transmittance),
            1 => view(&planet.multiscattering),
            2 => view(&self.sky_view),
            3 => view(&self.aerial_view),
            _ => self.ambient.as_entire_binding(),
        };
        let mut entries: Vec<wgpu::BindGroupEntry> = layout
            .reads
            .iter()
            .filter_map(|&binding| {
                self.reads(planet, binding)
                    .map(|resource| wgpu::BindGroupEntry { binding, resource })
            })
            .collect();
        entries.push(wgpu::BindGroupEntry {
            binding: OUTPUT,
            resource: output,
        });
        Some(device.create_bind_group(&wgpu::BindGroupDescriptor {
            label: Some("atmosphere_luts"),
            layout: &layout.layout,
            entries: &entries,
        }))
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
    output: wgpu::BindingType,
    label: &str,
) -> Pass {
    let mut entries: Vec<wgpu::BindGroupLayoutEntry> = reads
        .iter()
        .map(|&b| read_entry(b, wgpu::ShaderStages::COMPUTE))
        .collect();
    entries.push(wgpu::BindGroupLayoutEntry {
        binding: OUTPUT,
        visibility: wgpu::ShaderStages::COMPUTE,
        ty: output,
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

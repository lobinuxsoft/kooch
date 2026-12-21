//! The occlusion's compute passes: depth mips, the visibility-bitmask trace with its near bounce,
//! the denoise, the temporal accumulation.

use bytemuck::{Pod, Zeroable};
use glam::{Mat4, Vec3, Vec4};
use kooch_core::gpu::count::CountedCompute as _;

use super::AoSettings;
use super::targets::{AoTargets, DEPTH_MIPS};

const COMMON: &str = include_str!("../../shaders/ao_common.wgsl");
const DEPTH: &str = include_str!("../../shaders/ao_depth.wgsl");
const TRACE: &str = include_str!("../../shaders/ao_trace.wgsl");
const DENOISE: &str = include_str!("../../shaders/ao_denoise.wgsl");
const TEMPORAL: &str = include_str!("../../shaders/ao_temporal.wgsl");
const HILBERT_WIDTH: u16 = 64;

/// Mirrors `AoFrame` in `ao_common.wgsl`.
#[repr(C)]
#[derive(Clone, Copy, Pod, Zeroable)]
struct AoFrame {
    world_from_clip: [[f32; 4]; 4],
    clip_from_world: [[f32; 4]; 4],
    eye: [f32; 4],
    right: [f32; 4],
    up: [f32; 4],
    size: [f32; 4],
    tune: [f32; 4],
    last_clip: [[f32; 4]; 4],
    last_eye: [f32; 4],
    history: [f32; 4],
}

pub struct AoPass {
    depth: wgpu::ComputePipeline,
    trace: wgpu::ComputePipeline,
    denoise: wgpu::ComputePipeline,
    temporal: wgpu::ComputePipeline,
    layouts: [wgpu::BindGroupLayout; 4],
    uniform: wgpu::Buffer,
    sampler: wgpu::Sampler,
    hilbert: wgpu::TextureView,
    /// Bound for the radiance when the view has none: black, and the bounce is switched off.
    no_radiance: wgpu::TextureView,
}

fn texture(binding: u32, sample_type: wgpu::TextureSampleType) -> wgpu::BindGroupLayoutEntry {
    wgpu::BindGroupLayoutEntry {
        binding,
        visibility: wgpu::ShaderStages::COMPUTE,
        ty: wgpu::BindingType::Texture {
            sample_type,
            view_dimension: wgpu::TextureViewDimension::D2,
            multisampled: false,
        },
        count: None,
    }
}

fn storage(binding: u32, format: wgpu::TextureFormat) -> wgpu::BindGroupLayoutEntry {
    wgpu::BindGroupLayoutEntry {
        binding,
        visibility: wgpu::ShaderStages::COMPUTE,
        ty: wgpu::BindingType::StorageTexture {
            access: wgpu::StorageTextureAccess::WriteOnly,
            format,
            view_dimension: wgpu::TextureViewDimension::D2,
        },
        count: None,
    }
}

fn tex(binding: u32, view: &wgpu::TextureView) -> wgpu::BindGroupEntry<'_> {
    wgpu::BindGroupEntry {
        binding,
        resource: wgpu::BindingResource::TextureView(view),
    }
}

fn sampler(binding: u32) -> wgpu::BindGroupLayoutEntry {
    wgpu::BindGroupLayoutEntry {
        binding,
        visibility: wgpu::ShaderStages::COMPUTE,
        ty: wgpu::BindingType::Sampler(wgpu::SamplerBindingType::NonFiltering),
        count: None,
    }
}

fn pipeline(
    device: &wgpu::Device,
    layout: &wgpu::BindGroupLayout,
    source: &str,
    entry: &str,
) -> wgpu::ComputePipeline {
    let module = device.create_shader_module(wgpu::ShaderModuleDescriptor {
        label: Some(entry),
        source: wgpu::ShaderSource::Wgsl(format!("{COMMON}\n{source}").into()),
    });
    let layout = device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
        label: Some(entry),
        bind_group_layouts: &[Some(layout)],
        immediate_size: 0,
    });
    device.create_compute_pipeline(&wgpu::ComputePipelineDescriptor {
        label: Some(entry),
        layout: Some(&layout),
        module: &module,
        entry_point: Some(entry),
        compilation_options: Default::default(),
        cache: None,
    })
}

/// Where `(x, y)` falls along a Hilbert curve over the LUT: neighbours get distant noise, so the
/// denoise sees independent samples (Bevy, MIT/Apache).
fn hilbert_index(mut x: u16, mut y: u16) -> u16 {
    let mut index = 0;
    let mut level: u16 = HILBERT_WIDTH / 2;
    while level > 0 {
        let region_x = u16::from(x & level > 0);
        let region_y = u16::from(y & level > 0);
        index += level * level * ((3 * region_x) ^ region_y);
        if region_y == 0 {
            if region_x == 1 {
                x = HILBERT_WIDTH - 1 - x;
                y = HILBERT_WIDTH - 1 - y;
            }
            std::mem::swap(&mut x, &mut y);
        }
        level /= 2;
    }
    index
}

fn hilbert_lut(device: &wgpu::Device, queue: &wgpu::Queue) -> wgpu::TextureView {
    let side = u32::from(HILBERT_WIDTH);
    let texture = device.create_texture(&wgpu::TextureDescriptor {
        label: Some("ao_hilbert_lut"),
        size: wgpu::Extent3d {
            width: side,
            height: side,
            depth_or_array_layers: 1,
        },
        mip_level_count: 1,
        sample_count: 1,
        dimension: wgpu::TextureDimension::D2,
        format: wgpu::TextureFormat::R16Uint,
        usage: wgpu::TextureUsages::TEXTURE_BINDING | wgpu::TextureUsages::COPY_DST,
        view_formats: &[],
    });
    let data: Vec<u16> = (0..HILBERT_WIDTH)
        .flat_map(|x| (0..HILBERT_WIDTH).map(move |y| hilbert_index(x, y)))
        .collect();
    queue.write_texture(
        texture.as_image_copy(),
        bytemuck::cast_slice(&data),
        wgpu::TexelCopyBufferLayout {
            offset: 0,
            bytes_per_row: Some(side * 2),
            rows_per_image: None,
        },
        texture.size(),
    );
    texture.create_view(&wgpu::TextureViewDescriptor::default())
}

impl AoPass {
    pub fn new(device: &wgpu::Device, queue: &wgpu::Queue) -> Self {
        let float = wgpu::TextureSampleType::Float { filterable: false };
        let r32 = wgpu::TextureFormat::R32Float;
        let lit = wgpu::TextureFormat::Rgba16Float;
        let mut depth_entries = vec![texture(0, wgpu::TextureSampleType::Depth)];
        depth_entries.extend((1..=DEPTH_MIPS).map(|b| storage(b, r32)));
        depth_entries.push(sampler(6));
        let frame = wgpu::BindGroupLayoutEntry {
            binding: 0,
            visibility: wgpu::ShaderStages::COMPUTE,
            ty: wgpu::BindingType::Buffer {
                ty: wgpu::BufferBindingType::Uniform,
                has_dynamic_offset: false,
                min_binding_size: None,
            },
            count: None,
        };
        let trace_entries = [
            frame,
            texture(1, float),
            texture(2, wgpu::TextureSampleType::Uint),
            storage(3, lit),
            storage(4, wgpu::TextureFormat::R32Uint),
            sampler(5),
            texture(6, float),
        ];
        let denoise_entries = [
            texture(0, float),
            texture(1, wgpu::TextureSampleType::Uint),
            storage(2, lit),
            sampler(3),
        ];
        let temporal_entries = [
            frame,
            texture(1, float),
            texture(2, float),
            texture(3, float),
            storage(4, wgpu::TextureFormat::Rg32Float),
            texture(5, float),
            storage(6, lit),
        ];
        let layouts = [
            &depth_entries[..],
            &trace_entries[..],
            &denoise_entries[..],
            &temporal_entries[..],
        ]
        .map(|entries| {
            device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
                label: Some("ao"),
                entries,
            })
        });
        Self {
            depth: pipeline(device, &layouts[0], DEPTH, "ao_depth"),
            trace: pipeline(device, &layouts[1], TRACE, "ao_trace"),
            denoise: pipeline(device, &layouts[2], DENOISE, "ao_denoise"),
            temporal: pipeline(device, &layouts[3], TEMPORAL, "ao_temporal"),
            layouts,
            uniform: device.create_buffer(&wgpu::BufferDescriptor {
                label: Some("ao_frame"),
                size: std::mem::size_of::<AoFrame>() as u64,
                usage: wgpu::BufferUsages::UNIFORM | wgpu::BufferUsages::COPY_DST,
                mapped_at_creation: false,
            }),
            sampler: device.create_sampler(&wgpu::SamplerDescriptor {
                label: Some("ao_point_clamp"),
                ..Default::default()
            }),
            hilbert: hilbert_lut(device, queue),
            no_radiance: black(device, queue),
        }
    }

    /// Records the passes over `depth`, a reversed-Z depth drawn with `clip_from_world`.
    #[allow(clippy::too_many_arguments)]
    pub fn record(
        &mut self,
        device: &wgpu::Device,
        queue: &wgpu::Queue,
        encoder: &mut wgpu::CommandEncoder,
        targets: &mut Option<AoTargets>,
        depth: &wgpu::TextureView,
        radiance: Option<&wgpu::TextureView>,
        size: (u32, u32),
        clip_from_world: Mat4,
        eye: Vec3,
        settings: &AoSettings,
    ) {
        if targets.as_ref().is_none_or(|t| t.size != size) {
            *targets = Some(AoTargets::new(device, size));
        }
        let Some(targets) = targets.as_mut() else {
            return;
        };
        targets.flip ^= 1;
        targets.frame = targets.frame.wrapping_add(1);
        let (last_clip, last_eye) = targets.last.unwrap_or((clip_from_world, eye));
        let world_from_clip = clip_from_world.inverse();
        let at = |x: f32, y: f32| {
            let p = world_from_clip * Vec4::new(x, y, 0.5, 1.0);
            p.truncate() / p.w
        };
        let centre = at(0.0, 0.0);
        let right = (at(1.0, 0.0) - centre).normalize_or_zero();
        let up = (at(0.0, 1.0) - centre).normalize_or_zero();
        let (slices, samples) = settings.taps();
        let (w, h) = (size.0.max(1) as f32, size.1.max(1) as f32);
        let frame = AoFrame {
            world_from_clip: world_from_clip.to_cols_array_2d(),
            clip_from_world: clip_from_world.to_cols_array_2d(),
            eye: eye.extend(0.0).to_array(),
            right: right.extend(0.0).to_array(),
            up: up.extend(0.0).to_array(),
            size: [w, h, 1.0 / w, 1.0 / h],
            tune: [
                settings.radius,
                settings.thickness,
                slices as f32,
                samples as f32,
            ],
            last_clip: last_clip.to_cols_array_2d(),
            last_eye: last_eye.extend(0.0).to_array(),
            history: [
                f32::from(u8::from(targets.last.is_some())),
                (targets.frame % 64) as f32,
                // Without last frame's image there is nothing to bounce.
                if targets.last.is_some() && radiance.is_some() {
                    settings.bounce.clamp(0.0, 2.0)
                } else {
                    0.0
                },
                0.0,
            ],
        };
        targets.last = Some((clip_from_world, eye));
        let targets = &*targets;
        let uniform = || wgpu::BindGroupEntry {
            binding: 0,
            resource: self.uniform.as_entire_binding(),
        };
        queue.write_buffer(&self.uniform, 0, bytemuck::bytes_of(&frame));

        let smp = |binding: u32| wgpu::BindGroupEntry {
            binding,
            resource: wgpu::BindingResource::Sampler(&self.sampler),
        };
        let mut depth_entries = vec![tex(0, depth)];
        depth_entries.extend((0..DEPTH_MIPS).map(|m| tex(m + 1, &targets.depth_mips[m as usize])));
        depth_entries.push(smp(6));
        let groups = [
            depth_entries,
            vec![
                uniform(),
                tex(1, &targets.depth),
                tex(2, &self.hilbert),
                tex(3, &targets.noisy),
                tex(4, &targets.edges),
                smp(5),
                tex(6, radiance.unwrap_or(&self.no_radiance)),
            ],
            vec![
                tex(0, &targets.noisy),
                tex(1, &targets.edges),
                tex(2, &targets.denoised),
                smp(3),
            ],
            vec![
                uniform(),
                tex(1, &targets.depth),
                tex(2, &targets.denoised),
                tex(3, &targets.history[targets.flip ^ 1]),
                tex(4, &targets.history[targets.flip]),
                tex(5, &targets.lit[targets.flip ^ 1]),
                tex(6, &targets.lit[targets.flip]),
            ],
        ];
        let groups: Vec<wgpu::BindGroup> = groups
            .iter()
            .zip(&self.layouts)
            .map(|(entries, layout)| {
                device.create_bind_group(&wgpu::BindGroupDescriptor {
                    label: Some("ao"),
                    layout,
                    entries,
                })
            })
            .collect();

        let mut pass = encoder.begin_compute_pass(&wgpu::ComputePassDescriptor {
            label: Some("ao"),
            timestamp_writes: None,
        });
        let steps = [
            (&self.depth, 16u32),
            (&self.trace, 8u32),
            (&self.denoise, 8u32),
            (&self.temporal, 8u32),
        ];
        for ((pipeline, tile), group) in steps.into_iter().zip(&groups) {
            pass.set_pipeline(pipeline);
            pass.set_bind_group(0, group, &[]);
            pass.dispatch_counted(size.0.div_ceil(tile), size.1.div_ceil(tile), 1);
        }
    }
}

fn black(device: &wgpu::Device, queue: &wgpu::Queue) -> wgpu::TextureView {
    let texture = device.create_texture(&wgpu::TextureDescriptor {
        label: Some("ao_no_radiance"),
        size: wgpu::Extent3d {
            width: 1,
            height: 1,
            depth_or_array_layers: 1,
        },
        mip_level_count: 1,
        sample_count: 1,
        dimension: wgpu::TextureDimension::D2,
        format: wgpu::TextureFormat::Rgba16Float,
        usage: wgpu::TextureUsages::TEXTURE_BINDING | wgpu::TextureUsages::COPY_DST,
        view_formats: &[],
    });
    queue.write_texture(
        texture.as_image_copy(),
        &[0u8; 8],
        wgpu::TexelCopyBufferLayout {
            offset: 0,
            bytes_per_row: Some(8),
            rows_per_image: None,
        },
        texture.size(),
    );
    texture.create_view(&wgpu::TextureViewDescriptor::default())
}

#[cfg(test)]
mod tests;

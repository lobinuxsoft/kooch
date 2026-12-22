//! The far layer's light pass (#2153): one level a frame, so a sun that moves reaches the whole
//! clipmap within [`FAR_LEVELS`] frames for the cost of one level.

use bytemuck::{Pod, Zeroable};
use glam::Vec3;
use kooch_core::gpu::count::CountedCompute as _;

use super::far::{FAR_FORMAT, FAR_LEVELS, FAR_SIDE, GiFar};

pub(super) const SOURCE: &str = concat!(
    include_str!("../../shaders/gi_far_common.wgsl"),
    include_str!("../../shaders/gi_far.wgsl"),
);
/// Uniform slots, 256 bytes apart: one a level, so two views in a frame never share one.
const SLOT: u64 = 256;

/// Mirrors `FarStep` in `gi_far.wgsl`.
#[repr(C)]
#[derive(Clone, Copy, Debug, Default, Pod, Zeroable)]
struct FarStep {
    sun: [f32; 4],
    level: u32,
    albedo: f32,
    _pad: [u32; 2],
}

pub struct FarPass {
    pipeline: wgpu::ComputePipeline,
    layout: wgpu::BindGroupLayout,
    steps: wgpu::Buffer,
    cursor: usize,
}

impl FarPass {
    pub fn new(device: &wgpu::Device) -> Self {
        let module = device.create_shader_module(wgpu::ShaderModuleDescriptor {
            label: Some("gi_far"),
            source: wgpu::ShaderSource::Wgsl(SOURCE.into()),
        });
        let uniform = |binding| wgpu::BindGroupLayoutEntry {
            binding,
            visibility: wgpu::ShaderStages::COMPUTE,
            ty: wgpu::BindingType::Buffer {
                ty: wgpu::BufferBindingType::Uniform,
                has_dynamic_offset: false,
                min_binding_size: None,
            },
            count: None,
        };
        let array = |binding| wgpu::BindGroupLayoutEntry {
            binding,
            visibility: wgpu::ShaderStages::COMPUTE,
            ty: wgpu::BindingType::Texture {
                sample_type: wgpu::TextureSampleType::Float { filterable: false },
                view_dimension: wgpu::TextureViewDimension::D2Array,
                multisampled: false,
            },
            count: None,
        };
        let layout = device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
            label: Some("gi_far"),
            entries: &[
                uniform(0),
                uniform(1),
                array(2),
                array(3),
                wgpu::BindGroupLayoutEntry {
                    binding: 4,
                    visibility: wgpu::ShaderStages::COMPUTE,
                    ty: wgpu::BindingType::StorageTexture {
                        access: wgpu::StorageTextureAccess::WriteOnly,
                        format: FAR_FORMAT,
                        view_dimension: wgpu::TextureViewDimension::D2,
                    },
                    count: None,
                },
            ],
        });
        let pipeline_layout = device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
            label: Some("gi_far"),
            bind_group_layouts: &[Some(&layout)],
            immediate_size: 0,
        });
        let pipeline = device.create_compute_pipeline(&wgpu::ComputePipelineDescriptor {
            label: Some("gi_far_light"),
            layout: Some(&pipeline_layout),
            module: &module,
            entry_point: Some("far_light_main"),
            compilation_options: Default::default(),
            cache: None,
        });
        let steps = device.create_buffer(&wgpu::BufferDescriptor {
            label: Some("gi_far_step"),
            size: SLOT * FAR_LEVELS as u64,
            usage: wgpu::BufferUsages::UNIFORM | wgpu::BufferUsages::COPY_DST,
            mapped_at_creation: false,
        });
        Self {
            pipeline,
            layout,
            steps,
            cursor: 0,
        }
    }

    /// Lights the next level: `sun` is where the sun's light travels, as the shading has it.
    pub fn record(
        &mut self,
        device: &wgpu::Device,
        queue: &wgpu::Queue,
        encoder: &mut wgpu::CommandEncoder,
        far: &GiFar,
        sun: Option<Vec3>,
        albedo: f32,
    ) {
        let level = self.cursor;
        self.cursor = (self.cursor + 1) % FAR_LEVELS;
        let Some(target) = far.scratch(level) else {
            return;
        };
        let toward = sun.map_or([0.0; 4], |d| (-d).extend(1.0).to_array());
        let offset = SLOT * level as u64;
        queue.write_buffer(
            &self.steps,
            offset,
            bytemuck::bytes_of(&FarStep {
                sun: toward,
                level: level as u32,
                albedo: albedo.clamp(0.0, 1.0),
                _pad: [0; 2],
            }),
        );
        let bound = device.create_bind_group(&wgpu::BindGroupDescriptor {
            label: Some("gi_far"),
            layout: &self.layout,
            entries: &[
                wgpu::BindGroupEntry {
                    binding: 0,
                    resource: far.uniform().as_entire_binding(),
                },
                wgpu::BindGroupEntry {
                    binding: 1,
                    resource: wgpu::BindingResource::Buffer(wgpu::BufferBinding {
                        buffer: &self.steps,
                        offset,
                        size: wgpu::BufferSize::new(std::mem::size_of::<FarStep>() as u64),
                    }),
                },
                wgpu::BindGroupEntry {
                    binding: 2,
                    resource: wgpu::BindingResource::TextureView(far.heights()),
                },
                wgpu::BindGroupEntry {
                    binding: 3,
                    resource: wgpu::BindingResource::TextureView(far.light()),
                },
                wgpu::BindGroupEntry {
                    binding: 4,
                    resource: wgpu::BindingResource::TextureView(target),
                },
            ],
        });
        {
            let mut pass = encoder.begin_compute_pass(&wgpu::ComputePassDescriptor {
                label: Some("gi: far light"),
                timestamp_writes: None,
            });
            pass.set_pipeline(&self.pipeline);
            pass.set_bind_group(0, &bound, &[]);
            pass.dispatch_counted(FAR_SIDE.div_ceil(8), FAR_SIDE.div_ceil(8), 1);
        }
        far.publish(encoder, level);
    }
}

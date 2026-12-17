//! What the visibility buffer holds under one point of a view (#2110): the instance drawn there and
//! how far away, read back a few frames late through a ring, so asking never stalls the frame.

use bytemuck::bytes_of;
use glam::Vec2;
use kooch_core::gpu::count::CountedCompute as _;

use super::{VBUF64_FORMAT, Vbuf64Stage};
use crate::shadow::pages::raster::RasterReadback;

/// Words the pass answers with: hit, axis depth, instance, region, at.x, at.y.
const WORDS: u32 = 6;

/// What a view drew under a point, as the GPU saw it a few frames ago.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct CursorPick {
    /// The point asked about, 0..1 across the view, y down.
    pub at: Vec2,
    /// What was drawn there; `None` over the sky.
    pub hit: Option<PickHit>,
}

/// A drawn surface under a [`CursorPick`].
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct PickHit {
    /// The instance row the pixel belongs to.
    pub instance: u32,
    /// Whether that row is the producer region's: a planet's ground, not an entity's mesh.
    pub region: bool,
    /// From the eye along the view axis, in world units.
    pub depth: f32,
}

#[repr(C)]
#[derive(Copy, Clone, bytemuck::Pod, bytemuck::Zeroable)]
struct PickUbo {
    pixel: [u32; 2],
    at: [f32; 2],
    near: f32,
    rows: u32,
    _pad: [u32; 2],
}

/// The pass, its answer buffer and the ring that brings the answer home.
pub(crate) struct Pick {
    pipeline: wgpu::ComputePipeline,
    bgl: wgpu::BindGroupLayout,
    ubo: wgpu::Buffer,
    answer: wgpu::Buffer,
    ring: RasterReadback,
    kept: kooch_core::gpu::KeptGroups,
}

fn entry(binding: u32, ty: wgpu::BindingType) -> wgpu::BindGroupLayoutEntry {
    wgpu::BindGroupLayoutEntry {
        binding,
        visibility: wgpu::ShaderStages::COMPUTE,
        ty,
        count: None,
    }
}

fn storage(read_only: bool) -> wgpu::BindingType {
    wgpu::BindingType::Buffer {
        ty: wgpu::BufferBindingType::Storage { read_only },
        has_dynamic_offset: false,
        min_binding_size: None,
    }
}

impl Pick {
    pub(crate) fn new(device: &wgpu::Device) -> Self {
        let shader = device.create_shader_module(wgpu::ShaderModuleDescriptor {
            label: Some("meshlet_pick_shader"),
            source: wgpu::ShaderSource::Wgsl(
                include_str!("../../../shaders/meshlet_pick.wgsl").into(),
            ),
        });
        let texture = wgpu::BindingType::StorageTexture {
            access: wgpu::StorageTextureAccess::ReadOnly,
            format: VBUF64_FORMAT,
            view_dimension: wgpu::TextureViewDimension::D2,
        };
        let uniform = wgpu::BindingType::Buffer {
            ty: wgpu::BufferBindingType::Uniform,
            has_dynamic_offset: false,
            min_binding_size: None,
        };
        let bgl = device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
            label: Some("meshlet_pick_bgl"),
            entries: &[
                entry(0, texture),
                entry(1, uniform),
                entry(2, storage(true)),
                entry(3, storage(false)),
            ],
        });
        let layout = device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
            label: Some("meshlet_pick_layout"),
            bind_group_layouts: &[Some(&bgl)],
            immediate_size: 0,
        });
        let pipeline = device.create_compute_pipeline(&wgpu::ComputePipelineDescriptor {
            label: Some("meshlet_pick_pipeline"),
            layout: Some(&layout),
            module: &shader,
            entry_point: Some("pick_main"),
            compilation_options: Default::default(),
            cache: None,
        });
        let ubo = device.create_buffer(&wgpu::BufferDescriptor {
            label: Some("meshlet_pick_ubo"),
            size: std::mem::size_of::<PickUbo>() as u64,
            usage: wgpu::BufferUsages::UNIFORM | wgpu::BufferUsages::COPY_DST,
            mapped_at_creation: false,
        });
        let answer = device.create_buffer(&wgpu::BufferDescriptor {
            label: Some("meshlet_pick_answer"),
            size: u64::from(WORDS) * 4,
            usage: wgpu::BufferUsages::STORAGE | wgpu::BufferUsages::COPY_SRC,
            mapped_at_creation: false,
        });
        Self {
            pipeline,
            bgl,
            ubo,
            answer,
            ring: RasterReadback::new(device, WORDS),
            kept: Default::default(),
        }
    }

    /// The newest answer to land, if one did since the last call. After the submit.
    pub(crate) fn poll(&mut self) -> Option<CursorPick> {
        let (words, _) = self.ring.poll()?;
        let word = |i: usize| words.get(i).copied().unwrap_or(0);
        let at = Vec2::new(f32::from_bits(word(4)), f32::from_bits(word(5)));
        let hit = (word(0) != 0).then(|| PickHit {
            instance: word(2),
            region: word(3) != 0,
            depth: f32::from_bits(word(1)),
        });
        Some(CursorPick { at, hit })
    }
}

impl Vbuf64Stage {
    /// Asks what this frame drew at `at` (0..1 across the view, y down), after the raster.
    /// `rows` is the producer region's row count.
    pub(crate) fn record_pick(
        &self,
        pick: &mut Pick,
        device: &wgpu::Device,
        queue: &wgpu::Queue,
        encoder: &mut wgpu::CommandEncoder,
        visible: &wgpu::Buffer,
        (at, rows): (Vec2, u32),
    ) {
        let (w, h) = self.size;
        if w == 0 || h == 0 || !at.cmpge(Vec2::ZERO).all() || !at.cmplt(Vec2::ONE).all() {
            return;
        }
        // The buffer is the render size, which an upscaling technique keeps below the view's.
        let pixel = [
            ((at.x * w as f32) as u32).min(w - 1),
            ((at.y * h as f32) as u32).min(h - 1),
        ];
        queue.write_buffer(
            &pick.ubo,
            0,
            bytes_of(&PickUbo {
                pixel,
                at: at.to_array(),
                near: self.near,
                rows,
                _pad: [0; 2],
            }),
        );
        let group = pick.kept.get(
            device,
            &wgpu::BindGroupDescriptor {
                label: Some("meshlet_pick_bg"),
                layout: &pick.bgl,
                entries: &[
                    wgpu::BindGroupEntry {
                        binding: 0,
                        resource: wgpu::BindingResource::TextureView(&self.vbuf_view),
                    },
                    wgpu::BindGroupEntry {
                        binding: 1,
                        resource: pick.ubo.as_entire_binding(),
                    },
                    wgpu::BindGroupEntry {
                        binding: 2,
                        resource: visible.as_entire_binding(),
                    },
                    wgpu::BindGroupEntry {
                        binding: 3,
                        resource: pick.answer.as_entire_binding(),
                    },
                ],
            },
        );
        {
            let mut pass = encoder.begin_compute_pass(&wgpu::ComputePassDescriptor {
                label: Some("meshlet_pick"),
                timestamp_writes: None,
            });
            pass.set_pipeline(&pick.pipeline);
            pass.set_bind_group(0, &group, &[]);
            pass.dispatch_counted(1, 1, 1);
        }
        pick.ring.record(encoder, &pick.answer, 0);
    }
}

//! The GI field's fill (#2158, from #2026's far field): keeps each camera-centred cascade of
//! `kooch_render::gi::GiField` holding the terrain's distance, from the committed leaves' tiles. The
//! cascades are addressed by absolute texel, so a camera crossing a texel refills only the slab
//! that entered the window.

use bytemuck::{Pod, Zeroable};
use glam::{DVec3, I64Vec3, UVec3};
use kooch_core::gpu::count::CountedCompute as _;
use kooch_render::gi::{FIELD_CASCADES, FIELD_SIDE, FieldCascade, FieldUniform, GiField};

use super::Runtime;
use super::passes::compile;
use super::shaders::FIELD;

/// Uniform slots, 256 bytes apart: three slabs per cascade plus the refresh slice.
const JOBS: usize = 3 * FIELD_CASCADES + 1;
const SLOT: u64 = 256;
/// A cascade is refreshed in this many slices, one a frame, so a LOD or stamp change reaches it
/// within `SLICES · FIELD_CASCADES` frames.
const SLICES: u32 = 16;
const GROUP: u32 = 4;

/// Mirrors `FieldFill` in field_fill.wgsl.
#[repr(C)]
#[derive(Clone, Copy, Debug, Default, Pod, Zeroable)]
struct FillUniform {
    lo_render: [f32; 3],
    texel: f32,
    wrap: [u32; 3],
    side: u32,
    first: [u32; 3],
    _pad0: u32,
    size: [u32; 3],
    _pad1: u32,
}

/// A box of one cascade's window to fill.
struct Job {
    cascade: usize,
    first: UVec3,
    size: UVec3,
}

pub(crate) struct FieldFill {
    pipeline: wgpu::ComputePipeline,
    sampler: wgpu::Sampler,
    uniforms: wgpu::Buffer,
    /// Each cascade's lowest absolute texel, once filled.
    windows: [Option<I64Vec3>; FIELD_CASCADES],
    cursor: u32,
}

impl FieldFill {
    pub fn new(device: &wgpu::Device, cache: Option<&wgpu::PipelineCache>) -> Result<Self, String> {
        let pass = compile(
            device,
            cache,
            FIELD.name,
            &FIELD.source(),
            FIELD.entries,
            &[],
        )?
        .into_iter()
        .next()
        .ok_or("terrain_field has no field_fill_main")?;
        let sampler = device.create_sampler(&wgpu::SamplerDescriptor {
            label: Some("terrain_field_atlas"),
            mag_filter: wgpu::FilterMode::Linear,
            min_filter: wgpu::FilterMode::Linear,
            ..Default::default()
        });
        let uniforms = device.create_buffer(&wgpu::BufferDescriptor {
            label: Some("terrain_field_fill"),
            size: SLOT * JOBS as u64,
            usage: wgpu::BufferUsages::UNIFORM | wgpu::BufferUsages::COPY_DST,
            mapped_at_creation: false,
        });
        Ok(Self {
            pipeline: pass.pipeline,
            sampler,
            uniforms,
            windows: [None; FIELD_CASCADES],
            cursor: 0,
        })
    }

    /// Fills every window over: the field is a new one and holds nothing.
    pub fn restart(&mut self) {
        self.windows = [None; FIELD_CASCADES];
        self.cursor = 0;
    }

    /// Refills what the camera at absolute `eye` brought into each window, plus one refresh slice,
    /// and writes the uniform the GI reads against the world `origin`.
    pub fn run(
        &mut self,
        device: &wgpu::Device,
        queue: &wgpu::Queue,
        runtime: &Runtime,
        field: &GiField,
        eye: DVec3,
        origin: DVec3,
    ) {
        profiling::scope!("planet: gi field");
        let side = i64::from(FIELD_SIDE);
        let mut jobs = Vec::with_capacity(JOBS);
        let mut lows = [I64Vec3::ZERO; FIELD_CASCADES];
        for cascade in 0..FIELD_CASCADES {
            let texel = field.extent(cascade) / f64::from(FIELD_SIDE);
            let lo = (eye / texel).floor().as_i64vec3() - I64Vec3::splat(side / 2);
            lows[cascade] = lo;
            slabs(cascade, self.windows[cascade], lo, &mut jobs);
            self.windows[cascade] = Some(lo);
        }
        // One slice of one cascade a frame picks up what changed inside the windows.
        let cascade = (self.cursor / SLICES) as usize % FIELD_CASCADES;
        let slice = self.cursor % SLICES;
        let thick = FIELD_SIDE / SLICES;
        self.cursor = (self.cursor + 1) % (SLICES * FIELD_CASCADES as u32);
        if jobs.len() < JOBS
            && !jobs
                .iter()
                .any(|j| j.cascade == cascade && j.size == UVec3::splat(FIELD_SIDE))
        {
            jobs.push(Job {
                cascade,
                first: UVec3::new(0, 0, slice * thick),
                size: UVec3::new(FIELD_SIDE, FIELD_SIDE, thick),
            });
        }
        let mut encoder = device.create_command_encoder(&wgpu::CommandEncoderDescriptor {
            label: Some("terrain_field_fill"),
        });
        for (k, job) in jobs.iter().enumerate() {
            let Some(target) = field.view(job.cascade) else {
                continue;
            };
            let lo = lows[job.cascade];
            let texel = field.extent(job.cascade) / f64::from(FIELD_SIDE);
            let uniform = FillUniform {
                lo_render: (lo.as_dvec3() * texel - origin).as_vec3().to_array(),
                texel: texel as f32,
                wrap: wrap(lo).to_array(),
                side: FIELD_SIDE,
                first: job.first.to_array(),
                size: job.size.to_array(),
                ..Default::default()
            };
            let offset = SLOT * k as u64;
            queue.write_buffer(&self.uniforms, offset, bytemuck::bytes_of(&uniform));
            let group = runtime.field_group(
                device,
                &self.pipeline.get_bind_group_layout(0),
                wgpu::BufferBinding {
                    buffer: &self.uniforms,
                    offset,
                    size: wgpu::BufferSize::new(std::mem::size_of::<FillUniform>() as u64),
                },
                &self.sampler,
                target,
            );
            let mut pass = encoder.begin_compute_pass(&wgpu::ComputePassDescriptor {
                label: Some("terrain_field_fill"),
                timestamp_writes: None,
            });
            pass.set_pipeline(&self.pipeline);
            pass.set_bind_group(0, &group, &[]);
            let groups = (job.size + UVec3::splat(GROUP - 1)) / GROUP;
            pass.dispatch_counted(groups.x, groups.y, groups.z);
        }
        queue.submit([encoder.finish()]);
        field.write(queue, &uniform(field, &lows, origin));
    }
}

/// The boxes of `cascade` that came into the window moving from `old` to `lo`: all of it the first
/// time or after a jump past its width, else a slab per axis it moved along.
fn slabs(cascade: usize, old: Option<I64Vec3>, lo: I64Vec3, jobs: &mut Vec<Job>) {
    let side = i64::from(FIELD_SIDE);
    let full = UVec3::splat(FIELD_SIDE);
    let Some(old) = old else {
        jobs.push(Job {
            cascade,
            first: UVec3::ZERO,
            size: full,
        });
        return;
    };
    let delta = lo - old;
    if delta.abs().max_element() >= side {
        jobs.push(Job {
            cascade,
            first: UVec3::ZERO,
            size: full,
        });
        return;
    }
    for axis in 0..3 {
        let d = delta[axis];
        if d == 0 {
            continue;
        }
        let thick = d.unsigned_abs() as u32;
        let mut first = UVec3::ZERO;
        let mut size = full;
        size[axis] = thick;
        if d > 0 {
            first[axis] = FIELD_SIDE - thick;
        }
        jobs.push(Job {
            cascade,
            first,
            size,
        });
    }
}

/// Where absolute texel `lo` sits in a wrapped cascade.
fn wrap(lo: I64Vec3) -> UVec3 {
    let side = i64::from(FIELD_SIDE);
    UVec3::new(
        lo.x.rem_euclid(side) as u32,
        lo.y.rem_euclid(side) as u32,
        lo.z.rem_euclid(side) as u32,
    )
}

/// The uniform the GI reads: every window, from the world origin.
fn uniform(field: &GiField, lows: &[I64Vec3; FIELD_CASCADES], origin: DVec3) -> FieldUniform {
    let cascades = std::array::from_fn(|i| {
        let texel = field.extent(i) / f64::from(FIELD_SIDE);
        FieldCascade {
            lo_render: (lows[i].as_dvec3() * texel - origin).as_vec3().to_array(),
            texel: texel as f32,
            wrap: wrap(lows[i]).as_vec3().to_array(),
            ready: 1,
        }
    });
    FieldUniform {
        cascades,
        count: FIELD_CASCADES as u32,
        _pad: [0; 3],
    }
}

impl Runtime {
    /// The fill's bindings over this runtime's committed tree and atlas.
    fn field_group(
        &self,
        device: &wgpu::Device,
        layout: &wgpu::BindGroupLayout,
        uniform: wgpu::BufferBinding<'_>,
        sampler: &wgpu::Sampler,
        target: &wgpu::TextureView,
    ) -> wgpu::BindGroup {
        let b = &self.buffers;
        device.create_bind_group(&wgpu::BindGroupDescriptor {
            label: Some("terrain_field_fill"),
            layout,
            entries: &[
                wgpu::BindGroupEntry {
                    binding: 0,
                    resource: wgpu::BindingResource::Buffer(uniform),
                },
                wgpu::BindGroupEntry {
                    binding: 1,
                    resource: b.nodes.as_entire_binding(),
                },
                wgpu::BindGroupEntry {
                    binding: 2,
                    resource: b.planets.as_entire_binding(),
                },
                wgpu::BindGroupEntry {
                    binding: 3,
                    resource: b.levels.as_entire_binding(),
                },
                wgpu::BindGroupEntry {
                    binding: 4,
                    resource: b.held.as_entire_binding(),
                },
                wgpu::BindGroupEntry {
                    binding: 5,
                    resource: wgpu::BindingResource::TextureView(self.atlas.view()),
                },
                wgpu::BindGroupEntry {
                    binding: 6,
                    resource: wgpu::BindingResource::Sampler(sampler),
                },
                wgpu::BindGroupEntry {
                    binding: 7,
                    resource: wgpu::BindingResource::TextureView(target),
                },
                wgpu::BindGroupEntry {
                    binding: 8,
                    resource: b.boxes.as_entire_binding(),
                },
            ],
        })
    }
}

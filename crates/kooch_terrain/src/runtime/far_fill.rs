//! The GI far layer's heights (#2153): keeps each camera-centred level of
//! `kooch_render::gi::GiFar` holding the ground's altitude, from the committed tree, as the GI
//! field's fill does in 3D. A camera crossing a texel refills only the strip that entered.

use bytemuck::{Pod, Zeroable};
use glam::{DVec2, DVec3, I64Vec2, UVec2};
use kooch_core::gpu::count::CountedCompute as _;
use kooch_render::gi::{FAR_LEVELS, FAR_SIDE, FarLevel, FarUniform, GiFar};

use super::Runtime;
use super::passes::compile;
use super::shaders::FAR;

/// Uniform slots, 256 bytes apart: two strips per level plus the refresh slice.
const JOBS: usize = 2 * FAR_LEVELS + 1;
const SLOT: u64 = 256;
/// A level is refreshed in this many slices, one a frame, so a LOD or stamp change reaches it.
const SLICES: u32 = 16;
const GROUP: u32 = 8;
/// Past this angle from the anchor the gnomonic texels stretch by over 13%: re-anchor.
const ANCHOR_DRIFT: f64 = 0.94;

/// Mirrors `FarFill` in far_fill.wgsl.
#[repr(C)]
#[derive(Clone, Copy, Debug, Default, Pod, Zeroable)]
struct FillUniform {
    up: [f32; 4],
    east: [f32; 4],
    north: [f32; 4],
    origin: [f32; 4],
    lo: [f32; 2],
    texel: f32,
    planet: u32,
    first: [u32; 2],
    size: [u32; 2],
    top: f32,
    bottom: f32,
    _pad: [u32; 2],
}

/// The planet the layer follows, as this frame has it.
pub(crate) struct FarPlanet {
    /// Its index in the runtime's planets.
    pub index: u32,
    /// Planet space to render space.
    pub world: glam::DMat4,
    pub radius: f64,
    pub flat: bool,
    /// The altitudes the ground can be found between.
    pub top: f64,
    pub bottom: f64,
}

/// The tangent frame the texels are projected on.
#[derive(Clone, Copy, PartialEq)]
struct Anchor {
    planet: u32,
    up: DVec3,
    east: DVec3,
    north: DVec3,
}

struct Job {
    level: usize,
    first: UVec2,
    size: UVec2,
}

pub(crate) struct FarFill {
    pipeline: wgpu::ComputePipeline,
    sampler: wgpu::Sampler,
    uniforms: wgpu::Buffer,
    anchor: Option<Anchor>,
    windows: [Option<I64Vec2>; FAR_LEVELS],
    cursor: u32,
}

impl FarFill {
    pub fn new(device: &wgpu::Device) -> Result<Self, String> {
        let pass = compile(device, FAR.name, &FAR.source(), FAR.entries, &[])?
            .into_iter()
            .next()
            .ok_or("terrain_far has no far_fill_main")?;
        let sampler = device.create_sampler(&wgpu::SamplerDescriptor {
            label: Some("terrain_far_atlas"),
            mag_filter: wgpu::FilterMode::Linear,
            min_filter: wgpu::FilterMode::Linear,
            ..Default::default()
        });
        let uniforms = device.create_buffer(&wgpu::BufferDescriptor {
            label: Some("terrain_far_fill"),
            size: SLOT * JOBS as u64,
            usage: wgpu::BufferUsages::UNIFORM | wgpu::BufferUsages::COPY_DST,
            mapped_at_creation: false,
        });
        Ok(Self {
            pipeline: pass.pipeline,
            sampler,
            uniforms,
            anchor: None,
            windows: [None; FAR_LEVELS],
            cursor: 0,
        })
    }

    /// Refills what the camera at render-space `eye` brought into each window, plus one refresh
    /// slice, and writes the uniform the GI reads; `start` is where the far layer takes over.
    #[allow(clippy::too_many_arguments)]
    pub fn run(
        &mut self,
        device: &wgpu::Device,
        queue: &wgpu::Queue,
        runtime: &Runtime,
        far: &GiFar,
        planet: &FarPlanet,
        eye: DVec3,
        start: f32,
    ) {
        profiling::scope!("planet: gi far");
        let to_local = planet.world.inverse();
        let local_eye = to_local.transform_point3(eye);
        let anchor = self.anchor_for(planet, local_eye);
        if self.anchor != Some(anchor) {
            // A new frame moves every texel: every window starts over, and the old light with it.
            self.anchor = Some(anchor);
            self.windows = [None; FAR_LEVELS];
            far.forget(queue);
        }
        let at = coords(&anchor, planet, local_eye);
        let side = i64::from(FAR_SIDE);
        let mut jobs = Vec::with_capacity(JOBS);
        let mut lows = [I64Vec2::ZERO; FAR_LEVELS];
        for level in 0..FAR_LEVELS {
            let texel = far.extent(level) / f64::from(FAR_SIDE);
            let lo = (at / texel).floor().as_i64vec2() - I64Vec2::splat(side / 2);
            lows[level] = lo;
            strips(level, self.windows[level], lo, &mut jobs);
            self.windows[level] = Some(lo);
        }
        let level = (self.cursor / SLICES) as usize % FAR_LEVELS;
        let slice = self.cursor % SLICES;
        let thick = FAR_SIDE / SLICES;
        self.cursor = (self.cursor + 1) % (SLICES * FAR_LEVELS as u32);
        if jobs.len() < JOBS
            && !jobs
                .iter()
                .any(|j| j.level == level && j.size == UVec2::splat(FAR_SIDE))
        {
            jobs.push(Job {
                level,
                first: UVec2::new(0, slice * thick),
                size: UVec2::new(FAR_SIDE, thick),
            });
        }
        let origin = to_local.transform_point3(DVec3::ZERO);
        let frame = |v: DVec3, w: f64| [v.x as f32, v.y as f32, v.z as f32, w as f32];
        let mut encoder = device.create_command_encoder(&wgpu::CommandEncoderDescriptor {
            label: Some("terrain_far_fill"),
        });
        for (k, job) in jobs.iter().enumerate() {
            let Some(target) = far.height_target(job.level) else {
                continue;
            };
            let uniform = FillUniform {
                up: frame(anchor.up, planet.radius),
                east: frame(anchor.east, f64::from(u8::from(planet.flat))),
                north: frame(anchor.north, 0.0),
                origin: frame(origin, 0.0),
                lo: lows[job.level].as_vec2().to_array(),
                texel: (far.extent(job.level) / f64::from(FAR_SIDE)) as f32,
                planet: planet.index,
                first: job.first.to_array(),
                size: job.size.to_array(),
                top: planet.top as f32,
                bottom: planet.bottom as f32,
                _pad: [0; 2],
            };
            let offset = SLOT * k as u64;
            queue.write_buffer(&self.uniforms, offset, bytemuck::bytes_of(&uniform));
            let group = runtime.far_group(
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
                label: Some("terrain_far_fill"),
                timestamp_writes: None,
            });
            pass.set_pipeline(&self.pipeline);
            pass.set_bind_group(0, &group, &[]);
            let groups = (job.size + UVec2::splat(GROUP - 1)) / GROUP;
            pass.dispatch_counted(groups.x, groups.y, 1);
        }
        queue.submit([encoder.finish()]);
        // The render side reads it: render to planet with the scale undone, the inverse's columns.
        let m = glam::DMat3::from_mat4(to_local);
        let column = |v: DVec3| [v.x as f32, v.y as f32, v.z as f32, 0.0];
        let uniform = FarUniform {
            levels: std::array::from_fn(|i| FarLevel {
                lo: lows[i].as_vec2().to_array(),
                texel: (far.extent(i) / f64::from(FAR_SIDE)) as f32,
                ready: 1,
            }),
            to_planet: [column(m.x_axis), column(m.y_axis), column(m.z_axis)],
            origin: frame(origin, 0.0),
            up: frame(anchor.up, planet.radius),
            east: frame(anchor.east, f64::from(u8::from(planet.flat))),
            north: frame(anchor.north, f64::from(start)),
            count: FAR_LEVELS as u32,
            _pad: [0; 3],
        };
        far.write(queue, &uniform);
    }

    /// The current anchor while the eye stays near it, else one straight under the eye.
    fn anchor_for(&self, planet: &FarPlanet, local_eye: DVec3) -> Anchor {
        if planet.flat {
            return Anchor {
                planet: planet.index,
                up: DVec3::Y,
                east: DVec3::X,
                north: DVec3::Z,
            };
        }
        let up = local_eye.normalize_or(DVec3::Y);
        if let Some(a) = self.anchor
            && a.planet == planet.index
            && a.up.dot(up) > ANCHOR_DRIFT
        {
            return a;
        }
        let side = if up.y.abs() < 0.9 { DVec3::Y } else { DVec3::X };
        let east = side.cross(up).normalize();
        Anchor {
            planet: planet.index,
            up,
            east,
            north: up.cross(east),
        }
    }
}

/// `local` on the anchor's tangent plane, in metres, as `far_coords` projects it.
fn coords(anchor: &Anchor, planet: &FarPlanet, local: DVec3) -> DVec2 {
    if planet.flat {
        return DVec2::new(local.dot(anchor.east), local.dot(anchor.north));
    }
    let dir = local.normalize_or(anchor.up);
    let g = dir / dir.dot(anchor.up).max(1e-3) * planet.radius;
    DVec2::new(g.dot(anchor.east), g.dot(anchor.north))
}

/// The strips of `level` that came into the window moving from `old` to `lo`.
fn strips(level: usize, old: Option<I64Vec2>, lo: I64Vec2, jobs: &mut Vec<Job>) {
    let side = i64::from(FAR_SIDE);
    let full = UVec2::splat(FAR_SIDE);
    let delta = old.map(|old| lo - old);
    let Some(delta) = delta.filter(|d| d.abs().max_element() < side) else {
        jobs.push(Job {
            level,
            first: UVec2::ZERO,
            size: full,
        });
        return;
    };
    for axis in 0..2 {
        let d = delta[axis];
        if d == 0 {
            continue;
        }
        let thick = d.unsigned_abs() as u32;
        let mut first = UVec2::ZERO;
        let mut size = full;
        size[axis] = thick;
        if d > 0 {
            first[axis] = FAR_SIDE - thick;
        }
        jobs.push(Job { level, first, size });
    }
}

impl Runtime {
    /// The fill's bindings over this runtime's committed tree and atlas.
    fn far_group(
        &self,
        device: &wgpu::Device,
        layout: &wgpu::BindGroupLayout,
        uniform: wgpu::BufferBinding<'_>,
        sampler: &wgpu::Sampler,
        target: &wgpu::TextureView,
    ) -> wgpu::BindGroup {
        let b = &self.buffers;
        let entry = |binding, resource| wgpu::BindGroupEntry { binding, resource };
        device.create_bind_group(&wgpu::BindGroupDescriptor {
            label: Some("terrain_far_fill"),
            layout,
            entries: &[
                entry(1, b.nodes.as_entire_binding()),
                entry(2, b.planets.as_entire_binding()),
                entry(3, b.levels.as_entire_binding()),
                entry(4, b.held.as_entire_binding()),
                entry(5, wgpu::BindingResource::TextureView(self.atlas.view())),
                entry(6, wgpu::BindingResource::Sampler(sampler)),
                entry(8, b.boxes.as_entire_binding()),
                entry(9, wgpu::BindingResource::Buffer(uniform)),
                entry(10, wgpu::BindingResource::TextureView(target)),
            ],
        })
    }
}

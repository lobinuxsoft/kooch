//! The heap under abuse (#2114): a seeded camera walks, jumps and zooms over two planets while the
//! budget is squeezed below capacity, the generator is swapped mid-plan and the runtime is renewed
//! as a Stop does. No mesh may be freed twice, and every `AUDIT_EVERY` frames each vertex page and
//! meshlet slot must be held by one mesh or free once.
//!
//! `cargo test -p kooch_terrain --lib stress -- --ignored --nocapture`. `STRESS_SEED` runs one seed,
//! `STRESS_SEEDS` seeds 1 to N (a GPU race needs many), `STRESS_FRAMES` the length, `STRESS_FLIGHT`
//! the frames in flight (0 waits every frame), `STRESS_CALM=1` only the walk.

use std::time::Duration;

use glam::{DVec3, Mat4};
use kooch_ecs::Entity;
use kooch_ecs::hierarchy::{GridCell, WorldOrigin};
use kooch_render::meshlet::{
    GpuMeshes, GpuRegion, MeshBounds, MeshDescriptor, MeshInstance, RegionSize,
};

use super::{Found, fill_planets, renderers};
use crate::runtime::{Audit, Inputs, Kit, Runtime};
use crate::test_device::try_acquire;
use crate::{Cone, Planets, Terrain, View};

/// splitmix64: a replayable stream from one seed.
struct Rng(u64);

impl Rng {
    fn next(&mut self) -> u64 {
        self.0 = self.0.wrapping_add(0x9E37_79B9_7F4A_7C15);
        let mut z = self.0;
        z = (z ^ (z >> 30)).wrapping_mul(0xBF58_476D_1CE4_E5B9);
        z = (z ^ (z >> 27)).wrapping_mul(0x94D0_49BB_1331_11EB);
        z ^ (z >> 31)
    }

    fn unit(&mut self) -> f64 {
        (self.next() >> 11) as f64 / (1u64 << 53) as f64
    }

    fn chance(&mut self, p: f64) -> bool {
        self.unit() < p
    }

    fn dir(&mut self) -> DVec3 {
        loop {
            let v = DVec3::new(self.unit(), self.unit(), self.unit()) * 2.0 - 1.0;
            let l = v.length_squared();
            if l > 1e-4 && l <= 1.0 {
                return v / l.sqrt();
            }
        }
    }

    /// A point `altitude` over the planet at `centre`, near `from` when given: a walk stays within
    /// a kilometre or two, a jump lands anywhere.
    fn around(&mut self, centre: DVec3, radius: f64, from: Option<DVec3>, altitude: f64) -> DVec3 {
        let dir = match from {
            Some(from) => ((from - centre).normalize() + self.dir() * 0.02).normalize(),
            None => self.dir(),
        };
        centre + dir * (radius + altitude)
    }

    /// Low altitudes likelier: where the LOD splits deepest.
    fn altitude(&mut self) -> f64 {
        1.0 + self.unit().powi(3) * 20_000.0
    }
}

/// Stands in for the meshlet stage: grants what the runtime asks, a grown region keeping its
/// contents and a returned one starting a new generation, as the stage does.
#[derive(Default)]
struct Stage {
    region: Option<GpuRegion>,
    generation: u32,
}

fn buffer(device: &wgpu::Device, bytes: usize) -> wgpu::Buffer {
    device.create_buffer(&wgpu::BufferDescriptor {
        label: Some("kooch_terrain::stress::region"),
        size: (bytes.max(16) as u64).next_multiple_of(16),
        usage: wgpu::BufferUsages::STORAGE
            | wgpu::BufferUsages::COPY_DST
            | wgpu::BufferUsages::COPY_SRC,
        mapped_at_creation: false,
    })
}

impl Stage {
    fn grant(
        &mut self,
        device: &wgpu::Device,
        queue: &wgpu::Queue,
        meshes: &mut GpuMeshes,
        returned: bool,
    ) {
        let Some(ask) = meshes.region_ask().cloned() else {
            self.region = None;
            meshes.publish_region(None);
            return;
        };
        let size: RegionSize = ask.size;
        let renderers = ask.renderers.len();
        let kept = self
            .region
            .as_ref()
            .is_some_and(|r| r.size == size && r.templates.len() == renderers);
        if kept && !returned {
            return;
        }
        let old = self.region.take();
        if old.is_none() || returned || old.as_ref().is_some_and(|r| r.templates.len() != renderers)
        {
            self.generation = self.generation.wrapping_add(1);
        }
        let rows = size.rows as usize * size_of::<MeshInstance>();
        let ids = size.meshes as usize;
        let region = GpuRegion {
            size,
            generation: self.generation,
            templates: vec![bytemuck::Zeroable::zeroed(); renderers],
            instances: buffer(device, rows),
            previous: buffer(device, rows),
            descriptors: buffer(device, ids * size_of::<MeshDescriptor>()),
            bounds: buffer(device, ids * size_of::<MeshBounds>()),
        };
        // The pool keeps its descriptors across a growth and a returned region alike.
        if let Some(old) = old {
            let mut encoder = device.create_command_encoder(&Default::default());
            for (from, to) in [
                (&old.instances, &region.instances),
                (&old.previous, &region.previous),
                (&old.descriptors, &region.descriptors),
                (&old.bounds, &region.bounds),
            ] {
                encoder.copy_buffer_to_buffer(from, 0, to, 0, from.size().min(to.size()));
            }
            queue.submit([encoder.finish()]);
        }
        meshes.publish_region(Some(region.clone()));
        self.region = Some(region);
    }
}

/// Frames between audits: each one waits for the GPU, draining the frames in flight.
const AUDIT_EVERY: u32 = 30;

/// Probabilities per frame.
const JUMP: f64 = 0.004;
const ABORT: f64 = 0.004;
const RENEW: f64 = 0.0015;
const SQUEEZE: f64 = 0.006;

/// Two shapes of hills: swapping them changes every mesh's size, as an edit in the editor does.
const HILLS: [&str; 2] = [
    "fn planet(input: PlanetInput) -> f32 { let p = input.direction * input.radius; \
     return input.altitude - 9.0 * sin(p.x * 0.013) * sin(p.y * 0.011) * sin(p.z * 0.017) \
     - 2.5 * sin(p.x * 0.21 + p.z * 0.17); }",
    "fn planet(input: PlanetInput) -> f32 { let p = input.direction * input.radius; \
     return input.altitude - 11.0 * sin(p.x * 0.009 + p.y * 0.004) * sin(p.z * 0.015) \
     - 3.0 * sin(p.y * 0.33) * sin(p.x * 0.27); }",
];

/// The planets of roll-a-ball's `earth_test_100`, the scene the editor broke on.
fn world() -> [Found; 2] {
    let planet = |n, radius, relief, depth, voxel, x: f64| Found {
        entity: Entity::new(n, 0),
        planet: Terrain {
            radius,
            relief,
            depth,
            voxel,
            lod_distance: 128.0,
            ..Default::default()
        },
        world: Mat4::from_translation(glam::Vec3::new(x as f32, 0.0, 0.0)),
        at: DVec3::new(x, 0.0, 0.0),
        cell: GridCell::default(),
    };
    [
        planet(1, 63_710.0, 12.0, 12.0, 0.51, 0.0),
        planet(2, 37_000.0, 8.0, 2.0, 0.3, 150_000.0),
    ]
}

/// How a run is driven: submissions the GPU may lag behind, and whether only the walk runs.
#[derive(Clone, Copy)]
struct Drive {
    flight: usize,
    calm: bool,
}

fn run(device: &wgpu::Device, queue: &wgpu::Queue, seed: u64, frames: u32, drive: Drive) {
    let mut rng = Rng(seed);
    let chance = |rng: &mut Rng, p: f64| rng.chance(p) && !drive.calm;
    let found = world();
    let place = |home: usize| (found[home].at, f64::from(found[home].planet.radius));
    let placed = [Some(0), Some(1)];
    let sources = [None, None];
    let view = View::new(720.0, 60f64.to_radians());
    let mut planets = Planets::default();
    let mut meshes = GpuMeshes::new();
    let mut stage = Stage::default();
    let mut shape = 0;
    let fresh = |device: &wgpu::Device, shape: usize| {
        let mut runtime = Runtime::new(
            device,
            queue,
            Kit::build(device, None, None, &[]).expect("the runtime compiles"),
        );
        for planet in 0..2 {
            runtime
                .set_generator(device, planet, HILLS[shape])
                .expect("the hills compile");
        }
        runtime
    };
    let mut runtime = fresh(device, shape);
    let (mut centre, mut radius) = place(0);
    let mut eye = rng.around(centre, radius, None, 10.0);
    let mut goal = eye;
    let mut look = eye;
    let mut squeezed = false;
    let mut events: Vec<String> = Vec::new();
    let mut flight = std::collections::VecDeque::new();
    let mut version = 0;
    let mut tight = 0u32;
    for frame in 0..frames {
        let mut returned = false;
        let mut event = |what: String| {
            events.push(format!("{frame}: {what}"));
            if events.len() > 12 {
                events.remove(0);
            }
        };
        if chance(&mut rng, JUMP) {
            (centre, radius) = place((rng.next() % 2) as usize);
            let altitude = rng.altitude();
            eye = rng.around(centre, radius, None, altitude);
            goal = eye;
            event(format!(
                "jump to {altitude:.0} m over the planet at {centre}"
            ));
        }
        if eye.distance(goal) < 1.0 {
            let altitude = rng.altitude();
            goal = rng.around(centre, radius, Some(eye), altitude);
            look = rng.around(centre, radius, Some(eye), 0.0);
        }
        // Faster high up, as a fly camera is driven: a metre a frame low, tens far away.
        let speed = 0.5 + (eye.distance(centre) - radius).max(0.0) * 0.05;
        eye += (goal - eye).clamp_length_max(speed);
        if chance(&mut rng, ABORT) {
            shape ^= 1;
            let planet = (rng.next() % 2) as u32;
            runtime
                .set_generator(device, planet, HILLS[shape])
                .expect("the hills compile");
            event(format!("planet {planet} reshaped to hills {shape}"));
        }
        if chance(&mut rng, RENEW) {
            meshes.ask_region(None);
            meshes.set_moved_list(None);
            meshes.set_payload(None);
            meshes.set_field(None);
            runtime = fresh(device, shape);
            squeezed = false;
            returned = true;
            event("runtime renewed".into());
        }
        if chance(&mut rng, SQUEEZE) {
            squeezed = !squeezed;
            let [held, _] = runtime.memory();
            let bytes = match squeezed {
                true => (held as f64 * (0.3 + 0.6 * rng.unit())) as u64,
                false => u64::MAX,
            };
            runtime.squeeze(bytes);
            event(format!("squeeze to {} MiB", bytes >> 20));
        }
        let forward = (look - eye).normalize_or((centre - eye).normalize());
        let cone = Cone::new(forward, 60f64.to_radians(), 16.0 / 9.0);
        fill_planets(&mut planets, &placed, &found, &sources, &[eye], &[cone]);
        let inputs = Inputs {
            planets: &planets,
            placed: &placed,
            found: &found,
            origin: WorldOrigin::default(),
            view: &view,
            renderers: renderers(&placed, &found),
        };
        runtime.frame(device, queue, &mut meshes, inputs);
        if runtime.version() != version {
            version = runtime.version();
            events.push(format!("{frame}: buffers grew to version {version}"));
        }
        stage.grant(device, queue, &mut meshes, returned);
        // Waiting every frame read each frame's stats on the next one; the editor reads them late.
        flight.push_back(queue.submit(None));
        let poll = match flight.len() > drive.flight {
            true => wgpu::PollType::Wait {
                submission_index: flight.pop_front(),
                timeout: Some(Duration::from_secs(30)),
            },
            false => wgpu::PollType::Poll,
        };
        let _ = device.poll(poll);
        tight += u32::from(runtime.budget() < runtime.capacity());
        let doubles = runtime.stats().map_or(0, |s| s.doubles);
        let audit: Audit = match frame % AUDIT_EVERY {
            0 => runtime.audit(device, queue),
            _ => [0; 6],
        };
        if doubles != 0 || audit != [0; 6] {
            panic!(
                "seed {seed}, frame {frame} ({} in flight): doubles={doubles} audit={audit:?} \
                 (pages twice, free held, out; slots the same)\nlast events:\n{}",
                drive.flight,
                events.join("\n")
            );
        }
    }
    eprintln!(
        "seed {seed}: {frames} frames clean, {tight} with budget below capacity; capacity {}, \
         {:?} MiB held of cap, lod scale {:.2}",
        runtime.capacity(),
        runtime.memory().map(|b| b >> 20),
        runtime.lod_scale()
    );
}

/// Minutes of GPU; run by hand.
#[test]
#[ignore]
fn heap_survives_camera_abuse() {
    let Some((device, queue)) = try_acquire() else {
        return;
    };
    let var = |name: &str| std::env::var(name).ok().and_then(|v| v.parse::<u64>().ok());
    let frames = var("STRESS_FRAMES").map_or(3000, |f| f as u32);
    let drive = Drive {
        flight: var("STRESS_FLIGHT").map_or(3, |f| f as usize),
        calm: var("STRESS_CALM") == Some(1),
    };
    let seeds = match var("STRESS_SEED") {
        Some(seed) => seed..=seed,
        None => 1..=var("STRESS_SEEDS").unwrap_or(8),
    };
    for seed in seeds {
        run(&device, &queue, seed, frames, drive);
    }
}

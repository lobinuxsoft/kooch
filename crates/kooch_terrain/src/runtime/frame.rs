//! One frame of the runtime (#2076): grow from the stats, upload, record, submit.

use kooch_ecs::MeshRenderer;
use kooch_ecs::hierarchy::WorldOrigin;
use kooch_render::meshlet::{GpuMeshes, RegionAsk, RegionSize};

use super::budget;
use super::groups::Bound;
use super::layout::{F_ABORT, F_EDIT, F_PLACE, F_REPUBLISH, F_TRIM, Frame, IDLE, StampBox};
use super::record::{Recording, record};
use super::run::{
    INITIAL_SIZES, LINGER, MAX_MPM, MESHES_FRAME, Runtime, TILES_FRAME, templates_buffer,
};
use super::tables::Scene;
use super::trim::Limits;
use crate::DEFAULT_CAPACITY;
use crate::sync::Found;
use crate::{Planets, View};

/// What the host found this frame.
pub(crate) struct Inputs<'a> {
    pub planets: &'a Planets,
    pub placed: &'a [Option<usize>],
    pub found: &'a [Found],
    pub origin: WorldOrigin,
    pub view: &'a View,
    /// Per planet index, what its rows draw with.
    pub renderers: Vec<MeshRenderer>,
}

/// The least a trim leaves: the atlas and the region as they start.
const LEAST: Limits = Limits {
    slots: DEFAULT_CAPACITY,
    sizes: budget::arrays(INITIAL_SIZES),
};

/// Over three quarters of `room` used.
fn full(used: u32, room: u32) -> bool {
    u64::from(used) * 4 > u64::from(room) * 3
}

impl Runtime {
    /// Runs the frame's selection, generation and commit on the GPU. True while it has work left,
    /// so the host keeps frames coming.
    pub fn frame(
        &mut self,
        device: &wgpu::Device,
        queue: &wgpu::Queue,
        meshes: &mut GpuMeshes,
        inputs: Inputs,
    ) -> bool {
        self.ring.collect();
        self.recorded = false;
        if inputs.placed.iter().all(Option::is_none) {
            meshes.ask_region(None);
            self.generation = None;
            return false;
        }
        let count = inputs.placed.len() as u32;
        let mut encoder = device.create_command_encoder(&wgpu::CommandEncoderDescriptor {
            label: Some("kooch_terrain::runtime"),
        });
        let ceiling = match (meshes.usage(), meshes.region()) {
            (Some(usage), Some(region)) => budget::ceiling(usage, region.size.sizes),
            _ => [u32::MAX; 4],
        };
        self.grow(device, queue, &mut encoder, count, ceiling);
        self.stamps.upload(device, queue);
        let stamps: Vec<[u32; 2]> = (0..count).map(|p| self.stamps.range(p)).collect();
        let edits = std::mem::take(&mut self.edits);
        self.tables.fill(&Scene {
            planets: inputs.planets,
            placed: inputs.placed,
            found: inputs.found,
            origin: inputs.origin,
            view: inputs.view,
            revisions: &self.revision,
            passes: &self.planet_pass,
            stamps: &stamps,
            edits: &edits,
        });
        let c = self.buffers.capacity;
        meshes.ask_region(Some(RegionAsk {
            size: RegionSize {
                rows: 2 * c.slots,
                meshes: c.meshes,
                sizes: self.sizes,
                meshlets_per_mesh: self.mpm,
            },
            renderers: inputs.renderers,
        }));
        let (Some(region), Some(pool)) = (meshes.region().cloned(), meshes.buffers().cloned())
        else {
            self.edits = edits;
            return true;
        };
        let republish = self.generation != Some(region.generation);
        if republish {
            let bytes = std::mem::size_of_val(region.templates.as_slice()) as u64;
            if self.templates.size() < bytes {
                self.templates = templates_buffer(device, region.templates.len());
            }
            queue.write_buffer(&self.templates, 0, bytemuck::cast_slice(&region.templates));
            self.generation = Some(region.generation);
        }
        let t = &self.tables;
        let bytes = [
            bytemuck::cast_slice::<_, u8>(&t.planets),
            bytemuck::cast_slice(&t.levels),
            bytemuck::cast_slice(&t.views),
            bytemuck::cast_slice(&t.eyes),
            bytemuck::cast_slice(&t.boxes),
        ]
        .concat();
        let still = bytes == self.uploaded
            && edits.is_empty()
            && !self.abort
            && !republish
            && !t.placed
            && self.trim.armed().is_none();
        let busy = self
            .ring
            .last
            .is_some_and(|s| s.phase != IDLE || s.listed > 0);
        self.quiet = match still && !busy {
            true => self.quiet.saturating_add(1),
            false => 0,
        };
        if self.quiet > LINGER {
            return false;
        }
        self.upload(device, queue);
        self.uploaded = bytes;
        let mut flags = 0;
        for (on, flag) in [
            (!edits.is_empty(), F_EDIT),
            (self.abort, F_ABORT),
            (self.tables.placed, F_PLACE),
            (republish, F_REPUBLISH),
            (self.trim.armed().is_some(), F_TRIM),
        ] {
            flags |= if on { flag } else { 0 };
        }
        let (lists, stacks) = c.offsets();
        let size = region.size;
        let atlas = self.atlas.capacity();
        let armed = self.trim.armed();
        let limit = armed.map_or(atlas, |l| l.slots);
        // What the region holds now, never past what was asked: a shrink asked is in force at once.
        let asked = budget::arrays(self.sizes);
        let held: [u32; 4] = std::array::from_fn(|a| budget::arrays(size.sizes)[a].min(asked[a]));
        let sizes = armed.map_or(held, |l| std::array::from_fn(|a| l.sizes[a].min(held[a])));
        let frame = Frame {
            nodes: c.nodes,
            draws: c.slots.min(size.rows / 2),
            slots: atlas.min(self.budget).min(limit),
            meshes: c.meshes.min(size.meshes),
            rows: size.rows,
            mpm: size.meshlets_per_mesh.min(MAX_MPM),
            planets: count,
            passes: self.generators.len() as u32,
            max_root: self.tables.max_root,
            gen_tiles: c.gen_tiles,
            tiles_frame: TILES_FRAME,
            counts_frame: MESHES_FRAME,
            writes_frame: MESHES_FRAME,
            target_tiles: c.gen_tiles,
            flags,
            jobs: c.jobs,
            sizes,
            list_a: lists[0],
            list_b: lists[1],
            list_g: lists[2],
            list_s: lists[3],
            stack_brood: stacks[0],
            stack_slot: stacks[1],
            stack_draw: stacks[2],
            slot_gen: stacks[3],
            edits: self.tables.edits,
            moved: c.moved,
            frame: self.frame,
            slot_limit: limit,
            trim_id: self.trim.id(),
            _pad: [0; 3],
        };
        queue.write_buffer(&self.buffers.frame, 0, bytemuck::bytes_of(&frame));
        let bound = Bound {
            buffers: &self.buffers,
            region: &region,
            pool: &pool,
            templates: &self.templates,
            atlas: &self.atlas,
            stamps: &self.stamps,
            table: &self.table,
        };
        let [count_pass, write_pass] = &self.mesh;
        if let Err(why) = self.groups.refresh(
            device,
            &bound,
            &self.passes,
            [count_pass, write_pass],
            &self.generators,
        ) {
            tracing::error!(target: "kooch_terrain", "planet runtime cannot bind: {why}");
            return false;
        }
        record(
            &mut encoder,
            &Recording {
                passes: &self.passes,
                groups: &self.groups,
                args: &self.buffers.args,
                census: &self.buffers.census,
                generators: self.generators.iter().map(|g| g.pipelines()).collect(),
                count: count_pass,
                write: write_pass,
                frame: &frame,
            },
        );
        let slot = self
            .ring
            .copy(&mut encoder, &self.buffers.stats, self.frame);
        queue.submit([encoder.finish()]);
        if let Some(slot) = slot {
            self.ring.map(slot);
        }
        self.frame = self.frame.wrapping_add(1);
        self.abort = false;
        self.recorded = true;
        true
    }

    fn upload(&mut self, device: &wgpu::Device, queue: &wgpu::Queue) {
        let boxes = (self.tables.boxes.len() * size_of::<StampBox>()) as u64;
        if self.buffers.boxes.size() < boxes {
            self.buffers.boxes = device.create_buffer(&wgpu::BufferDescriptor {
                label: Some("kooch_terrain::runtime::boxes"),
                size: boxes.next_power_of_two(),
                usage: wgpu::BufferUsages::STORAGE | wgpu::BufferUsages::COPY_DST,
                mapped_at_creation: false,
            });
            self.buffers.version += 1;
        }
        let b = &self.buffers;
        let t = &self.tables;
        queue.write_buffer(&b.planets, 0, bytemuck::cast_slice(&t.planets));
        queue.write_buffer(&b.levels, 0, bytemuck::cast_slice(&t.levels));
        queue.write_buffer(&b.views, 0, bytemuck::cast_slice(&t.views));
        queue.write_buffer(&b.eyes, 0, bytemuck::cast_slice(&t.eyes));
        if !t.boxes.is_empty() {
            queue.write_buffer(&b.boxes, 0, bytemuck::cast_slice(&t.boxes));
        }
    }

    /// Grows what the last stats show filling up, the region only within `ceiling`; each stats
    /// frame is acted on once, and only one recorded after the last growth, so a late report does
    /// not double twice.
    fn grow(
        &mut self,
        device: &wgpu::Device,
        queue: &wgpu::Queue,
        encoder: &mut wgpu::CommandEncoder,
        planets: u32,
        ceiling: [u32; 4],
    ) {
        let c = self.buffers.capacity;
        let mut want = c;
        want.planets = c.planets.max(planets.next_power_of_two());
        if let Some(s) = self.ring.last.filter(|s| s.frame > self.grew) {
            let slots = s.slots.saturating_sub(s.free_slots);
            let live = [s.live[0], s.live[1], s.live[2].saturating_mul(4), s.live[3]];
            self.budget = budget::blocks(slots, live, ceiling, u32::MAX);
            let atlas = self.atlas.capacity();
            let now = Limits {
                slots: atlas,
                sizes: budget::arrays(self.sizes),
            };
            if let Some(to) = self.trim.watch(&s, now, LEAST) {
                self.atlas.shrink(device, queue, to.slots);
                self.sizes = budget::sizes_of(to.sizes);
            }
            let trimming = self.trim.armed().is_some();
            // Only while the atlas, not the pool's bytes, is what stops the ground.
            let bound = self.budget > atlas && !trimming;
            if bound && s.worst > 1.0 && u64::from(slots) * 8 > u64::from(atlas) * 7 {
                let more = self.atlas.capacity() + 1024;
                if self.atlas.grow(device, queue, more) {
                    want.slots = self.atlas.capacity();
                }
            }
            let broods = s.broods.saturating_sub(s.free_broods);
            if full(broods.saturating_mul(8), c.nodes) {
                want.nodes = c.nodes.saturating_mul(2);
            }
            if full(s.ids, c.meshes) {
                want.meshes = c.meshes.saturating_mul(2);
            }
            if s.moved_over > 0 {
                want.moved = c.moved.saturating_mul(2).min(1 << 16);
            }
            let room = [
                &mut self.sizes.vertices,
                &mut self.sizes.meshlet_vertices,
                &mut self.sizes.triangle_bytes,
                &mut self.sizes.meshlets,
            ];
            // The heap bumps triangles in words.
            let used = [
                s.bumps[0],
                s.bumps[1],
                s.bumps[2].saturating_mul(4),
                s.bumps[3],
            ];
            let failing = s.dropped != self.dropped;
            self.dropped = s.dropped;
            for (((room, used), live), most) in room.into_iter().zip(used).zip(live).zip(ceiling) {
                // A trim leaves the bump at its limit: only live use or a mesh that found no room
                // grows the array again, so a trim is not undone at once.
                let needed = failing || u64::from(live) * 2 > u64::from(*room);
                if !trimming && needed && full(used, *room) {
                    *room = room.saturating_mul(2).min(most).max(*room);
                }
            }
            self.mpm = self.mpm.max(s.largest.min(MAX_MPM));
        }
        want.meshes = want.meshes.max(2 * want.slots + c.jobs);
        if want != c {
            self.buffers.grow(device, queue, encoder, want);
            self.grew = self.frame;
        }
    }
}

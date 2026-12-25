//! One frame of the runtime (#2076): grow from the stats, upload, record, submit.

use kooch_ecs::MeshRenderer;
use kooch_ecs::hierarchy::WorldOrigin;
use kooch_render::meshlet::{GpuMeshes, RegionAsk, RegionSize};

use super::groups::Bound;
use super::layout::{F_ABORT, F_EDIT, F_PLACE, F_REPUBLISH, Frame, IDLE, StampBox};
use super::record::{Recording, record};
use super::run::{LINGER, MAX_MPM, MESHES_FRAME, Runtime, TILES_FRAME, templates_buffer};
use super::tables::Scene;
use super::{budget, payload};
use crate::sync::Found;
use crate::{Planets, View};

/// Frames between two readings of the device's memory, ~1 s at 120 Hz.
const VRAM_EVERY: u32 = 120;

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
        let ceiling = budget::ceiling(device.limits().max_storage_buffer_binding_size);
        // The swap is already done, so its copies go now: a frame that returns early dropped
        // them with its encoder, and the GPU state restarted empty (#2114).
        let mut moved = device.create_command_encoder(&wgpu::CommandEncoderDescriptor {
            label: Some("kooch_terrain::runtime::grow"),
        });
        if self.grow(device, queue, &mut moved, count, ceiling) {
            queue.submit([moved.finish()]);
        }
        let mut encoder = device.create_command_encoder(&wgpu::CommandEncoderDescriptor {
            label: Some("kooch_terrain::runtime"),
        });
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
            lod_scale: self.detail.scale,
        });
        let c = self.buffers.capacity;
        meshes.ask_region(Some(RegionAsk {
            size: RegionSize {
                rows: 2 * c.slots,
                meshes: c.meshes,
                sizes: self.payload.sizes,
                meshlets_per_mesh: self.mpm,
            },
            renderers: inputs.renderers,
        }));
        let Some(region) = meshes.region().cloned() else {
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
        let still =
            bytes == self.uploaded && edits.is_empty() && !self.abort && !republish && !t.placed;
        // A tier still up holds work back: asleep, that work would wait for the camera (#2119).
        let busy = self
            .ring
            .last
            .is_some_and(|s| s.phase != IDLE || s.listed > 0 || s.tau > 0.0);
        self.quiet = match still && !busy {
            true => self.quiet.saturating_add(1),
            false => 0,
        };
        let tiled = self.tiles.level != u32::MAX;
        if self.quiet > LINGER {
            // Asleep, every block is as the settings ask: with tiles off, none has one.
            if !tiled {
                self.payload.hold_tiles(device, false);
            }
            return false;
        }
        if tiled {
            self.payload.hold_tiles(device, true);
        }
        self.upload(device, queue);
        self.uploaded = bytes;
        let mut flags = 0;
        for (on, flag) in [
            (!edits.is_empty(), F_EDIT),
            (self.abort, F_ABORT),
            (self.tables.placed, F_PLACE),
            (republish, F_REPUBLISH),
        ] {
            flags |= if on { flag } else { 0 };
        }
        let (lists, stacks) = c.offsets();
        let size = region.size;
        let frame = Frame {
            nodes: c.nodes,
            draws: c.slots.min(size.rows / 2),
            slots: c.slots.min(self.budget),
            meshes: c.meshes.min(size.meshes),
            rows: size.rows,
            mpm: size.meshlets_per_mesh.min(MAX_MPM),
            planets: count,
            passes: self.sources.len() as u32,
            max_root: self.tables.max_root,
            gen_tiles: c.gen_tiles,
            tiles_frame: TILES_FRAME,
            counts_frame: MESHES_FRAME,
            writes_frame: MESHES_FRAME,
            // Not `gen_tiles`, the stride of a job list a generation in flight reads.
            target_tiles: c.gen_tiles.min(self.batch),
            flags,
            jobs: c.jobs,
            sizes: [
                self.payload.sizes.vertices,
                self.payload.sizes.meshlet_vertices,
                self.payload.sizes.triangle_bytes,
                self.payload.sizes.meshlets,
            ],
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
            units: c.units(),
            units_frame: self.tiles.work.max(1),
            detail: self.tiles.level,
            _pad: [0; 2],
        };
        queue.write_buffer(&self.buffers.frame, 0, bytemuck::bytes_of(&frame));
        let bound = Bound {
            buffers: &self.buffers,
            region: &region,
            payload: &self.payload.buffers,
            free: &self.payload.free,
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
            &self.sources,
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
                sources: &self.sources,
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
    ) -> bool {
        let c = self.buffers.capacity;
        let mut want = c;
        let mut sizes = self.payload.sizes;
        want.planets = c.planets.max(planets.next_power_of_two());
        // A file read or a driver query; what others take moves slowly, so every ~1 s is enough.
        if self
            .vram_read
            .is_none_or(|at| self.frame.wrapping_sub(at) >= VRAM_EVERY)
        {
            self.vram = kooch_core::gpu::vram::read(device, &device.adapter_info());
            self.vram_read = Some(self.frame);
        }
        let [held, _] = self.memory();
        self.cap = budget::cap(self.vram, held).min(self.limit);
        let mut spare = self.cap.saturating_sub(held);
        if let Some(s) = self.ring.last.filter(|s| s.frame > self.grew) {
            let slots = s.slots.saturating_sub(s.free_slots);
            let live = [s.live[0], s.live[1], s.live[2].saturating_mul(4), s.live[3]];
            // A block costs its slot and its payload, doubled for the room its arrays grow into.
            let payload: u64 = s
                .live
                .iter()
                .zip(budget::ELEMENT_BYTES)
                .map(|(&n, bytes)| u64::from(n) * bytes)
                .sum();
            let per_block = self.atlas.slot_bytes() + 2 * payload / u64::from(slots.max(1));
            // In flight a block holds what it shows and what replaces it: read then, the budget fell
            // and took back blocks the next plan split again, for ever (#2118).
            let landed = s.phase == IDLE;
            if landed {
                self.budget = budget::blocks(slots, live, ceiling, u32::MAX)
                    .min(budget::affordable(self.cap, per_block));
            }
            // Only while the atlas, not the pool's bytes, is what stops the ground.
            let bound = self.budget > c.slots;
            // Only a slot refusal is cured by more slots. `worst` also rises on tile, unknown and
            // blocked refusals, and stays stale between plans: 5 of 8 steps on earth_test_100 (#2114).
            let [room, tiles, unknown, blocked, broods] = s.refused;
            // A tier above zero is demand past the atlas, held back before it could be refused.
            let starved = room > self.room_refused || s.sigma > 0.0;
            self.room_refused = room;
            let step = 1024 * self.atlas.slot_bytes();
            // The fullest array, of what it may still grow to. Slots do not count: their tier gives
            // a full atlas to what ranks highest.
            let mut share = 0f32;
            if bound && starved && spare >= step && u64::from(slots) * 8 > u64::from(c.slots) * 7 {
                let more = self.atlas.capacity() + 1024;
                if self.atlas.grow(device, queue, more) {
                    spare -= step;
                    want.slots = self.atlas.capacity();
                    tracing::info!(
                        target: "kooch_terrain",
                        slots = more,
                        worst = s.worst,
                        refused_room = room,
                        refused_tiles = tiles,
                        refused_unknown = unknown,
                        refused_blocked = blocked,
                        refused_broods = broods,
                        "terrain atlas grew"
                    );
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
                &mut sizes.vertices,
                &mut sizes.meshlet_vertices,
                &mut sizes.triangle_bytes,
                &mut sizes.meshlets,
            ];
            // The heap bumps triangles in words.
            let used = [
                s.bumps[0],
                s.bumps[1],
                s.bumps[2].saturating_mul(4),
                s.bumps[3],
            ];
            let arrays = room
                .into_iter()
                .zip(used)
                .zip(live)
                .zip(ceiling)
                .zip(payload::COSTS);
            for ((((room, used), live), most), cost) in arrays {
                let afford = u64::from(*room) + spare / cost;
                let afford = afford.min(u64::from(u32::MAX)) as u32;
                let reach = most.min(afford).max(*room);
                // What is held, not the bump: the bump never falls.
                share = share.max(live as f32 / reach.max(1) as f32);
                if full(used, *room) {
                    let grown = room.saturating_mul(2).min(reach).max(*room);
                    spare = spare.saturating_sub(u64::from(grown - *room) * cost);
                    *room = grown;
                }
            }
            self.mpm = self.mpm.max(s.largest.min(MAX_MPM));
            let free = c.slots.min(self.budget).saturating_sub(slots);
            let finer = u64::from(free) * 8 > u64::from(c.slots);
            if landed {
                self.detail.settle(&s, self.frame, share, finer);
                self.batch = budget::batch(slots, share);
            }
        }
        want.meshes = want.meshes.max(2 * want.slots + c.jobs);
        let mut grew = self.payload.grow(device, encoder, sizes);
        if want != c {
            self.buffers.grow(device, queue, encoder, want);
            grew = true;
        }
        if grew {
            self.grew = self.frame;
        }
        grew
    }
}

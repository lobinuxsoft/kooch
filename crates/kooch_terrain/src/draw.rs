//! What draws the blocks: one mesh per draw index, handed to the renderer each frame for its
//! planet's entity, so a planet is one entity however many blocks it shows (#1991). A block that
//! changes level stays on screen until what replaces it has its mesh, as Zylann's octree does: see
//! [`swap`].
//!
//! A block's mesh is counted, given ranges of the terrain's region of the meshlet pool by
//! [`arena`] and written in place by the GPU in the same frame; its row and descriptor are the
//! region's too, so no mesh is asked of the renderer (#2076).
//!
//! Each block has [`PARTS`] meshes, its interior, seam and overlap (#1999): a draw `d` is index
//! `d / PARTS`'s [`Part`] `d % PARTS`. A neighbour's change re-meshes the seam alone, and a new
//! block is shown once all are in hand.

mod arena;
mod rows;
mod swap;

use std::collections::HashMap;

use glam::{DVec3, Mat4, Vec3};
use kooch_core::Guid;
use kooch_core::resource::Resources;
use kooch_ecs::entity::Entity;
use kooch_ecs::hierarchy::{GridCell, WorldOrigin};
use kooch_render::meshlet::{GpuMeshes, MeshBounds};

use crate::mesh::{PARTS, Part};
use crate::seam::levels;
use crate::sync::Found;
use crate::{BLOCK_SAMPLES, BlockKey, BlockPool, CountedBlock, Near, Pipeline, WriteJob};

/// A counted mesh waiting for room in the region and its write.
#[derive(Clone, Copy)]
struct Asked {
    block: CountedBlock,
}

/// Per draw index, as parallel arrays; the per-mesh ones hold [`PARTS`] entries an index. An index
/// outlives its block's pool slot while it lingers.
#[derive(Default)]
pub(crate) struct Blocks {
    key: Vec<Option<BlockKey>>,
    /// The block's corner in its planet's space.
    origin: Vec<DVec3>,
    /// Per mesh, about how many: counted from triangle bytes, which round up per meshlet.
    triangles: Vec<u32>,
    meshlets: Vec<u32>,
    /// Per mesh, the region mesh id on screen.
    mesh: Vec<Option<u32>>,
    /// Per mesh, written and waiting for its swap, and the epoch it answers.
    staged: Vec<Option<u32>>,
    staged_epoch: Vec<u64>,
    /// Per mesh, whether a change waits: `staged`, or with none, taking the mesh away.
    pending: Vec<bool>,
    asked: Vec<Option<Asked>>,
    /// Per mesh, whether it is in hand: written, or nothing to draw.
    held: Vec<bool>,
    shown: Vec<bool>,
    free: Vec<u32>,
    /// Every block holding an index. Streaming bookkeeping, CPU only.
    of_key: HashMap<BlockKey, u32>,
    /// Nothing waits and nothing lingers, so [`Blocks::swap`] has nothing to do.
    settled: bool,
    /// The earliest epoch still being counted or written, this frame; see [`Pipeline::frontier`].
    frontier: u64,
    /// Per mesh, what its region row holds: draw `d` is row `d`.
    sent: Vec<Option<rows::Row>>,
    arena: arena::Arena,
    /// The region generation the rows and descriptors were written for.
    generation: Option<u32>,
}

/// What [`Blocks::draw`] reads of the frame.
pub(crate) struct Frame<'a> {
    pub device: &'a wgpu::Device,
    pub queue: &'a wgpu::Queue,
    pub pool: &'a BlockPool,
    pub placed: &'a [Option<usize>],
    pub found: &'a [Found],
}

impl Blocks {
    /// The pool changed: something may now wait or linger.
    pub(crate) fn unsettle(&mut self) {
        self.settled = false;
    }

    /// Nothing waits to be shown or retired.
    pub(crate) fn settled(&self) -> bool {
        self.settled
    }

    /// Takes the meshes just counted and writes every one the region has room for.
    /// A block already on screen takes its new mesh at once; a new one waits hidden for
    /// [`Blocks::swap`], which needs its transform propagated first.
    pub(crate) fn draw(
        &mut self,
        resources: &mut Resources,
        frame: &Frame,
        terrain: &mut Pipeline,
        counted: &mut Vec<CountedBlock>,
    ) {
        let Some(mut meshes) = resources.remove::<GpuMeshes>() else {
            counted.clear();
            return;
        };
        for block in counted.drain(..) {
            self.ask(block);
        }
        self.write(frame, terrain, &mut meshes);
        resources.insert(meshes);
    }

    fn ask(&mut self, block: CountedBlock) {
        self.settled = false;
        let s = self.index_of(block.key) as usize;
        let d = s * PARTS + block.part as usize;
        self.origin[s] = block.origin;
        if block.sizes.meshlets == 0 {
            self.asked[d] = None;
            self.held[d] = true;
            self.triangles[d] = 0;
            self.meshlets[d] = 0;
            self.stage(d, None, block.epoch);
            return;
        }
        self.asked[d] = Some(Asked { block });
    }

    /// Gives every asked mesh its ranges and writes it, in one pass; one that does not fit waits for
    /// the region to grow.
    fn write(&mut self, frame: &Frame, terrain: &mut Pipeline, meshes: &mut GpuMeshes) {
        // No block has ever been counted: a scene without planets reserves nothing.
        let rows = self.mesh.len() as u32;
        if rows == 0 {
            return;
        }
        meshes.ask_region(Some(kooch_render::meshlet::RegionAsk {
            size: self.arena.want(rows),
            renderers: self.renderers(frame),
        }));
        let (Some(region), Some(buffers)) = (meshes.region().cloned(), meshes.buffers().cloned())
        else {
            return;
        };
        let mut jobs = Vec::new();
        let mut done = Vec::new();
        for d in 0..self.asked.len() {
            let Some(Asked { block }) = self.asked[d] else {
                continue;
            };
            // Its slot went to another block, or its planet regenerated: the tile is not its mesh.
            let fresh = frame.pool.key(block.slot) == Some(block.key)
                && terrain.revision(block.key.planet) == block.revision;
            if !fresh {
                self.asked[d] = None;
                continue;
            }
            // A tile it borrowed changed hands since the count: the write would mesh otherwise.
            if block.part == Part::Seam && !block.near.holds(frame.pool, block.key) {
                self.asked[d] = None;
                terrain.remesh(block.slot, Part::Seam, block.epoch);
                continue;
            }
            let bounds = bounds_of(block.voxel, &block.near);
            let Some((id, at)) = self.arena.alloc(block.sizes, bounds, region.size) else {
                continue;
            };
            self.asked[d] = None;
            jobs.push(WriteJob::new(
                block.slot,
                block.voxel,
                block.sizes,
                &at,
                block.near,
                block.cuts,
                block.part,
            ));
            rows::describe(frame.queue, &region, &self.arena, id);
            done.push((d, id, block));
        }
        terrain.write(frame.device, frame.queue, &buffers, &jobs);
        for (d, id, block) in done {
            self.written(frame, d, id, block);
        }
    }

    fn written(&mut self, frame: &Frame, d: usize, id: u32, block: CountedBlock) {
        let placed = frame.placed.get(block.key.planet as usize).copied();
        if placed
            .flatten()
            .and_then(|at| frame.found.get(at))
            .is_none()
        {
            self.arena.free(id);
            return;
        }
        self.settled = false;
        self.held[d] = true;
        self.triangles[d] = block.sizes.triangle_bytes / 3;
        self.meshlets[d] = block.sizes.meshlets;
        // Staged even on screen: a seam counted for its neighbours' change waits for them (#1999).
        self.stage(d, Some(id), block.epoch);
    }

    fn stage(&mut self, d: usize, mesh: Option<u32>, epoch: u64) {
        self.settled = false;
        self.pending[d] = true;
        self.staged_epoch[d] = epoch;
        if let Some(old) = std::mem::replace(&mut self.staged[d], mesh) {
            self.arena.free(old);
        }
    }

    /// Hides the index and gives its meshes back.
    fn drop_meshes(&mut self, s: usize) {
        for d in s * PARTS..(s + 1) * PARTS {
            for mesh in [self.mesh[d].take(), self.staged[d].take()]
                .into_iter()
                .flatten()
            {
                self.arena.free(mesh);
            }
            self.pending[d] = false;
        }
        self.shown[s] = false;
    }

    /// What the terrain's meshes hold of the region, holes left out.
    pub(crate) fn used(&self) -> kooch_render::meshlet::GpuMeshSizes {
        self.arena.used()
    }

    /// Triangles on screen, lingering blocks included.
    pub(crate) fn triangles(&self) -> u64 {
        self.on_screen(&self.triangles)
    }

    /// Meshlets on screen, lingering blocks included.
    pub(crate) fn meshlets(&self) -> u64 {
        self.on_screen(&self.meshlets)
    }

    fn on_screen(&self, per_mesh: &[u32]) -> u64 {
        let shown = per_mesh.iter().enumerate();
        shown
            .filter(|(d, _)| self.shown[d / PARTS])
            .map(|(_, &n)| u64::from(n))
            .sum()
    }

    /// Whether every one of index `s`'s meshes is in hand.
    fn complete(&self, s: usize) -> bool {
        self.held[s * PARTS..(s + 1) * PARTS].iter().all(|&h| h)
    }

    /// Whether mesh `d`'s waiting change may go on screen: every change of its epoch is in. No
    /// timeout: a seam shown before the block it meets is a hole or a double surface.
    fn due(&self, d: usize) -> bool {
        self.pending[d] && self.staged_epoch[d] < self.frontier
    }

    /// Whether index `s` can go on screen as it is: every mesh in hand, every waiting change due.
    fn ready(&self, s: usize) -> bool {
        self.complete(s) && (s * PARTS..(s + 1) * PARTS).all(|d| !self.pending[d] || self.due(d))
    }

    /// Whether `key` is on screen or ready to be.
    fn built(&self, key: BlockKey) -> bool {
        self.of_key.get(&key).is_some_and(|&i| {
            let s = i as usize;
            self.complete(s) && (self.shown[s] || self.ready(s))
        })
    }

    /// The draw index of `key`, taken from the free list when it has none.
    fn index_of(&mut self, key: BlockKey) -> u32 {
        if let Some(&i) = self.of_key.get(&key) {
            return i;
        }
        let i = self.free.pop().unwrap_or_else(|| {
            self.key.push(None);
            self.origin.push(DVec3::ZERO);
            self.shown.push(false);
            for _ in 0..PARTS {
                self.triangles.push(0);
                self.meshlets.push(0);
                self.mesh.push(None);
                self.staged.push(None);
                self.staged_epoch.push(0);
                self.pending.push(false);
                self.asked.push(None);
                self.held.push(false);
            }
            (self.key.len() - 1) as u32
        });
        self.key[i as usize] = Some(key);
        self.of_key.insert(key, i);
        i
    }
}

/// A block's extent in its own space: its vertices sit within one cell of its sides, and a cell it
/// borrows from a coarser neighbour is that neighbour's.
fn bounds_of(voxel: f32, near: &Near) -> MeshBounds {
    let up = near
        .sides
        .iter()
        .map(|&side| levels(side))
        .max()
        .unwrap_or(0);
    let reach = (1u64 << up.min(62)) as f32;
    let side = BLOCK_SAMPLES as f32;
    MeshBounds {
        center: Vec3::splat(side * 0.5 * voxel),
        radius: (side * 0.5 + reach) * voxel * 3f32.sqrt(),
    }
}

/// A block's matrix relative to the world origin: its corner carried by the planet's in f64, the
/// cells subtracted in integers, and only then narrowed. The corner is a planet radius out, where
/// f32 steps half a metre (#51).
/// What a planet's blocks are placed from: when it changes, every block is placed again.
#[derive(Clone, Copy, PartialEq)]
struct Pose {
    entity: Entity,
    world: Mat4,
    at: DVec3,
    cell: GridCell,
    origin: WorldOrigin,
    material: Option<Guid>,
}

impl Pose {
    fn of(planet: &Found, origin: WorldOrigin) -> Self {
        Self {
            entity: planet.entity,
            world: planet.world,
            at: planet.at,
            cell: planet.cell,
            origin,
            material: planet.planet.material,
        }
    }

    /// A block's matrix relative to the world origin, from its corner in the planet's space.
    fn place(&self, corner: DVec3) -> Mat4 {
        let (scale, rotation, _) = self.world.to_scale_rotation_translation();
        let corner = self.at + self.world.as_dmat4().transform_vector3(corner);
        let corner = corner - self.origin.from(Some(&self.cell));
        Mat4::from_scale_rotation_translation(scale, rotation, corner.as_vec3())
    }
}

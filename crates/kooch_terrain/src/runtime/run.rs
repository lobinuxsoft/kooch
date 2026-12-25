//! The runtime as the terrain owns it (#2076): it uploads the tables, records the fixed list and
//! reads the stats late. The CPU's frame cost is the upload and the recording, nothing it waits on.

use std::sync::Arc;

use glam::DVec3;
use kooch_render::meshlet::{GpuMeshSizes, MeshInstance};
use kooch_render::settings::TerrainTiles;

use super::buffers::{Buffers, Capacity};
use super::groups::Groups;
use super::layout::{MAX_PASSES, RuntimeStats};
use super::passes::{Pass, compile};
use super::record::sorted;
use super::ring::Ring;
use super::shaders::MODULES;
use super::tables::Tables;
use crate::stamp::GpuStamp;
use crate::{BARE_SPHERE, BlockAtlas, DEFAULT_CAPACITY, Field, GeneratePass, StampBuffer};

/// Frames recorded after the last sign of work, so stats that arrive late still find it.
pub(super) const LINGER: u32 = 8;
/// Tiles one generation takes, and what a frame generates, counts and writes of it.
const GEN_TILES: u32 = 1024;
pub(super) const TILES_FRAME: u32 = 128;
pub(super) const MESHES_FRAME: u32 = 256;
/// Meshlets one mesh may hold: the cull's arena per mesh.
pub(super) const MAX_MPM: u32 = 312;

/// A distinct generator: its WGSL, what fills tiles with its distance, and what paints meshes with
/// its layers.
pub(crate) struct Source {
    wgsl: String,
    pub generate: GeneratePass,
    pub paint: [Pass; 2],
}

impl Source {
    fn new(device: &wgpu::Device, wgsl: &str, atlas: &BlockAtlas) -> Result<Self, String> {
        Ok(Self {
            generate: GeneratePass::new(device, wgsl, atlas, 1)?,
            paint: crate::paint::passes(device, wgsl, atlas.tiles())?,
            wgsl: wgsl.to_owned(),
        })
    }
}

pub(crate) struct Runtime {
    pub(super) atlas: BlockAtlas,
    /// The first is the bare sphere and always stays.
    pub(super) sources: Vec<Source>,
    pub(super) planet_pass: Vec<u32>,
    pub(super) revision: Vec<u32>,
    pub(super) stamps: StampBuffer,
    /// Count and write.
    pub(super) mesh: [Pass; 2],
    pub(super) table: wgpu::Buffer,
    pub(super) passes: Vec<Pass>,
    pub(super) buffers: Buffers,
    pub(super) groups: Groups,
    pub(super) templates: wgpu::Buffer,
    pub(super) generation: Option<u32>,
    pub(super) ring: Ring,
    pub(super) tables: Tables,
    /// The tables as last uploaded: equal bytes mean a still frame.
    pub(super) uploaded: Vec<u8>,
    pub(super) frame: u32,
    pub(super) quiet: u32,
    pub(super) payload: super::payload::Payload,
    pub(super) mpm: u32,
    pub(super) abort: bool,
    pub(super) edits: Vec<(u32, DVec3, DVec3)>,
    /// The frame of the last growth: stats from before it do not grow again.
    pub(super) grew: u32,
    /// Slot refusals seen in the last readback; the atlas grows only when they rise.
    pub(super) room_refused: u32,
    /// This frame recorded, so the moved list is this frame's.
    pub(super) recorded: bool,
    /// Blocks the pool's bytes allow at what a block costs now; the plan holds no more.
    pub(super) budget: u32,
    /// The device's memory as last read, and the frame it was read on.
    pub(super) vram: Option<kooch_core::gpu::vram::Vram>,
    pub(super) vram_read: Option<u32>,
    /// The most bytes the terrain may hold (#2114).
    pub(super) cap: u64,
    /// A ceiling below `cap` a host imposes: the stress test squeezes the budget with it.
    pub(super) limit: u64,
    pub(super) detail: super::budget::Detail,
    /// Blocks one generation may make: what the payload has room for.
    pub(super) batch: u32,
    /// Which faces get tiles, and how much of them a frame paints (#2067).
    pub(super) tiles: TerrainTiles,
}

fn first(passes: Vec<Pass>) -> Result<Pass, String> {
    passes
        .into_iter()
        .next()
        .ok_or_else(|| "a mesh pass compiled empty".to_owned())
}

pub(super) fn templates_buffer(device: &wgpu::Device, count: usize) -> wgpu::Buffer {
    device.create_buffer(&wgpu::BufferDescriptor {
        label: Some("kooch_terrain::runtime::templates"),
        size: (count.max(1) * size_of::<MeshInstance>()) as u64,
        usage: wgpu::BufferUsages::STORAGE | wgpu::BufferUsages::COPY_DST,
        mapped_at_creation: false,
    })
}

impl Runtime {
    pub fn new(device: &wgpu::Device, queue: &wgpu::Queue) -> Result<Self, String> {
        let shared = device.limits().max_compute_workgroup_storage_size;
        if shared < crate::mesh::WRITE_SHARED_BYTES {
            return Err(format!(
                "planet meshing needs {} bytes of workgroup memory, the device gives {shared}",
                crate::mesh::WRITE_SHARED_BYTES
            ));
        }
        let atlas = BlockAtlas::new(device, DEFAULT_CAPACITY);
        let bare = Source::new(device, BARE_SPHERE, &atlas)?;
        let tiles = atlas.tiles();
        let constants = [
            ("TILES_X", f64::from(tiles.x)),
            ("TILES_Y", f64::from(tiles.y)),
        ];
        let [count, write] = crate::mesh::sources();
        let mesh = [
            first(compile(
                device,
                "terrain_count",
                &count,
                &["count_main"],
                &constants,
            )?)?,
            first(compile(
                device,
                "terrain_write",
                &write,
                &["write_main"],
                &constants,
            )?)?,
        ];
        let mut passes = Vec::new();
        for module in MODULES {
            passes.extend(compile(
                device,
                module.name,
                &module.source(),
                module.entries,
                &[],
            )?);
        }
        let slots = atlas.capacity();
        let jobs = 4 * GEN_TILES;
        let capacity = Capacity {
            nodes: (2 * slots).next_multiple_of(8),
            slots,
            meshes: 2 * slots + jobs,
            planets: 4,
            gen_tiles: GEN_TILES,
            jobs,
            moved: 1024,
        };
        Ok(Self {
            atlas,
            sources: vec![bare],
            planet_pass: Vec::new(),
            revision: Vec::new(),
            stamps: StampBuffer::new(device),
            mesh,
            table: crate::mesh::table(device),
            passes: sorted(passes)?,
            buffers: Buffers::new(device, queue, capacity),
            groups: Groups::default(),
            templates: templates_buffer(device, 1),
            generation: None,
            ring: Ring::new(device),
            tables: Tables::default(),
            uploaded: Vec::new(),
            frame: 0,
            quiet: 0,
            payload: super::payload::Payload::new(
                device,
                GpuMeshSizes {
                    vertices: 1 << 20,
                    meshlet_vertices: 1 << 21,
                    triangle_bytes: 1 << 23,
                    meshlets: 1 << 16,
                },
            ),
            mpm: 64,
            abort: false,
            edits: Vec::new(),
            grew: 0,
            room_refused: 0,
            recorded: false,
            budget: u32::MAX,
            vram: None,
            vram_read: None,
            cap: super::budget::CAP,
            limit: u64::MAX,
            detail: super::budget::Detail::default(),
            batch: u32::MAX,
            tiles: TerrainTiles::default(),
        })
    }

    /// Generates `planet` with `source` from now on; call it too when the planet's shape changes.
    /// A generation in flight is dropped, so no mesh of the old shape lands. A source that does not
    /// compile leaves the bare sphere and says why.
    pub fn set_generator(
        &mut self,
        device: &wgpu::Device,
        planet: u32,
        source: &str,
    ) -> Result<(), String> {
        let p = planet as usize;
        if self.planet_pass.len() <= p {
            self.planet_pass.resize(p + 1, 0);
            self.revision.resize(p + 1, 0);
        }
        self.revision[p] = self.revision[p].wrapping_add(1);
        self.abort = true;
        let result = match self.sources.iter().position(|known| known.wgsl == source) {
            Some(pass) => {
                self.planet_pass[p] = pass as u32;
                Ok(())
            }
            None if self.sources.len() >= MAX_PASSES => {
                self.planet_pass[p] = 0;
                Err(format!("more than {MAX_PASSES} distinct planet generators"))
            }
            None => match Source::new(device, source, &self.atlas) {
                Ok(made) => {
                    self.sources.push(made);
                    self.planet_pass[p] = (self.sources.len() - 1) as u32;
                    Ok(())
                }
                Err(why) => {
                    self.planet_pass[p] = 0;
                    Err(why)
                }
            },
        };
        self.prune();
        result
    }

    /// Blocks that already stand are meshed again where `tiles` asks otherwise.
    pub fn set_tiles(&mut self, tiles: TerrainTiles) {
        if tiles != self.tiles {
            self.tiles = tiles;
            self.quiet = 0;
        }
    }

    /// Drops the generators no planet uses, so editing one does not pile them up.
    fn prune(&mut self) {
        let mut kept = vec![false; self.sources.len()];
        kept[0] = true;
        for &pass in &self.planet_pass {
            if let Some(keep) = kept.get_mut(pass as usize) {
                *keep = true;
            }
        }
        let mut remap = vec![0u32; kept.len()];
        let mut next = 0u32;
        for (old, keep) in kept.iter().enumerate() {
            remap[old] = next;
            next += u32::from(*keep);
        }
        let mut keep = kept.into_iter();
        self.sources.retain(|_| keep.next().unwrap_or(false));
        for pass in &mut self.planet_pass {
            *pass = remap.get(*pass as usize).copied().unwrap_or(0);
        }
    }

    pub fn set_stamps(
        &mut self,
        planet: u32,
        stamps: &Arc<[GpuStamp]>,
        fields: &[(kooch_core::Guid, Arc<Field>)],
    ) {
        self.stamps.set(planet, stamps, fields);
    }

    /// Generates again what `planet` holds inside `boxes`, planet space; `None` is all of it.
    pub fn edit(&mut self, planet: u32, boxes: Option<&[(DVec3, DVec3)]>) {
        match boxes {
            Some(boxes) => self
                .edits
                .extend(boxes.iter().map(|&(lo, hi)| (planet, lo, hi))),
            None => self
                .edits
                .push((planet, DVec3::NEG_INFINITY, DVec3::INFINITY)),
        }
    }

    /// Atlas tiles: the most blocks drawn at once.
    pub fn capacity(&self) -> u32 {
        self.buffers.capacity.slots
    }

    /// Blocks the meshlet pool's bytes allow, at most the atlas.
    pub fn budget(&self) -> u32 {
        self.budget.min(self.buffers.capacity.slots)
    }

    /// Bytes the terrain holds (atlas and payload), and the most it may hold.
    /// What the LOD distance is scaled by: 1 unless memory is short (#2114).
    pub fn lod_scale(&self) -> f32 {
        self.detail.scale
    }

    pub fn memory(&self) -> [u64; 2] {
        [self.atlas.bytes() + self.region_bytes()[1], self.cap]
    }

    /// The region's payload: bytes live meshes take, and bytes its own buffers reserve.
    pub fn region_bytes(&self) -> [u64; 2] {
        let s = self.payload.sizes;
        let room = [
            s.vertices,
            s.meshlet_vertices,
            s.triangle_bytes / 4,
            s.meshlets,
        ];
        let live = self.ring.last.map_or([0; 4], |s| s.live);
        let bytes = |n: [u32; 4]| {
            n.iter()
                .zip(super::budget::ELEMENT_BYTES)
                .map(|(&n, b)| u64::from(n) * b)
                .sum()
        };
        [bytes(live), bytes(room)]
    }

    /// The buffers the region's meshlets live in, for the renderer to bind (#2078).
    pub fn payload(&self) -> &kooch_render::meshlet::TerrainPayload {
        &self.payload.buffers
    }

    /// The planets the GI rays colour a terrain hit by (#2158), current this frame.
    pub fn field(&self) -> kooch_render::meshlet::TerrainField {
        kooch_render::meshlet::TerrainField {
            planets: self.buffers.planets.clone(),
            levels: self.buffers.levels.clone(),
            templates: self.templates.clone(),
        }
    }

    /// How many times the runtime's own buffers were replaced by a growth, heap included.
    #[cfg(test)]
    pub(crate) fn version(&self) -> u64 {
        self.buffers.version
    }

    /// Holds the terrain under `bytes`, below what the device would allow.
    #[cfg(test)]
    pub(crate) fn squeeze(&mut self, bytes: u64) {
        self.limit = bytes;
    }

    /// The newest stats read back, a few frames old.
    pub fn stats(&self) -> Option<RuntimeStats> {
        self.ring.last
    }

    /// The spheres this frame's rows left or took, `moved[0].x` of them; `None` on a frame it did
    /// not record, whose list would be an older frame's.
    pub fn moved(&self) -> Option<&wgpu::Buffer> {
        self.recorded.then_some(&self.buffers.moved)
    }
}

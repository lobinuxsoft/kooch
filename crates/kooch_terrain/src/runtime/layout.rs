//! What the CPU writes and reads of the runtime's buffers. Mirrors common.wgsl and stats.wgsl; a
//! test holds every size to naga's layout.

use bytemuck::{Pod, Zeroable};

/// An empty index, as in common.wgsl.
pub const NONE: u32 = u32::MAX;
/// Views per planet the GPU keeps.
pub const MAX_VIEWS: usize = 4;
/// Levels per planet in the level and view tables.
pub const LEVELS: usize = 64;
/// Generate passes, one per distinct generator.
pub const MAX_PASSES: usize = 8;
/// Indirect args slots, four words each.
pub const ARGS_SLOTS: u64 = 21;
/// Chunk slices, 256 bytes apart.
pub const SLICES: u64 = 26;
pub const SLICE_STRIDE: u64 = 256;
pub const SLICE_GEN: u64 = 0;
pub const SLICE_COUNT: u64 = 8;
pub const SLICE_WRITE: u64 = 9;
/// One a generator, as `SLICE_GEN`.
pub const SLICE_PAINT: u64 = 10;
pub const SLICE_TILE: u64 = 18;
/// Indirect args slots the CPU dispatches from.
pub const A_PLAN: u64 = 0;
pub const A_TOUCH: u64 = 1;
pub const A_ENTER: u64 = 2;
pub const A_JOBS: u64 = 3;
pub const A_GEN: u64 = 4;
pub const A_COUNT: u64 = 12;
pub const A_ALLOC: u64 = 13;
pub const A_WRITE: u64 = 14;
pub const A_FREE: u64 = 15;
pub const A_COMMIT: u64 = 16;
pub const A_NEAR: u64 = 17;
pub const A_ABORT: u64 = 18;
pub const A_ABORT_JOBS: u64 = 19;
pub const A_TILE: u64 = 20;

/// Planet flags.
pub const P_ALIVE: u32 = 1;
pub const P_SMALL: u32 = 2;
pub const P_PLANE: u32 = 4;
pub const P_PLACED: u32 = 8;
pub const P_POSED: u32 = 16;
/// Frame flags.
pub const F_EDIT: u32 = 1;
pub const F_REPUBLISH: u32 = 2;
pub const F_ABORT: u32 = 4;
pub const F_PLACE: u32 = 8;
/// `Control.phase` while no generation is in flight.
pub const IDLE: u32 = 0;

/// Bytes of the GPU-only records the CPU only sizes.
pub const NODE_BYTES: u64 = 160;
pub const DRAW_BYTES: u64 = 112;
pub const CONTROL_BYTES: u64 = 198 * 4;
pub const HEAP_WORDS: usize = 512 + 4 + 4 + 4 + 768 + 1;
pub const JOB_META_BYTES: u64 = 16;
/// Two words of four, then the vertex page table. Mirrors `Mesh` in common.wgsl.
pub const MESH_BYTES: u64 = 32 + 4 * crate::mesh::PAGES as u64;
/// Words of a count: sizes, cuts, then what may hold surface. Mirrors `COUNT_WORDS`.
pub const COUNT_WORDS: u64 = 39;

#[repr(C)]
#[derive(Clone, Copy, Debug, Default, PartialEq, Pod, Zeroable)]
pub struct Frame {
    pub nodes: u32,
    pub draws: u32,
    pub slots: u32,
    pub meshes: u32,
    pub rows: u32,
    pub mpm: u32,
    pub planets: u32,
    pub passes: u32,
    pub max_root: u32,
    pub gen_tiles: u32,
    pub tiles_frame: u32,
    pub counts_frame: u32,
    pub writes_frame: u32,
    pub target_tiles: u32,
    pub flags: u32,
    pub jobs: u32,
    /// Payload elements: vertices, meshlet vertices, triangle bytes, meshlets.
    pub sizes: [u32; 4],
    pub list_a: u32,
    pub list_b: u32,
    pub list_g: u32,
    pub list_s: u32,
    pub stack_brood: u32,
    pub stack_slot: u32,
    pub stack_draw: u32,
    pub slot_gen: u32,
    pub edits: u32,
    pub moved: u32,
    pub frame: u32,
    pub units: u32,
    pub units_frame: u32,
    pub detail: u32,
    pub _pad: [u32; 2],
}

#[repr(C)]
#[derive(Clone, Copy, Debug, Default, PartialEq, Pod, Zeroable)]
pub struct Planet {
    pub radius: f32,
    pub extent: f32,
    pub relief: f32,
    pub depth: f32,
    pub voxel: f32,
    pub lod: f32,
    pub reach: f32,
    pub flags: u32,
    pub root: u32,
    pub deep: u32,
    pub revision: u32,
    pub pass_index: u32,
    pub views: u32,
    pub boxes: u32,
    pub box_count: u32,
    pub floor: u32,
    /// Rotation · scale by column, `w` zero.
    pub turn: [[f32; 4]; 3],
    pub margin: f32,
    pub row_template: u32,
    pub stamps_first: u32,
    pub stamps_count: u32,
}

#[repr(C)]
#[derive(Clone, Copy, Debug, Default, PartialEq, Pod, Zeroable)]
pub struct Level {
    pub origin_cell: [i32; 3],
    pub side: f32,
    pub origin_frac: [f32; 3],
    pub voxel: f32,
    pub k_hi: u32,
    pub k_lo: u32,
    pub k_frac: f32,
    pub _pad: u32,
}

#[repr(C)]
#[derive(Clone, Copy, Debug, Default, PartialEq, Pod, Zeroable)]
pub struct ViewCell {
    pub cell: [i32; 3],
    pub _pad0: u32,
    pub frac: [f32; 3],
    pub _pad1: u32,
}

#[repr(C)]
#[derive(Clone, Copy, Debug, Default, PartialEq, Pod, Zeroable)]
pub struct Eye {
    pub centre: [f32; 3],
    pub horizon: f32,
    pub axis: [f32; 3],
    pub cos: f32,
    pub sin: f32,
    pub core: f32,
    pub _pad: [u32; 2],
}

#[repr(C)]
#[derive(Clone, Copy, Debug, Default, PartialEq, Pod, Zeroable)]
pub struct StampBox {
    pub lo: [f32; 3],
    /// An edit's planet; unused by a stamp's box.
    pub planet: u32,
    pub hi: [f32; 3],
    pub _pad: u32,
}

/// Mirrors `Stats` in stats.wgsl.
#[repr(C)]
#[derive(Clone, Copy, Debug, Default, PartialEq, Pod, Zeroable)]
pub struct RuntimeStats {
    pub frame: u32,
    pub phase: u32,
    pub plan: u32,
    pub commits: u32,
    pub aborted: u32,
    pub stalled: u32,
    pub listed: u32,
    pub jobs: u32,
    pub meshed: u32,
    pub dropped: u32,
    pub largest: u32,
    pub worst: f32,
    pub tau: f32,
    pub moved: u32,
    pub moved_over: u32,
    pub spills: u32,
    pub bumps: [u32; 4],
    pub ids: u32,
    pub broods: u32,
    pub slots: u32,
    pub draws: u32,
    pub free_broods: u32,
    pub free_slots: u32,
    pub free_draws: u32,
    /// Splits and collapses kept back since the start: a new leaf got no mesh.
    pub held: u32,
    /// Payload elements meshes hold now: vertices, meshlet vertices, triangle words, meshlets.
    pub live: [u32; 4],
    /// Refusals since the start: slots, tiles, unknown, blocked, broods (#2114).
    pub refused: [u32; 5],
    /// Frees of a mesh already freed (#2114).
    pub doubles: u32,
    /// The slot tier: the lowest priority a split may take a slot at; 0 while all fit.
    pub sigma: f32,
    /// `Stats` holds vec4s, so WGSL rounds its size to 16 bytes.
    pub _pad: u32,
}

/// The heap as it starts: every free list and the id list empty.
pub fn heap_init() -> Vec<u32> {
    let mut words = vec![0; HEAP_WORDS];
    words[..512].fill(NONE);
    words
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::runtime::shaders::{MODULES, STATS};

    fn sizes(source: &str) -> rustc_hash::FxHashMap<String, u32> {
        let module = naga::front::wgsl::parse_str(source).expect("parses");
        let mut layouter = naga::proc::Layouter::default();
        layouter.update(module.to_ctx()).expect("lays out");
        module
            .types
            .iter()
            .filter_map(|(handle, ty)| Some((ty.name.clone()?, layouter[handle].size)))
            .collect()
    }

    /// A field added to one side only shifts every field after it.
    #[test]
    fn mirrors_match_naga() {
        let common = sizes(&MODULES[1].source());
        let size = |name: &str| common.get(name).copied().unwrap_or(0) as usize;
        assert_eq!(size("Frame"), size_of::<Frame>());
        assert_eq!(size("Planet"), size_of::<Planet>());
        assert_eq!(size("Level"), size_of::<Level>());
        assert_eq!(size("ViewCell"), size_of::<ViewCell>());
        assert_eq!(size("Eye"), size_of::<Eye>());
        assert_eq!(size("Box"), size_of::<StampBox>());
        assert_eq!(size("Held"), 16);
        assert_eq!(size("Node") as u64, NODE_BYTES);
        assert_eq!(size("Draw") as u64, DRAW_BYTES);
        assert_eq!(size("Control") as u64, CONTROL_BYTES);
        assert_eq!(size("Heap"), HEAP_WORDS * 4);
        assert_eq!(size("JobMeta") as u64, JOB_META_BYTES);
        assert_eq!(size("Mesh") as u64, MESH_BYTES);
        assert_eq!(size("GenJob"), size_of::<crate::generate::Job>());
        assert_eq!(size("CountJob"), size_of::<crate::mesh::CountJob>());
        assert_eq!(size("WriteJob"), size_of::<crate::mesh::WriteJob>());
        let stats = sizes(&STATS.source());
        assert_eq!(
            stats.get("Stats").copied().unwrap_or(0) as usize,
            size_of::<RuntimeStats>()
        );
    }
}

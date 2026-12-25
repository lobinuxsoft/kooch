// The terrain runtime on the GPU (#2076): what every pass shares. No bindings here; each pass
// declares the ones it reads, so its layout stays under the device's storage limit.
// Mirrors `runtime/layout.rs`.

const NONE: u32 = 0xffffffffu;
const MAX_VIEWS: u32 = 4u;
// Rows per planet in the level and view tables.
const LEVELS: u32 = 64u;
const SURFACE_WORDS: u32 = 19u;
const ANSWER_WORDS: u32 = 20u;
const BLOCK_SAMPLES: f32 = 16.0;
const COUNT_WORDS: u32 = 39u;
const HIST_BINS: u32 = 64u;
// Over every priority out of view and under those in it: `priority` puts five decades between.
const IN_VIEW: f32 = 0.015625;
const MAX_PASSES: u32 = 8u;

// `Near` sides, as `seam.rs`.
const OWN: u32 = 0u;
const FINER: u32 = 0x80000000u;
const SAME: u32 = 0x40000000u;
const SLOT_BITS: u32 = 24u;
const SLOT_MASK: u32 = 0xffffffu;

const KEEP_SPLIT: f32 = 1.5;
const HORIZON_LEAD: f32 = 1.05;
const HORIZON_KEEP: f32 = 1.15;

// Committed node flags.
const LIVE: u32 = 1u;
const PRESENT: u32 = 2u;
// An edit reached its tile: generated again before it is read as current.
const STALE_TILE: u32 = 4u;
// Its slot went back during a generation that was then dropped: no tile until regenerated.
const TILELESS: u32 = 8u;
const ROOT: u32 = 16u;
// Its planet let go of this tree: retired by the next commit.
const ORPHAN: u32 = 32u;
// Its faces have tiles (#2067).
const TILED: u32 = 64u;

// Staged ops, valid while `op & S_SEEN`.
const S_SEEN: u32 = 1u;
const S_NEW: u32 = 2u;
const S_PRESENT: u32 = 4u;
const S_RETIRE: u32 = 8u;
const S_ENTER: u32 = 16u;
const S_REGEN: u32 = 32u;
const S_SEAM: u32 = 64u;
const S_PROBE: u32 = 128u;
const S_LISTED: u32 = 256u;
const S_SPLIT: u32 = 512u;
const S_COLLAPSE: u32 = 1024u;
// Its count found no surface: absent at commit.
const S_EMPTY: u32 = 2048u;
// Holds a reserved slot the enter pass pops.
const S_SLOT: u32 = 4096u;
// Its slot went back to the stack during the plan.
const S_FREE_SLOT: u32 = 8192u;
// Gets no tiles: its split only waits its turn, or its level asks for none.
const S_PLAIN: u32 = 16384u;
// The seam pass marked it, through `need`.
const NEED_SEAM: u32 = 4u;
// A job of it failed: its tile is generated again.
const NEED_RETRY: u32 = 8u;
// Its split or collapse does not land this commit: set by the hold pass, read in C1.
const NEED_HOLD: u32 = 16u;
// Under a held change, stamped in C1 so C2 reads only its own node.
const NEED_HELD: u32 = 32u;
// A mesh id for a part with nothing to draw; NONE is a part whose mesh got no room.
const EMPTY_MESH: u32 = 0xfffffffeu;
// A stack top above this went below zero. Pops take with one atomicSub and give back a miss, so
// contention never fails a pop while the stack holds entries; passes that pop never push.
const STACK_LIMIT: u32 = 0x7fffffffu;

fn holds_mesh(m: u32) -> bool {
    return m < EMPTY_MESH;
}

// The node part a mesh belongs to, in `Mesh.held.z`.
fn owner_of(x: u32, part: u32) -> u32 {
    return x * 2u + part;
}

// The answer word after the surface words: the planet revision it answers, and this bit once an
// edit reached it.
const ANSWER_STALE: u32 = 0x80000000u;

// Planet flags.
const P_ALIVE: u32 = 1u;
const P_SMALL: u32 = 2u;
const P_PLANE: u32 = 4u;
// Its rows move this frame: the pose or the origin changed.
const P_PLACED: u32 = 8u;
// Its pose changed: moved rows invalidate shadow pages.
const P_POSED: u32 = 16u;
const P_RELEASE: u32 = 32u;

// Frame flags.
const F_EDIT: u32 = 1u;
const F_REPUBLISH: u32 = 2u;
const F_ABORT: u32 = 4u;
const F_PLACE: u32 = 8u;

// Phases.
const IDLE: u32 = 0u;
const PLANNING: u32 = 1u;
const GENERATING: u32 = 2u;
const COUNTING: u32 = 3u;
const WRITING: u32 = 4u;
const COMMITTING: u32 = 5u;
// Between the plan and its jobs, and between the last count and the allocation: one frame each.
const PREPARING: u32 = 6u;
const LEARNING: u32 = 7u;
// Between the last write and the commit: the faces' tiles (#2067).
const PAINTING: u32 = 8u;

// A list entry taking its node out of the tree.
const RETIRE_BIT: u32 = 0x80000000u;
// `Held.old_level` of roots seeded from nothing this generation.
const SEEDED: u32 = 0xfffffffeu;

// Indirect args, four words a slot: what each control step opens.
const A_PLAN: u32 = 0u;
const A_TOUCH: u32 = 1u;
const A_ENTER: u32 = 2u;
const A_JOBS: u32 = 3u;
// One a generate pass.
const A_GEN: u32 = 4u;
const A_COUNT: u32 = 12u;
// Learns from the counts and sizes the meshes, a job a thread.
const A_ALLOC: u32 = 13u;
const A_WRITE: u32 = 14u;
const A_FREE: u32 = 15u;
const A_COMMIT: u32 = 16u;
const A_NEAR: u32 = 17u;
const A_ABORT: u32 = 18u;
const A_ABORT_JOBS: u32 = 19u;
const A_TILE: u32 = 20u;
const ARGS_SLOTS: u32 = 21u;

// A chunk's {first, count, generator}, 256 bytes apart so each pass binds its own at an aligned
// offset.
const SLICE_STRIDE: u32 = 64u;
const SLICE_GEN: u32 = 0u;
const SLICE_COUNT: u32 = 8u;
const SLICE_WRITE: u32 = 9u;
// One a generator, over the same chunk: each paints the meshes of its own planets.
const SLICE_PAINT: u32 = 10u;
const SLICE_TILE: u32 = 18u;
const SLICES: u32 = 26u;

// Answers.
const UNKNOWN: u32 = 0u;
const EMPTY_ANSWER: u32 = 1u;
const SURFACE: u32 = 2u;

struct Node {
    cell: vec3<i32>,
    // Level in bits 0-7, planet above.
    tag: u32,
    parent: u32,
    brood: u32,
    slot: u32,
    draw: u32,
    flags: u32,
    op: u32,
    next_brood: u32,
    tile_rev: u32,
    // Interior and seam mesh ids: drawn, and written by the generation in flight.
    shown: vec2<u32>,
    fresh: vec2<u32>,
    // Bit p: a finer leaf asked it to split during a plan of parity p.
    need: atomic<u32>,
    gen: u32,
    prio: f32,
    // The revision the tile in flight is generated at; `tile_rev` once committed.
    next_rev: u32,
    answer: array<u32, ANSWER_WORDS>,
}

struct Draw {
    node: u32,
    // The seam's sides as last counted.
    near: array<u32, 26>,
    _pad: u32,
}

struct Planet {
    radius: f32,
    extent: f32,
    relief: f32,
    depth: f32,
    voxel: f32,
    lod: f32,
    reach: f32,
    flags: u32,
    root: u32,
    deep: u32,
    revision: u32,
    pass_index: u32,
    views: u32,
    boxes: u32,
    box_count: u32,
    floor: u32,
    // Rotation · scale, by column: what turns planet space into the world.
    turn_x: vec4<f32>,
    turn_y: vec4<f32>,
    turn_z: vec4<f32>,
    // The core and band tests' f32 slack, in metres.
    margin: f32,
    row_template: u32,
    stamps_first: u32,
    stamps_count: u32,
}

// Per planet and level.
struct Level {
    // The world origin in this level's blocks, in planet space: cell and metres past it.
    origin_cell: vec3<i32>,
    side: f32,
    origin_frac: vec3<f32>,
    voxel: f32,
    // (radius / voxel)²: integer part high and low words, then the fraction.
    k_hi: u32,
    k_lo: u32,
    k_frac: f32,
    _pad: u32,
}

// Per planet, view and level: the snapped viewer's block and metres past its corner.
struct ViewCell {
    cell: vec3<i32>,
    _pad0: u32,
    frac: vec3<f32>,
    _pad1: u32,
}

// Per planet and view.
struct Eye {
    // The planet's centre from the viewer, in planet space.
    centre: vec3<f32>,
    // Distance to the ground's horizon past the core; negative when none hides anything.
    horizon: f32,
    axis: vec3<f32>,
    cos: f32,
    sin: f32,
    // Radius of the ball neither a cave nor a stamp opens.
    core: f32,
    _pad0: u32,
    _pad1: u32,
}

// A stamp's box, or an edit's, in planet space; only an edit names its planet.
struct Box {
    lo: vec3<f32>,
    planet: u32,
    hi: vec3<f32>,
    _pad: u32,
}

struct Frame {
    nodes: u32,
    draws: u32,
    slots: u32,
    meshes: u32,
    rows: u32,
    mpm: u32,
    planets: u32,
    passes: u32,
    max_root: u32,
    gen_tiles: u32,
    tiles_frame: u32,
    counts_frame: u32,
    writes_frame: u32,
    target_tiles: u32,
    flags: u32,
    jobs: u32,
    // The region's payload arrays: vertices, meshlet vertices, triangle bytes, meshlets.
    sizes: vec4<u32>,
    // Where each list starts in `lists`, and each stack in `stacks`.
    list_a: u32,
    list_b: u32,
    list_g: u32,
    list_s: u32,
    // Stack entries are atomics, as list links: a plain load can read a CU's stale copy (#2114).
    stack_brood: u32,
    stack_slot: u32,
    stack_draw: u32,
    slot_gen: u32,
    edits: u32,
    moved: u32,
    frame: u32,
    // Entries `units` holds, and how many a frame paints.
    units: u32,
    units_frame: u32,
    // The first level whose faces get a tile.
    detail: u32,
}

// Per planet, what the GPU keeps of it: its roots, and the tree it is letting go of.
struct Held {
    roots: u32,
    level: u32,
    old_roots: u32,
    old_level: u32,
}

struct Control {
    phase: u32,
    // The plan in flight, or the last one; a node's op is current while its `gen` equals it.
    plan: u32,
    level: u32,
    flip: u32,
    in_count: u32,
    out_count: atomic<u32>,
    listed: atomic<u32>,
    seams: atomic<u32>,
    room: u32,
    reserved: atomic<u32>,
    tiles: atomic<u32>,
    jobs: atomic<u32>,
    spills: atomic<u32>,
    tau: f32,
    // The next plan's slot tier: splits below it wait, splits under half of it collapse (#2114).
    sigma: f32,
    worst: atomic<u32>,
    stalled: u32,
    aborted: u32,
    gen_count: array<atomic<u32>, MAX_PASSES>,
    gen_done: array<u32, MAX_PASSES>,
    gen_now: array<u32, MAX_PASSES>,
    count_done: u32,
    count_now: u32,
    write_done: u32,
    write_now: u32,
    brood_top: atomic<u32>,
    brood_bump: atomic<u32>,
    slot_top: atomic<u32>,
    slot_bump: atomic<u32>,
    draw_top: atomic<u32>,
    draw_bump: atomic<u32>,
    hist: array<atomic<u32>, HIST_BINS>,
    // Slots each split costs past its parent's, by priority; `roots` the present roots' own.
    slot_hist: array<atomic<u32>, HIST_BINS>,
    roots: atomic<u32>,
    // Totals since the start, for the stats.
    meshed: atomic<u32>,
    dropped: atomic<u32>,
    // Refusals by reason, indexed by the `R_*` constants in plan.wgsl (#2114).
    refused: array<atomic<u32>, 5>,
    largest: atomic<u32>,
    resident: atomic<u32>,
    moved: atomic<u32>,
    moved_over: u32,
    commits: u32,
    // Slots the planets under their floor may still take, as the plan began.
    deficit: u32,
    held: atomic<u32>,
    // Units of tiles the generation asked for, and those painted.
    units: atomic<u32>,
    unit_done: u32,
    // The first level with tiles, as the plan began.
    detail: u32,
}

// Size classes a payload array's free ranges are kept in: 1..16 exactly, then four a doubling.
const CLASSES: u32 = 128u;

// Per payload array (vertices, meshlet vertices, triangle words, meshlets): a free list per class,
// and the bump past every range ever handed out.
struct Heap {
    heads: array<atomic<u32>, 512>,
    bump: array<atomic<u32>, 4>,
    // The bump past every mesh id handed out.
    id_bump: atomic<u32>,
    // How many free pages, slots and mesh ids `free_pages`, `free_slots` and `free_ids` stack.
    tops: array<atomic<u32>, 3>,
    // Elements per payload array held by meshes, rounded to pages, slots and classes: what the
    // pool's budget is read from.
    live: array<atomic<u32>, 4>,
    // What splits left over, (array, first, elements) each, pushed by the next push-only pass.
    spill: array<u32, 768>,
    // Frees of a mesh already freed: each one would alias two meshes (#2114).
    doubles: atomic<u32>,
}

const SPILLS: u32 = 256u;

// Mirrors `Near` in nets.wgsl and seam.rs: no vec3, so the jobs pack as on the CPU.
struct Near {
    cell: array<i32, 3>,
    sides: array<u32, 26>,
}

// Mirrors `CountJob` in count.wgsl and mesh.rs.
struct CountJob {
    slot: u32,
    near: Near,
    part: u32,
    _pad: u32,
}

struct JobMeta {
    node: u32,
    part: u32,
    // Its tiled faces plus one, set by the write pass; 0 when its count did not hold.
    ok: u32,
    mesh: u32,
}

// Mirrors `WriteJob` in write.wgsl and mesh.rs.
struct WriteJob {
    slot: u32,
    voxel: f32,
    first_meshlet: u32,
    vertices: u32,
    meshlets: u32,
    meshlet_vertices: u32,
    bytes: u32,
    near: Near,
    cuts: array<u32, 16>,
    part: u32,
    // Whether each face gets a tile.
    detail: u32,
    pages: array<u32, PAGES>,
}

// Mirrors `Job` in generate.wgsl and generate.rs.
struct GenJob {
    index: vec3<i32>,
    voxel: f32,
    radius: f32,
    slot: u32,
    planet: u32,
    plane: u32,
    square: vec2<u32>,
    square_rest: f32,
    unit: f32,
    fine: f32,
    first: u32,
    count: u32,
    level: u32,
}

// Nanite's answer to a heap that fragments (#2114): fixed units, so any free one fits any request.
// A block's vertices take pages of `PAGE`, found through its page table; each meshlet takes one
// slot of `MV_SLOT` meshlet vertices and `TRI_WORDS` triangle words, kept in its descriptor's
// first word. Mirror `PAGE`, `PAGES`, `MV_SLOT` and `TRI_WORDS` in write.wgsl; `PAGES` in mesh.rs.
const PAGE: u32 = 64u;
const PAGES: u32 = 64u;
const MV_SLOT: u32 = 256u;
const TRI_WORDS: u32 = 93u;

// What a mesh id holds: `held` its pages, slots, owner (`owner_of`) and first meshlet (NONE when
// not taken); `sizes` what it counted (vertices, meshlet vertices, triangle words, meshlets).
struct Mesh {
    held: vec4<u32>,
    sizes: vec4<u32>,
    pages: array<u32, PAGES>,
}

fn level_of(tag: u32) -> u32 {
    return tag & 0xffu;
}

// Slots a planet keeps before the others compete: only one in view drawn as more than its roots.
// Mirrors `Limits::floor`.
fn planet_floor(planet: Planet) -> u32 {
    let drawn = (planet.flags & (P_ALIVE | P_SMALL)) == P_ALIVE && planet.views > 0u;
    return select(0u, planet.floor, drawn);
}

fn planet_of(tag: u32) -> u32 {
    return tag >> 8u;
}

fn octant(i: u32) -> vec3<i32> {
    return vec3<i32>(i32(i & 1u), i32((i >> 1u) & 1u), i32((i >> 2u) & 1u));
}

// Which child of its parent a cell is.
fn octant_of(cell: vec3<i32>) -> u32 {
    let o = vec3<u32>(cell & vec3<i32>(1));
    return o.x | (o.y << 1u) | (o.z << 2u);
}

// Direction `d` in 0..26: x fastest, the centre left out. Mirrors `seam::direction`.
fn direction(d: u32) -> vec3<i32> {
    let e = i32(d) + select(0, 1, d >= 13u);
    return vec3<i32>(e % 3, (e / 3) % 3, e / 9) - vec3<i32>(1);
}

// The cell holding `cell` (at `level`) `up` levels coarser.
fn coarser(cell: vec3<i32>, up: u32) -> vec3<i32> {
    return cell >> vec3<u32>(up);
}

// Workgroups for `n` items of `size`, as indirect args no axis of which passes 65535.
fn spread(n: u32, size: u32) -> vec3<u32> {
    let groups = (n + size - 1u) / size;
    if (groups == 0u) {
        return vec3<u32>(0u, 1u, 1u);
    }
    let x = min(groups, 65535u);
    return vec3<u32>(x, (groups + x - 1u) / x, 1u);
}

// The flat index of a workgroup dispatched with `spread`.
fn flat(wid: vec3<u32>, groups: vec3<u32>) -> u32 {
    return wid.x + wid.y * groups.x;
}

// Order-keeping bits of a non-negative float, for atomicMax.
fn ordered(x: f32) -> u32 {
    return bitcast<u32>(max(x, 0.0));
}

fn hist_bin(priority: f32) -> u32 {
    if (!(priority > 0.0)) {
        return 0u;
    }
    let b = i32(floor(log2(priority) * 2.0)) + 32;
    return u32(clamp(b, 0, i32(HIST_BINS) - 1));
}

// The lowest priority in bin `b`; the first also holds all under it, or work out of view would
// wait for the camera to turn (#2119).
fn bin_floor(b: u32) -> f32 {
    return select(exp2((f32(b) - 32.0) * 0.5), 0.0, b == 0u);
}

// On a mesh's `first_meshlet`: its meshlets live in the terrain's own buffers, not the shared
// pool's (#2078). Mirrors `TERRAIN_MESHLET` in kooch_render's meshlet_terrain.wgsl.
const TERRAIN_MESHLET: u32 = 0x80000000u;

// Mirrors `MeshDescriptor` in kooch_render.
struct Descriptor {
    first_meshlet: u32,
    meshlet_count: u32,
    vertex_offset: u32,
    meshlet_vertex_offset: u32,
    meshlet_triangle_offset: u32,
    group_base: u32,
    group_count: u32,
    _pad0: u32,
}

// Mirrors `bounds_of` in draw.rs: the tile, grown by the coarsest leaf its seam reads.
fn sphere(voxel: f32, near: Near) -> vec4<f32> {
    var up = 0u;
    for (var d = 0u; d < 26u; d++) {
        up = max(up, (near.sides[d] >> SLOT_BITS) & 0x3fu);
    }
    let half = BLOCK_SAMPLES * 0.5;
    return vec4<f32>(vec3<f32>(half * voxel), (half + exp2(f32(up))) * voxel * sqrt(3.0));
}

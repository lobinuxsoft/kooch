// After the last count (#2076): each job's node learns what its count answers, then its mesh takes
// an id, its descriptors, vertex pages and meshlet slots, all or none, and its write job is laid
// out. A job that gets no room keeps zero sizes, so the write skips it and the commit drops it.
// Appended to common.wgsl, int64.wgsl, block.wgsl and heap.wgsl.

@group(0) @binding(0) var<uniform> frame: Frame;
@group(0) @binding(1) var<storage, read_write> control: Control;
@group(0) @binding(3) var<storage, read_write> nodes: array<Node>;
@group(0) @binding(7) var<storage, read> planets: array<Planet>;
@group(0) @binding(8) var<storage, read> levels: array<Level>;
@group(0) @binding(12) var<storage, read> count_jobs: array<CountJob>;
@group(0) @binding(13) var<storage, read> counts: array<u32>;
@group(0) @binding(14) var<storage, read_write> job_meta: array<JobMeta>;
@group(0) @binding(15) var<storage, read_write> write_jobs: array<WriteJob>;
@group(0) @binding(17) var<storage, read_write> meshes: array<Mesh>;
@group(0) @binding(18) var<storage, read_write> descriptors: array<Descriptor>;
@group(0) @binding(19) var<storage, read_write> bounds: array<vec4<f32>>;
// Each job's block, its slot the generator that paints it, and the tiles' work (#2067).
@group(0) @binding(36) var<storage, read_write> paint_jobs: array<GenJob>;
@group(0) @binding(37) var<storage, read_write> tile_units: array<u32>;

const INTERIOR: u32 = 0u;
// A count's words: sizes, then each region's cuts, then what may hold surface.
const CUTS_AT: u32 = 4u;
const SURFACE_AT: u32 = 20u;

// Only an interior count answers: it reads the block's own samples. Mirrors `known::learn`.
fn learn(j: u32, x: u32) {
    if (job_meta[j].part != INTERIOR) {
        return;
    }
    let base = j * COUNT_WORDS + SURFACE_AT;
    for (var w = 0u; w < SURFACE_WORDS; w++) {
        nodes[x].answer[w] = counts[base + w];
    }
    nodes[x].answer[SURFACE_WORDS] = nodes[x].next_rev;
    if ((nodes[x].op & S_PROBE) != 0u && (counts[base] & 0x100u) == 0u) {
        nodes[x].op |= S_EMPTY;
    }
}

fn pop_id() -> u32 {
    let n = take_ticket(STACK_IDS);
    if (n != NONE) {
        return free_ids[n];
    }
    let id = atomicAdd(&heap.id_bump, 1u);
    if (id >= frame.meshes) {
        atomicSub(&heap.id_bump, 1u);
        return NONE;
    }
    return id;
}

// Points a texel of a tile takes, as a power of two: a texel is a third of a voxel, and past the
// second level it is wider than the ground's own detail.
fn point_shift(level: u32) -> u32 {
    return min(max(level, 2u) - 2u, 2u);
}

// Queues the work of tiling `faces`, all or none. A unit is the job, then the page, the points'
// power and the part of the page it covers, as `tile_main` in paint.wgsl reads them.
fn queue_tiles(j: u32, level: u32, faces: u32) -> bool {
    let shift = point_shift(level);
    let n = ((faces + PAGE - 1u) / PAGE) << shift;
    let at = atomicAdd(&control.units, n);
    let whole = at + n <= frame.units;
    for (var i = 0u; i < n && at + i < frame.units; i++) {
        let part = i & ((1u << shift) - 1u);
        let unit = j | ((i >> shift) << 16u) | (shift << 22u) | (part << 25u);
        tile_units[at + i] = select(NONE, unit, whole);
    }
    return whole;
}

// Whether `x`'s faces get tiles; a seam made again alone goes by what its block has.
fn wants_tiles(x: u32) -> bool {
    if ((nodes[x].op & (S_ENTER | S_REGEN)) == 0u) {
        return (nodes[x].flags & TILED) != 0u;
    }
    return level_of(nodes[x].tag) >= control.detail && (nodes[x].op & S_PLAIN) == 0u;
}

@compute @workgroup_size(64)
fn alloc_main(
    @builtin(workgroup_id) wid: vec3<u32>,
    @builtin(num_workgroups) groups: vec3<u32>,
    @builtin(local_invocation_index) lid: u32,
) {
    let j = flat(wid, groups) * 64u + lid;
    if (j >= min(atomicLoad(&control.jobs), frame.jobs)) {
        return;
    }
    let x = job_meta[j].node;
    learn(j, x);
    let base = j * COUNT_WORDS;
    // Counted as vertices, meshlets, meshlet vertices, triangle bytes; kept by payload array.
    let n = vec4<u32>(counts[base], counts[base + 2u], (counts[base + 3u] + 3u) / 4u, counts[base + 1u]);
    atomicMax(&control.largest, n.w);
    let tag = nodes[x].tag;
    var job: WriteJob;
    job.slot = count_jobs[j].slot;
    job.voxel = levels[planet_of(tag) * LEVELS + level_of(tag)].voxel;
    job.near = count_jobs[j].near;
    job.part = count_jobs[j].part;
    for (var k = 0u; k < 16u; k++) {
        job.cuts[k] = counts[base + CUTS_AT + k];
    }
    job_meta[j].mesh = NONE;
    if (n.w == 0u || (nodes[x].op & S_EMPTY) != 0u) {
        job_meta[j].mesh = EMPTY_MESH;
        write_jobs[j] = job;
        return;
    }
    // Too big for the cull's arena until the CPU raises it, or for a page table.
    let pages = (n.x + PAGE - 1u) / PAGE;
    if (n.w > frame.mpm || pages > PAGES) {
        write_jobs[j] = job;
        return;
    }
    let m = pop_id();
    if (m == NONE) {
        write_jobs[j] = job;
        return;
    }
    job_meta[j].mesh = m;
    var held = Mesh(vec4<u32>(0u, 0u, owner_of(x, job.part), take_range(3u, n.w)), n, array<u32, PAGES>());
    var whole = held.held.w != NONE;
    for (var i = 0u; whole && i < pages; i++) {
        let p = take_unit(0u);
        whole = p != NONE;
        if (whole) {
            held.pages[i] = p;
            held.held.x = i + 1u;
        }
    }
    // Each meshlet's slot rides in its descriptor's first word until the write fills the rest.
    for (var t = 0u; whole && t < n.w; t++) {
        let u = take_unit(1u);
        whole = u != NONE;
        if (whole) {
            atomicStore(&pool_meshlets[(held.held.w + t) * MESHLET_WORDS], u * MV_SLOT);
            held.held.y = t + 1u;
        }
    }
    meshes[m] = held;
    if (!whole) {
        write_jobs[j] = job;
        return;
    }
    job.pages = held.pages;
    job.first_meshlet = held.held.w;
    job.vertices = n.x;
    job.meshlet_vertices = n.y;
    job.bytes = counts[base + 3u];
    job.meshlets = n.w;
    // Two triangles a face, three bytes a triangle, padded to a word a meshlet; no more tiles than
    // the pages hold.
    let faces = min(job.bytes / 6u, pages * PAGE);
    if (wants_tiles(x)) {
        if (queue_tiles(j, level_of(tag), faces)) {
            job.detail = 1u;
        } else {
            // It shows its vertices' layers until a later generation has room.
            atomicOr(&nodes[x].need, NEED_RETRY);
        }
    }
    let painter = min(planets[planet_of(tag)].pass_index, MAX_PASSES - 1u);
    paint_jobs[j] = job_of(x, painter);
    write_jobs[j] = job;
    descriptors[m] = Descriptor(held.held.w | TERRAIN_MESHLET, n.w, 0u, 0u, 0u, 0u, 0u, 0u);
    bounds[m] = sphere(job.voxel, job.near);
}

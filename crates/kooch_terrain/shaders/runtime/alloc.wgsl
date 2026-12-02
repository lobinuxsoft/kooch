// After the last count (#2076): each job's node learns what its count answers, then its mesh takes
// an id and its ranges, all or none, and its write job is laid out. A job that gets no room keeps
// zero sizes, so the write skips it and the commit drops it.
// Appended to common.wgsl and heap.wgsl.

@group(0) @binding(0) var<uniform> frame: Frame;
@group(0) @binding(1) var<storage, read_write> control: Control;
@group(0) @binding(3) var<storage, read_write> nodes: array<Node>;
@group(0) @binding(8) var<storage, read> levels: array<Level>;
@group(0) @binding(12) var<storage, read> count_jobs: array<CountJob>;
@group(0) @binding(13) var<storage, read> counts: array<u32>;
@group(0) @binding(14) var<storage, read_write> job_meta: array<JobMeta>;
@group(0) @binding(15) var<storage, read_write> write_jobs: array<WriteJob>;
@group(0) @binding(17) var<storage, read_write> meshes: array<Mesh>;
@group(0) @binding(18) var<storage, read_write> descriptors: array<Descriptor>;
@group(0) @binding(19) var<storage, read_write> bounds: array<vec4<f32>>;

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
    for (var guard = 0u; guard < 64u; guard++) {
        let h = atomicLoad(&heap.ids);
        if (h == NONE) {
            break;
        }
        if (atomicCompareExchangeWeak(&heap.ids, h, meshes[h].first.x).exchanged) {
            return h;
        }
    }
    let id = atomicAdd(&heap.id_bump, 1u);
    if (id >= frame.meshes) {
        atomicSub(&heap.id_bump, 1u);
        return NONE;
    }
    return id;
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
    // Too big for the cull's arena until the CPU raises it.
    if (n.w > frame.mpm) {
        write_jobs[j] = job;
        return;
    }
    let m = pop_id();
    if (m == NONE) {
        write_jobs[j] = job;
        return;
    }
    job_meta[j].mesh = m;
    var first = vec4<u32>(NONE);
    var whole = true;
    for (var a = 0u; a < 4u; a++) {
        if (n[a] > 0u) {
            first[a] = take_range(a, n[a]);
            whole = whole && first[a] != NONE;
        }
    }
    meshes[m] = Mesh(first, n);
    if (!whole) {
        write_jobs[j] = job;
        return;
    }
    let at = select(first, vec4<u32>(0u), first == vec4<u32>(NONE));
    job.first_vertex = at.x;
    job.first_meshlet_vertex = at.y;
    job.first_byte = at.z * 4u;
    job.first_meshlet = at.w;
    job.vertices = n.x;
    job.meshlet_vertices = n.y;
    job.bytes = counts[base + 3u];
    job.meshlets = n.w;
    write_jobs[j] = job;
    descriptors[m] = Descriptor(at.w, n.w, at.x, at.y, at.z * 4u, 0u, 0u, 0u);
    bounds[m] = sphere(job.voxel, job.near);
}

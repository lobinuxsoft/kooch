// Count jobs of a generation (#2076): an entering or regenerated leaf meshes its interior and its
// seam; a marked neighbour meshes its seam again only if what it reads across changed.
// Appended to common.wgsl and tree.wgsl.

@group(0) @binding(0) var<uniform> frame: Frame;
@group(0) @binding(1) var<storage, read_write> control: Control;
@group(0) @binding(3) var<storage, read_write> nodes: array<Node>;
@group(0) @binding(4) var<storage, read> draws: array<Draw>;
@group(0) @binding(5) var<storage, read_write> lists: array<u32>;
@group(0) @binding(6) var<storage, read_write> stacks: array<atomic<u32>>;
@group(0) @binding(7) var<storage, read> planets: array<Planet>;
@group(0) @binding(12) var<storage, read_write> count_jobs: array<CountJob>;
@group(0) @binding(14) var<storage, read_write> job_meta: array<JobMeta>;

const INTERIOR: u32 = 0u;
const SEAM: u32 = 1u;

// Whether `n`'s tile holds its block by the time the counts run.
fn ready(n: u32) -> bool {
    let slot = nodes[n].slot;
    if (slot == NONE || slot > SLOT_MASK) {
        return false;
    }
    if (staged(n) && (nodes[n].op & (S_ENTER | S_REGEN)) != 0u) {
        return true;
    }
    let revision = planets[planet_of(nodes[n].tag)].revision & 0x7fffffffu;
    return (nodes[n].flags & TILELESS) == 0u && (nodes[n].tile_rev & 0x7fffffffu) == revision;
}

// `x`'s neighbours in the staged tree. Mirrors `near` in seam.rs.
fn near_of(x: u32) -> Near {
    let level = node_level(x);
    let c = nodes[x].cell;
    var near: Near;
    near.cell = array<i32, 3>(c.x, c.y, c.z);
    var borrows = false;
    for (var d = 0u; d < 26u; d++) {
        near.sides[d] = OWN;
        let n = find(x, level, c + direction(d));
        if (n == NONE) {
            continue;
        }
        let ln = node_level(n);
        if (ln == level) {
            if (staged_brood(n) != NONE) {
                near.sides[d] = FINER;
            }
            continue;
        }
        if (staged_present(n) && ready(n)) {
            near.sides[d] = nodes[n].slot | ((ln - level) << SLOT_BITS);
            borrows = true;
        }
    }
    if (!borrows) {
        return near;
    }
    for (var d = 0u; d < 26u; d++) {
        let dir = direction(d);
        if (near.sides[d] != OWN || max(dir.x, max(dir.y, dir.z)) != 1) {
            continue;
        }
        let n = find(x, level, c + dir);
        if (n != NONE && node_level(n) == level && staged_present(n) && ready(n)) {
            near.sides[d] = SAME | nodes[n].slot;
        }
    }
    return near;
}

// Whether a side reads a slot this generation fills, or reads differently from the last count.
fn moved(x: u32, near: Near) -> bool {
    let draw = nodes[x].draw;
    for (var d = 0u; d < 26u; d++) {
        let side = near.sides[d];
        if (draw == NONE || side != draws[draw].near[d]) {
            return true;
        }
        if (side != OWN && side != FINER && atomicLoad(&stacks[frame.slot_gen + (side & SLOT_MASK)]) == control.plan) {
            return true;
        }
    }
    return false;
}

fn emit(x: u32, near: Near, part: u32) {
    let j = atomicAdd(&control.jobs, 1u);
    if (j >= frame.jobs) {
        atomicAdd(&control.dropped, 1u);
        return;
    }
    count_jobs[j] = CountJob(nodes[x].slot, near, part, 0u);
    job_meta[j] = JobMeta(x, part, 0u, NONE);
}

@compute @workgroup_size(64)
fn jobs_main(
    @builtin(workgroup_id) wid: vec3<u32>,
    @builtin(num_workgroups) groups: vec3<u32>,
    @builtin(local_invocation_index) lid: u32,
) {
    let i = flat(wid, groups) * 64u + lid;
    let listed = min(atomicLoad(&control.listed), frame.nodes);
    let seams = min(atomicLoad(&control.seams), frame.nodes);
    if (i < listed) {
        let x = lists[frame.list_g + i];
        if ((nodes[x].op & (S_ENTER | S_REGEN)) == 0u) {
            return;
        }
        let near = near_of(x);
        emit(x, near, INTERIOR);
        emit(x, near, SEAM);
        return;
    }
    if (i >= listed + seams) {
        return;
    }
    let x = lists[frame.list_s + i - listed];
    atomicAnd(&nodes[x].need, ~NEED_SEAM);
    if (!ready(x)) {
        return;
    }
    let near = near_of(x);
    if (moved(x, near)) {
        emit(x, near, SEAM);
    }
}

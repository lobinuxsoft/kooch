// Entries of a generation (#2076): each listed node that needs a tile takes its slot and queues
// its generate job in its planet's pass. Slots were reserved by the plan, so a pop only fails if
// the reservation lied; the node then stays out and the plan retries it.
// Appended to common.wgsl and int64.wgsl.

@group(0) @binding(0) var<uniform> frame: Frame;
@group(0) @binding(1) var<storage, read_write> control: Control;
@group(0) @binding(3) var<storage, read_write> nodes: array<Node>;
@group(0) @binding(5) var<storage, read_write> lists: array<u32>;
@group(0) @binding(6) var<storage, read_write> stacks: array<u32>;
@group(0) @binding(7) var<storage, read> planets: array<Planet>;
@group(0) @binding(8) var<storage, read> levels: array<Level>;
@group(0) @binding(16) var<storage, read_write> gen_jobs: array<GenJob>;

// Grid period of the altitude anchors. Mirrors `ANCHOR` in generate.wgsl.
const ANCHOR: i32 = 32;

fn pop_slot() -> u32 {
    for (var guard = 0u; guard < 64u; guard++) {
        let top = atomicLoad(&control.slot_top);
        if (top == 0u) {
            break;
        }
        let r = atomicCompareExchangeWeak(&control.slot_top, top, top - 1u);
        if (r.exchanged) {
            return stacks[frame.stack_slot + top - 1u];
        }
    }
    let s = atomicAdd(&control.slot_bump, 1u);
    if (s >= frame.slots) {
        atomicSub(&control.slot_bump, 1u);
        return NONE;
    }
    return s;
}

// Mirrors `Job::new` in generate.rs, with the excess exact in integers.
fn job_of(x: u32, slot: u32) -> GenJob {
    let tag = nodes[x].tag;
    let p = planet_of(tag);
    let level = level_of(tag);
    let planet = planets[p];
    let row = levels[p * LEVELS + level];
    let index = nodes[x].cell * i32(BLOCK_SAMPLES) - vec3<i32>(1);
    let base = index & vec3<i32>(-ANCHOR);
    var excess: array<f32, 8>;
    for (var k = 0u; k < 8u; k++) {
        excess[k] = excess_at(base + octant(k) * ANCHOR, row.k_hi, row.k_lo, row.k_frac, row.voxel);
    }
    var job: GenJob;
    job.index = index;
    job.voxel = row.voxel;
    job.radius = planet.radius;
    job.slot = slot;
    job.planet = p;
    job.plane = select(0u, 1u, (planet.flags & P_PLANE) != 0u);
    job.excess = excess;
    job.fine = planet.voxel;
    job.first = planet.stamps_first;
    job.count = planet.stamps_count;
    job.level = level;
    return job;
}

@compute @workgroup_size(64)
fn enter_main(
    @builtin(workgroup_id) wid: vec3<u32>,
    @builtin(num_workgroups) groups: vec3<u32>,
    @builtin(local_invocation_index) lid: u32,
) {
    let i = flat(wid, groups) * 64u + lid;
    if (i >= min(atomicLoad(&control.listed), frame.nodes)) {
        return;
    }
    let x = lists[frame.list_g + i];
    let op = nodes[x].op;
    if ((op & (S_ENTER | S_REGEN)) == 0u) {
        return;
    }
    var slot = nodes[x].slot;
    if ((op & S_SLOT) != 0u) {
        slot = pop_slot();
        if (slot == NONE) {
            nodes[x].op = op & ~(S_ENTER | S_REGEN | S_SLOT | S_PROBE);
            control.stalled = 1u;
            return;
        }
        nodes[x].slot = slot;
    }
    let p = planet_of(nodes[x].tag);
    nodes[x].next_rev = planets[p].revision & 0x7fffffffu;
    stacks[frame.slot_gen + slot] = control.plan;
    let k = min(planets[p].pass_index, MAX_PASSES - 1u);
    let j = atomicAdd(&control.gen_count[k], 1u);
    if (j < frame.gen_tiles) {
        gen_jobs[k * frame.gen_tiles + j] = job_of(x, slot);
    }
}

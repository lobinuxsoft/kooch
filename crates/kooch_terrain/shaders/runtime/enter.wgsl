// Entries of a generation (#2076): each listed node that needs a tile takes its slot and queues
// its generate job in its planet's pass. Slots were reserved by the plan, so a pop only fails if
// the reservation lied; the node then stays out and the plan retries it.
// Appended to common.wgsl, int64.wgsl and block.wgsl.

@group(0) @binding(0) var<uniform> frame: Frame;
@group(0) @binding(1) var<storage, read_write> control: Control;
@group(0) @binding(3) var<storage, read_write> nodes: array<Node>;
@group(0) @binding(5) var<storage, read_write> lists: array<u32>;
@group(0) @binding(6) var<storage, read_write> stacks: array<atomic<u32>>;
@group(0) @binding(7) var<storage, read> planets: array<Planet>;
@group(0) @binding(8) var<storage, read> levels: array<Level>;
@group(0) @binding(16) var<storage, read_write> gen_jobs: array<GenJob>;

fn pop_slot() -> u32 {
    let top = atomicSub(&control.slot_top, 1u);
    if (top - 1u < STACK_LIMIT) {
        return atomicLoad(&stacks[frame.stack_slot + top - 1u]);
    }
    atomicAdd(&control.slot_top, 1u);
    let s = atomicAdd(&control.slot_bump, 1u);
    if (s >= frame.slots) {
        atomicSub(&control.slot_bump, 1u);
        return NONE;
    }
    return s;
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
    atomicStore(&stacks[frame.slot_gen + slot], control.plan);
    let k = min(planets[p].pass_index, MAX_PASSES - 1u);
    let j = atomicAdd(&control.gen_count[k], 1u);
    if (j < frame.gen_tiles) {
        gen_jobs[k * frame.gen_tiles + j] = job_of(x, slot);
    }
}

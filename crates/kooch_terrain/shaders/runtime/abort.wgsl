// An abort (#2076): the generation in flight is undone before it lands. What it took goes back;
// a committed leaf whose slot it gave away keeps its mesh and is generated again.
// Appended to common.wgsl and heap.wgsl.

@group(0) @binding(0) var<uniform> frame: Frame;
@group(0) @binding(1) var<storage, read_write> control: Control;
@group(0) @binding(3) var<storage, read_write> nodes: array<Node>;
@group(0) @binding(5) var<storage, read> lists: array<u32>;
@group(0) @binding(6) var<storage, read_write> stacks: array<u32>;
@group(0) @binding(14) var<storage, read> job_meta: array<JobMeta>;
@group(0) @binding(17) var<storage, read_write> meshes: array<Mesh>;

@compute @workgroup_size(64)
fn abort_main(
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
    if ((op & S_SPLIT) != 0u && nodes[x].next_brood != NONE) {
        stacks[frame.stack_brood + atomicAdd(&control.brood_top, 1u)] = nodes[x].next_brood;
        nodes[x].next_brood = NONE;
    }
    // A slot past a trim's limit is dropped instead: the atlas is about to lose it.
    if ((op & S_SLOT) != 0u && nodes[x].slot != NONE && nodes[x].slot < frame.slot_limit) {
        stacks[frame.stack_slot + atomicAdd(&control.slot_top, 1u)] = nodes[x].slot;
    }
    if ((op & S_SLOT) != 0u) {
        nodes[x].slot = NONE;
    }
    if ((op & S_FREE_SLOT) != 0u) {
        nodes[x].slot = NONE;
        nodes[x].flags |= TILELESS;
    }
    nodes[x].fresh = vec2<u32>(NONE);
    atomicAnd(&nodes[x].need, ~NEED_RETRY);
    // Staged ops of an aborted plan must not read as current.
    nodes[x].gen = 0u;
}

@compute @workgroup_size(64)
fn abort_jobs_main(
    @builtin(workgroup_id) wid: vec3<u32>,
    @builtin(num_workgroups) groups: vec3<u32>,
    @builtin(local_invocation_index) lid: u32,
) {
    let i = flat(wid, groups) * 64u + lid;
    if (i < spill_count()) {
        drain_spill(i);
    }
    if (i < min(atomicLoad(&control.jobs), frame.jobs)) {
        free_mesh(job_meta[i].mesh);
    }
}

// Giving memory back (#2078), between generations so no job holds what it took. Once per trim,
// the slot stack and every free list keep what lies under the limits and the bumps stop at them;
// on every trimming frame the sweep gives up the slots past the limit and asks again for the
// meshes past it, counting what is left.
// Appended to common.wgsl and heap.wgsl.

@group(0) @binding(0) var<uniform> frame: Frame;
@group(0) @binding(1) var<storage, read_write> control: Control;
@group(0) @binding(3) var<storage, read_write> nodes: array<Node>;
@group(0) @binding(6) var<storage, read_write> stacks: array<u32>;
@group(0) @binding(17) var<storage, read_write> meshes: array<Mesh>;

fn trimming() -> bool {
    return (frame.flags & F_TRIM) != 0u && control.phase == IDLE;
}

@compute @workgroup_size(1)
fn trim_main() {
    control.trim_heap = 0u;
    if (!trimming()) {
        return;
    }
    atomicStore(&control.above, 0u);
    if (control.trimmed == frame.trim_id) {
        return;
    }
    let top = min(atomicLoad(&control.slot_top), frame.stack_draw - frame.stack_slot);
    var kept = 0u;
    for (var i = 0u; i < top; i++) {
        let slot = stacks[frame.stack_slot + i];
        if (slot < frame.slot_limit) {
            stacks[frame.stack_slot + kept] = slot;
            kept++;
        }
    }
    atomicStore(&control.slot_top, kept);
    atomicStore(&control.slot_bump, min(atomicLoad(&control.slot_bump), frame.slot_limit));
    control.trim_heap = 1u;
    control.trimmed = frame.trim_id;
}

// Whether range `r` of class `c` lies whole under array `a`'s limit.
fn under(a: u32, r: u32, c: u32) -> bool {
    let cap = capacity(a);
    return r <= cap && cap - r >= class_size(c);
}

// One thread per free list; the first four also stop their array's bump at its limit.
@compute @workgroup_size(64)
fn trim_heap_main(
    @builtin(workgroup_id) wid: vec3<u32>,
    @builtin(num_workgroups) groups: vec3<u32>,
    @builtin(local_invocation_index) lid: u32,
) {
    let i = flat(wid, groups) * 64u + lid;
    if (i >= 4u * CLASSES || control.trim_heap == 0u) {
        return;
    }
    if (i < 4u) {
        atomicStore(&heap.bump[i], min(atomicLoad(&heap.bump[i]), capacity(i)));
    }
    let a = i / CLASSES;
    let c = i % CLASSES;
    var r = atomicLoad(&heap.heads[i]);
    var last = NONE;
    // A list is never longer than its array: the bound only stops a corrupt cycle.
    for (var guard = 0u; guard < capacity(a) && r != NONE; guard++) {
        let next = link_of(a, r);
        if (under(a, r, c)) {
            if (last == NONE) {
                atomicStore(&heap.heads[i], r);
            } else {
                set_link(a, last, r);
            }
            last = r;
        }
        r = next;
    }
    if (last == NONE) {
        atomicStore(&heap.heads[i], NONE);
    } else {
        set_link(a, last, NONE);
    }
}

fn past(m: u32) -> bool {
    if (!holds_mesh(m)) {
        return false;
    }
    let mesh = meshes[m];
    for (var a = 0u; a < 4u; a++) {
        if (mesh.sizes[a] > 0u && mesh.first[a] != NONE && !under(a, mesh.first[a], class_of(mesh.sizes[a]))) {
            return true;
        }
    }
    return false;
}

// A leaf whose tile lies past the limit keeps its mesh and is generated again under it; one whose
// mesh does is meshed again, and counted until it is not.
@compute @workgroup_size(64)
fn sweep_main(
    @builtin(workgroup_id) wid: vec3<u32>,
    @builtin(num_workgroups) groups: vec3<u32>,
    @builtin(local_invocation_index) lid: u32,
) {
    let x = flat(wid, groups) * 64u + lid;
    if (x >= frame.nodes || !trimming()) {
        return;
    }
    let slot = nodes[x].slot;
    if (slot != NONE && slot >= frame.slot_limit) {
        nodes[x].slot = NONE;
        if ((nodes[x].flags & PRESENT) != 0u) {
            nodes[x].flags |= TILELESS;
        }
    }
    if (past(nodes[x].shown.x) || past(nodes[x].shown.y)) {
        nodes[x].flags |= STALE_TILE;
        atomicAdd(&control.above, 1u);
    }
}

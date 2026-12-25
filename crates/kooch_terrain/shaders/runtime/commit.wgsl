// The commit (#2076): a generation lands whole, in three passes so no dispatch both pushes and pops
// a free list. C1 frees what leaves, C2 enters and rewrites rows, C3 records what each seam read.
// Before them, the hold pass keeps a split or collapse whose new leaves did not all get a mesh.
// Appended to common.wgsl, heap.wgsl, rows.wgsl and placement.wgsl.

@group(0) @binding(0) var<uniform> frame: Frame;
@group(0) @binding(1) var<storage, read_write> control: Control;
@group(0) @binding(3) var<storage, read_write> nodes: array<Node>;
@group(0) @binding(4) var<storage, read_write> draws: array<Draw>;
@group(0) @binding(5) var<storage, read> lists: array<u32>;
@group(0) @binding(6) var<storage, read_write> stacks: array<atomic<u32>>;
@group(0) @binding(7) var<storage, read> planets: array<Planet>;
@group(0) @binding(8) var<storage, read> levels: array<Level>;
@group(0) @binding(12) var<storage, read> count_jobs: array<CountJob>;
@group(0) @binding(14) var<storage, read> job_meta: array<JobMeta>;
@group(0) @binding(17) var<storage, read_write> meshes: array<Mesh>;
@group(0) @binding(19) var<storage, read> bounds: array<vec4<f32>>;
@group(0) @binding(20) var<storage, read_write> instances: array<Instance>;
@group(0) @binding(21) var<storage, read_write> previous: array<mat4x4<f32>>;
@group(0) @binding(22) var<storage, read> templates: array<Instance>;
@group(0) @binding(23) var<storage, read_write> moved: array<vec4<f32>>;

const SEAM: u32 = 1u;

fn listed() -> u32 {
    return min(atomicLoad(&control.listed), frame.nodes);
}

fn job_total() -> u32 {
    return min(atomicLoad(&control.jobs), frame.jobs);
}

// No id or no room for its mesh, or a write that did not fit.
fn failed(j: u32) -> bool {
    let m = job_meta[j].mesh;
    return m == NONE || (holds_mesh(m) && job_meta[j].ok == 0u);
}

// The node whose staged split or collapse brings `x` in: past the fresh nodes, to the drawn leaf.
fn change_root(x: u32) -> u32 {
    var r = x;
    for (var guard = 0u; guard < 64u; guard++) {
        let up = nodes[r].parent;
        if ((nodes[r].op & S_NEW) == 0u || up == NONE) {
            break;
        }
        r = up;
    }
    return select(NONE, r, (nodes[r].op & (S_SPLIT | S_COLLAPSE)) != 0u);
}

fn hold(x: u32) {
    let r = change_root(x);
    if (r != NONE && (atomicOr(&nodes[r].need, NEED_HOLD) & NEED_HOLD) == 0u) {
        atomicAdd(&control.held, 1u);
    }
}

// Under a held split or collapse. Read in C1 only: C2 clears the roots' marks.
fn held(x: u32) -> bool {
    var r = x;
    for (var guard = 0u; guard < 64u; guard++) {
        if ((atomicLoad(&nodes[r].need) & NEED_HOLD) != 0u) {
            return true;
        }
        let up = nodes[r].parent;
        if ((nodes[r].op & (S_NEW | S_RETIRE)) == 0u || up == NONE) {
            return false;
        }
        r = up;
    }
    return false;
}

// What the held change took goes back, as in an abort; what was drawn stays drawn.
fn keep(x: u32) {
    atomicOr(&nodes[x].need, NEED_HELD);
    let op = nodes[x].op;
    if ((op & S_SPLIT) != 0u && nodes[x].next_brood != NONE) {
        atomicStore(&stacks[frame.stack_brood + atomicAdd(&control.brood_top, 1u)], nodes[x].next_brood);
        nodes[x].next_brood = NONE;
    }
    if ((op & S_SLOT) != 0u && nodes[x].slot != NONE) {
        atomicStore(&stacks[frame.stack_slot + atomicAdd(&control.slot_top, 1u)], nodes[x].slot);
        nodes[x].slot = NONE;
    }
    // Its tile went back during the plan and may be written over: the mesh stays, the tile does not.
    if ((op & S_FREE_SLOT) != 0u) {
        nodes[x].slot = NONE;
        nodes[x].flags |= TILELESS;
    }
}

// A fresh leaf that will not land drawn: a job failed, or the enter pass found it no slot.
@compute @workgroup_size(64)
fn hold_main(
    @builtin(workgroup_id) wid: vec3<u32>,
    @builtin(num_workgroups) groups: vec3<u32>,
    @builtin(local_invocation_index) lid: u32,
) {
    let i = flat(wid, groups) * 64u + lid;
    if (i < listed()) {
        let x = lists[frame.list_g + i];
        let op = nodes[x].op;
        let entering = (op & S_PRESENT) != 0u && (op & (S_NEW | S_COLLAPSE)) != 0u;
        if (entering && (op & (S_ENTER | S_SPLIT | S_EMPTY)) == 0u) {
            hold(x);
        }
    }
    if (i < job_total() && failed(i)) {
        hold(job_meta[i].node);
    }
}

// Whether `op` leaves its node a drawn leaf.
fn stays(op: u32) -> bool {
    return (op & S_PRESENT) != 0u && (op & (S_SPLIT | S_RETIRE | S_EMPTY | S_COLLAPSE)) == 0u;
}

fn free_node(x: u32) {
    let op = nodes[x].op;
    let d = nodes[x].draw;
    // A leaf that entered with no draw row still holds its meshes.
    if (!stays(op)) {
        free_mesh(nodes[x].shown.x, owner_of(x, 0u));
        free_mesh(nodes[x].shown.y, owner_of(x, SEAM));
        nodes[x].shown = vec2<u32>(NONE);
    }
    if (d != NONE && !stays(op)) {
        hide_row(2u * d);
        hide_row(2u * d + 1u);
        nodes[x].draw = NONE;
        atomicStore(&stacks[frame.stack_draw + atomicAdd(&control.draw_top, 1u)], d);
    }
    let brood = nodes[x].brood;
    if ((op & (S_COLLAPSE | S_RETIRE)) != 0u && brood != NONE) {
        atomicStore(&stacks[frame.stack_brood + atomicAdd(&control.brood_top, 1u)], brood);
    }
    if ((op & S_EMPTY) != 0u && nodes[x].slot != NONE) {
        atomicStore(&stacks[frame.stack_slot + atomicAdd(&control.slot_top, 1u)], nodes[x].slot);
        nodes[x].slot = NONE;
    }
}

// Whether the commit takes a job's mesh: `enter` for a listed node, `commit_seam` otherwise.
fn lands(op: u32, part: u32) -> bool {
    if ((op & S_LISTED) == 0u) {
        return part == SEAM;
    }
    return (op & (S_ENTER | S_REGEN)) != 0u && (op & (S_EMPTY | S_RETIRE | S_SPLIT)) == 0u;
}

// A failed job keeps what the part showed and asks for the tile again; a done one replaces it.
fn free_job(j: u32) {
    let x = job_meta[j].node;
    let part = job_meta[j].part;
    let m = job_meta[j].mesh;
    let kept = held(x);
    if (failed(j)) {
        free_mesh(m, owner_of(x, part));
        if (!kept) {
            atomicOr(&nodes[x].need, NEED_RETRY);
        }
        atomicAdd(&control.dropped, 1u);
        return;
    }
    if (kept) {
        free_mesh(m, owner_of(x, part));
        return;
    }
    atomicAdd(&control.meshed, 1u);
    let op = nodes[x].op;
    let listed = (op & S_LISTED) != 0u;
    // A mesh the commit never takes is freed, or the node draws a freed id (#2114).
    if (!lands(op, part)) {
        free_mesh(m, owner_of(x, part));
        return;
    }
    // A listed node that does not stay has `free_node` free what it shows, on another thread.
    if (!listed || stays(op)) {
        free_mesh(nodes[x].shown[part], owner_of(x, part));
    }
    nodes[x].fresh[part] = m;
}

@compute @workgroup_size(64)
fn free_main(
    @builtin(workgroup_id) wid: vec3<u32>,
    @builtin(num_workgroups) groups: vec3<u32>,
    @builtin(local_invocation_index) lid: u32,
) {
    let i = flat(wid, groups) * 64u + lid;
    if (i < spill_count()) {
        drain_spill(i);
    }
    if (i < listed()) {
        let x = lists[frame.list_g + i];
        if (held(x)) {
            keep(x);
        } else {
            free_node(x);
        }
    }
    if (i < job_total()) {
        free_job(i);
    }
    release_due(i);
}

fn pop_draw() -> u32 {
    let top = atomicSub(&control.draw_top, 1u);
    if (top - 1u < STACK_LIMIT) {
        return atomicLoad(&stacks[frame.stack_draw + top - 1u]);
    }
    atomicAdd(&control.draw_top, 1u);
    let d = atomicAdd(&control.draw_bump, 1u);
    if (d >= frame.draws) {
        atomicSub(&control.draw_bump, 1u);
        return NONE;
    }
    return d;
}

// What the jobs left in `fresh` becomes what it shows; true when one asked for the tile again.
fn take_fresh(x: u32) -> bool {
    let fresh = nodes[x].fresh;
    var shown = nodes[x].shown;
    if (fresh.x != NONE) {
        shown.x = fresh.x;
    }
    if (fresh.y != NONE) {
        shown.y = fresh.y;
    }
    nodes[x].shown = shown;
    nodes[x].fresh = vec2<u32>(NONE);
    return take_retry(x);
}

// An edit that caught the job in flight made what it learned old too: left fresh, an empty answer
// is never probed again and its hole waits for the camera (#2108).
fn take_retry(x: u32) -> bool {
    let retry = (atomicAnd(&nodes[x].need, ~NEED_RETRY) & NEED_RETRY) != 0u;
    if (retry && nodes[x].answer[SURFACE_WORDS] != NONE) {
        nodes[x].answer[SURFACE_WORDS] |= ANSWER_STALE;
    }
    return retry;
}

fn enter(x: u32) {
    let retry = take_fresh(x);
    var flags = (nodes[x].flags | LIVE | PRESENT) & ~(TILELESS | STALE_TILE | TILED);
    if (retry) {
        flags |= STALE_TILE;
    }
    if (level_of(nodes[x].tag) >= control.detail && (nodes[x].op & S_PLAIN) == 0u) {
        flags |= TILED;
    }
    nodes[x].tile_rev = nodes[x].next_rev;
    var d = nodes[x].draw;
    if (d != NONE) {
        moved_row(2u * d);
        moved_row(2u * d + 1u);
    } else {
        d = pop_draw();
        if (d == NONE) {
            // No row to draw with: the tile is kept and the next plan regenerates it.
            nodes[x].flags = flags | STALE_TILE;
            control.stalled = 1u;
            return;
        }
        nodes[x].draw = d;
        draws[d].node = x;
    }
    nodes[x].flags = flags;
    write_row(2u * d, x, nodes[x].shown.x);
    write_row(2u * d + 1u, x, nodes[x].shown.y);
}

fn commit_node(x: u32) {
    let op = nodes[x].op;
    if ((op & S_FREE_SLOT) != 0u) {
        nodes[x].slot = NONE;
    }
    if ((op & S_RETIRE) != 0u) {
        nodes[x].flags = 0u;
        nodes[x].brood = NONE;
        return;
    }
    if ((op & S_SPLIT) != 0u) {
        nodes[x].brood = nodes[x].next_brood;
        nodes[x].next_brood = NONE;
        nodes[x].flags = (nodes[x].flags | LIVE | PRESENT) & ~(TILELESS | STALE_TILE);
        return;
    }
    if ((op & S_COLLAPSE) != 0u) {
        nodes[x].brood = NONE;
    }
    if ((op & (S_ENTER | S_REGEN)) != 0u && (op & S_EMPTY) == 0u) {
        enter(x);
        return;
    }
    _ = take_retry(x);
    nodes[x].flags = (nodes[x].flags | LIVE) & ~(PRESENT | STALE_TILE);
}

// A seam meshed again for a leaf the plan left alone: only its seam row changes.
fn commit_seam(j: u32) {
    let x = job_meta[j].node;
    if ((nodes[x].op & S_LISTED) != 0u || job_meta[j].part != SEAM) {
        return;
    }
    let changed = nodes[x].fresh.y != NONE;
    if (take_fresh(x)) {
        nodes[x].flags |= STALE_TILE;
    }
    let d = nodes[x].draw;
    if (changed && d != NONE) {
        moved_row(2u * d + 1u);
        write_row(2u * d + 1u, x, nodes[x].shown.y);
    }
}

@compute @workgroup_size(64)
fn commit_main(
    @builtin(workgroup_id) wid: vec3<u32>,
    @builtin(num_workgroups) groups: vec3<u32>,
    @builtin(local_invocation_index) lid: u32,
) {
    let i = flat(wid, groups) * 64u + lid;
    if (i < listed()) {
        let x = lists[frame.list_g + i];
        let need = atomicAnd(&nodes[x].need, ~(NEED_HOLD | NEED_HELD));
        if ((need & NEED_HELD) != 0u) {
            // Staged ops of a held change must not read as current.
            nodes[x].gen = 0u;
        } else {
            commit_node(x);
        }
    }
    if (i < job_total()) {
        commit_seam(i);
    }
}

// The sides each seam was meshed with, which the next generation compares against.
@compute @workgroup_size(64)
fn near_main(
    @builtin(workgroup_id) wid: vec3<u32>,
    @builtin(num_workgroups) groups: vec3<u32>,
    @builtin(local_invocation_index) lid: u32,
) {
    let j = flat(wid, groups) * 64u + lid;
    if (j >= job_total() || job_meta[j].part != SEAM) {
        return;
    }
    let d = nodes[job_meta[j].node].draw;
    if (d == NONE || failed(j)) {
        return;
    }
    draws[d].near = count_jobs[j].near.sides;
}

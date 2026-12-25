// The generation's state machine (#2076): one thread a dispatch, between the passes it opens.
// Every step writes its pass's indirect args, zero workgroups while that stage is idle, so the
// CPU records the same list every frame and never reads a count back.
// Appended to common.wgsl and tree.wgsl.

@group(0) @binding(0) var<uniform> frame: Frame;
@group(0) @binding(1) var<storage, read_write> control: Control;
@group(0) @binding(2) var<storage, read_write> args: array<u32>;
@group(0) @binding(3) var<storage, read_write> nodes: array<Node>;
@group(0) @binding(5) var<storage, read_write> lists: array<u32>;
@group(0) @binding(6) var<storage, read_write> stacks: array<atomic<u32>>;
@group(0) @binding(7) var<storage, read> planets: array<Planet>;
@group(0) @binding(24) var<storage, read_write> heap: Heap;
@group(0) @binding(29) var<storage, read_write> held: array<Held>;
@group(0) @binding(31) var<storage, read_write> slices: array<u32>;
// Slots each planet holds as a plan begins; cleared by the CPU every frame.
@group(0) @binding(32) var<storage, read_write> census: array<atomic<u32>>;

fn open(slot: u32, n: u32, size: u32) {
    let g = spread(n, size);
    args[slot * 4u] = g.x;
    args[slot * 4u + 1u] = g.y;
    args[slot * 4u + 2u] = g.z;
}

fn close(slot: u32) {
    open(slot, 0u, 1u);
}

fn set_slice(i: u32, first: u32, count: u32) {
    slices[i * SLICE_STRIDE] = first;
    slices[i * SLICE_STRIDE + 1u] = count;
}

// The chunk for every generator, from slice `i` on.
fn set_slices(i: u32, first: u32, count: u32) {
    for (var k = 0u; k < min(frame.passes, MAX_PASSES); k++) {
        set_slice(i + k, first, count);
        slices[(i + k) * SLICE_STRIDE + 2u] = k;
    }
}

fn listed() -> u32 {
    return min(atomicLoad(&control.listed), frame.nodes);
}

fn job_total() -> u32 {
    return min(atomicLoad(&control.jobs), frame.jobs);
}

fn push_brood(b: u32) {
    let top = atomicAdd(&control.brood_top, 1u);
    atomicStore(&stacks[frame.stack_brood + top], b);
}

fn take_brood() -> u32 {
    let top = atomicLoad(&control.brood_top);
    if (top > 0u) {
        atomicStore(&control.brood_top, top - 1u);
        return atomicLoad(&stacks[frame.stack_brood + top - 1u]);
    }
    let b = atomicLoad(&control.brood_bump);
    if (b >= frame.nodes / 8u) {
        return NONE;
    }
    atomicStore(&control.brood_bump, b + 1u);
    return b;
}

// New roots for a planet without, or whose root level moved; the old ones retire in this plan.
fn seed() {
    for (var p = 0u; p < frame.planets; p++) {
        var h = held[p];
        let planet = planets[p];
        let alive = (planet.flags & (P_ALIVE | P_RELEASE)) == P_ALIVE;
        if (!alive) {
            if (h.roots != NONE) {
                h.old_roots = h.roots;
                h.old_level = h.level;
                h.roots = NONE;
            }
        } else if (h.roots == NONE || h.level != planet.root) {
            let b = take_brood();
            if (b != NONE) {
                h.old_roots = h.roots;
                h.old_level = select(h.level, SEEDED, h.roots == NONE);
                for (var i = 0u; i < 8u; i++) {
                    let tag = planet.root | (p << 8u);
                    blank(b * 8u + i, octant(i) - vec3<i32>(1), tag, NONE, LIVE | ROOT);
                }
                h.roots = b;
                h.level = planet.root;
            }
        }
        held[p] = h;
    }
}

// Undoes the generation in flight: its staged ops by the abort passes, its roots here.
fn abort() {
    control.aborted += 1u;
    let sized = control.phase == WRITING || control.phase == PAINTING;
    let jobs = select(0u, job_total(), sized);
    open(A_ABORT, listed(), 64u);
    open(A_ABORT_JOBS, max(jobs, min(atomicLoad(&control.spills), SPILLS)), 64u);
    for (var p = 0u; p < frame.planets; p++) {
        var h = held[p];
        if (h.old_level == NONE) {
            continue;
        }
        if (h.roots != NONE) {
            push_brood(h.roots);
        }
        h.roots = h.old_roots;
        h.level = h.old_level;
        h.old_roots = NONE;
        h.old_level = NONE;
        held[p] = h;
    }
    control.phase = IDLE;
}

// The generation is over: the old roots' brood goes back, and no root change is pending.
fn settle_roots() {
    for (var p = 0u; p < frame.planets; p++) {
        var h = held[p];
        if (h.old_level == NONE) {
            continue;
        }
        if (h.old_roots != NONE) {
            push_brood(h.old_roots);
        }
        h.old_roots = NONE;
        h.old_level = NONE;
        held[p] = h;
    }
}

@compute @workgroup_size(1)
fn begin_main() {
    // The moved list is the frame's: the renderer read last frame's already.
    atomicStore(&control.moved, 0u);
    control.moved_over = 0u;
    close(A_ABORT);
    close(A_ABORT_JOBS);
    // The last tally knew nothing of an edit: what it left bare in view goes before the rest.
    if ((frame.flags & F_EDIT) != 0u) {
        control.tau = max(control.tau, IN_VIEW);
    }
    if (control.phase != IDLE && (frame.flags & F_ABORT) != 0u) {
        abort();
        return;
    }
    if (control.phase != IDLE) {
        return;
    }
    control.plan += 1u;
    control.phase = PLANNING;
    control.level = frame.max_root + 1u;
    control.flip = 0u;
    control.in_count = 0u;
    atomicStore(&control.out_count, 0u);
    atomicStore(&control.listed, 0u);
    atomicStore(&control.seams, 0u);
    atomicStore(&control.reserved, 0u);
    atomicStore(&control.tiles, 0u);
    atomicStore(&control.jobs, 0u);
    atomicStore(&control.spills, 0u);
    atomicStore(&control.worst, 0u);
    for (var k = 0u; k < MAX_PASSES; k++) {
        atomicStore(&control.gen_count[k], 0u);
        control.gen_done[k] = 0u;
        control.gen_now[k] = 0u;
    }
    control.count_done = 0u;
    control.count_now = 0u;
    control.write_done = 0u;
    control.write_now = 0u;
    atomicStore(&control.units, 0u);
    control.unit_done = 0u;
    control.detail = frame.detail;
    for (var b = 0u; b < HIST_BINS; b++) {
        atomicStore(&control.hist[b], 0u);
        atomicStore(&control.slot_hist[b], 0u);
    }
    atomicStore(&control.roots, 0u);
    let bump = min(atomicLoad(&control.slot_bump), frame.slots);
    control.room = atomicLoad(&control.slot_top) + frame.slots - bump;
    var deficit = 0u;
    for (var p = 0u; p < frame.planets; p++) {
        let floor = planet_floor(planets[p]);
        deficit += floor - min(floor, atomicLoad(&census[p]));
    }
    control.deficit = deficit;
    seed();
}

// Before `begin`: the slots each planet holds, which its floor is measured against.
@compute @workgroup_size(64)
fn census_main(
    @builtin(workgroup_id) wid: vec3<u32>,
    @builtin(num_workgroups) groups: vec3<u32>,
    @builtin(local_invocation_index) lid: u32,
) {
    let x = flat(wid, groups) * 64u + lid;
    if (control.phase != IDLE || x >= frame.nodes) {
        return;
    }
    if ((nodes[x].flags & LIVE) == 0u || nodes[x].slot == NONE) {
        return;
    }
    atomicAdd(&census[planet_of(nodes[x].tag)], 1u);
}

// Opens one level: last level's children, plus the roots that live at it.
@compute @workgroup_size(1)
fn step_main() {
    if (control.phase != PLANNING || control.level == 0u) {
        close(A_PLAN);
        return;
    }
    control.level -= 1u;
    let level = control.level;
    control.flip ^= 1u;
    let base = select(frame.list_a, frame.list_b, control.flip == 1u);
    var n = min(atomicLoad(&control.out_count), frame.nodes);
    atomicStore(&control.out_count, 0u);
    for (var p = 0u; p < frame.planets; p++) {
        let h = held[p];
        for (var i = 0u; i < 8u && n < frame.nodes; i++) {
            if (h.roots != NONE && h.level == level) {
                lists[base + n] = h.roots * 8u + i;
                n += 1u;
            }
        }
        for (var i = 0u; i < 8u && n < frame.nodes; i++) {
            if (h.old_roots != NONE && h.old_level == level) {
                lists[base + n] = (h.old_roots * 8u + i) | RETIRE_BIT;
                n += 1u;
            }
        }
    }
    control.in_count = n;
    open(A_PLAN, n, 64u);
}

// The next plan's tier: the lowest priority whose work, with all above it, fits the target, or
// the top bin with work when even that one does not.
@compute @workgroup_size(1)
fn plan_end_main() {
    if (control.phase != PLANNING) {
        close(A_TOUCH);
        return;
    }
    var tau = 0.0;
    var sum = 0u;
    for (var b = HIST_BINS; b > 0u; b--) {
        let above = sum;
        sum += atomicLoad(&control.hist[b - 1u]);
        if (sum > frame.target_tiles) {
            // Over the only bin with work nothing is ready, so nothing lands and the tally never
            // shrinks: the tier waited on itself until the camera moved (#2108). `admit` still caps.
            tau = bin_floor(select(min(b, HIST_BINS - 1u), b - 1u, above == 0u));
            break;
        }
    }
    control.tau = tau;
    // The same cut against the atlas: the lowest priority whose splits, with all above, fit it.
    var sigma = 0.0;
    var held = atomicLoad(&control.roots);
    for (var b = HIST_BINS; b > 0u; b--) {
        let above = held;
        held += atomicLoad(&control.slot_hist[b - 1u]);
        if (held > frame.slots) {
            sigma = bin_floor(select(min(b, HIST_BINS - 1u), b - 1u, above == atomicLoad(&control.roots)));
            break;
        }
    }
    control.sigma = sigma;
    let n = listed();
    if (n == 0u) {
        settle_roots();
        control.phase = IDLE;
        close(A_TOUCH);
        return;
    }
    control.phase = PREPARING;
    open(A_TOUCH, n, 64u);
}

@compute @workgroup_size(1)
fn prepare_main() {
    if (control.phase != PREPARING) {
        close(A_ENTER);
        close(A_JOBS);
        return;
    }
    let n = listed();
    open(A_ENTER, n, 64u);
    open(A_JOBS, n + min(atomicLoad(&control.seams), frame.nodes), 64u);
    control.phase = GENERATING;
}

// This frame's tiles, pass by pass, under one shared budget.
@compute @workgroup_size(1)
fn gen_step_main() {
    let generating = control.phase == GENERATING;
    var left = select(0u, frame.tiles_frame, generating);
    var pending = false;
    for (var k = 0u; k < MAX_PASSES; k++) {
        let total = min(atomicLoad(&control.gen_count[k]), frame.gen_tiles);
        let first = min(control.gen_done[k], total);
        let n = select(0u, min(total - first, left), generating);
        left -= n;
        control.gen_done[k] = first + n;
        control.gen_now[k] = n;
        set_slice(SLICE_GEN + k, k * frame.gen_tiles + first, n);
        open(A_GEN + k, n, 1u);
        pending = pending || first + n < total;
    }
    if (generating && !pending) {
        control.phase = COUNTING;
    }
}

@compute @workgroup_size(1)
fn count_step_main() {
    var n = 0u;
    if (control.phase == COUNTING) {
        let total = job_total();
        let first = min(control.count_done, total);
        n = min(total - first, frame.counts_frame);
        set_slice(SLICE_COUNT, first, n);
        control.count_done = first + n;
        if (first + n >= total) {
            control.phase = LEARNING;
        }
    }
    control.count_now = n;
    open(A_COUNT, n, 1u);
}

// Every count is in: learn from them and size every mesh, once.
@compute @workgroup_size(1)
fn learn_step_main() {
    if (control.phase != LEARNING) {
        close(A_ALLOC);
        return;
    }
    open(A_ALLOC, job_total(), 64u);
    control.phase = WRITING;
}

@compute @workgroup_size(1)
fn write_step_main() {
    var n = 0u;
    if (control.phase == WRITING) {
        let total = job_total();
        let first = min(control.write_done, total);
        n = min(total - first, frame.writes_frame);
        set_slice(SLICE_WRITE, first, n);
        set_slices(SLICE_PAINT, first, n);
        control.write_done = first + n;
        if (first + n >= total) {
            control.phase = PAINTING;
        }
    }
    control.write_now = n;
    open(A_WRITE, n, 1u);
}

// The faces' tiles, a bounded cost a frame. The meshes land once the last is painted.
@compute @workgroup_size(1)
fn tile_step_main() {
    var n = 0u;
    if (control.phase == PAINTING) {
        let total = min(atomicLoad(&control.units), frame.units);
        let first = min(control.unit_done, total);
        n = min(total - first, frame.units_frame);
        set_slices(SLICE_TILE, first, n);
        control.unit_done = first + n;
        if (first + n >= total) {
            control.phase = COMMITTING;
        }
    }
    open(A_TILE, n, 1u);
}

// The generation lands whole: frees, then entries and rows, then the seams' borders.
@compute @workgroup_size(1)
fn commit_step_main() {
    // Every id handed out, for the quarantine's release (#2114).
    let ids = atomicLoad(&heap.id_bump);
    if (control.phase != COMMITTING) {
        // With no work left no commit comes, and what the last ones replaced stayed held (#2118).
        let resting = control.phase == IDLE && listed() == 0u && ids > 0u;
        close(A_FREE);
        if (resting) {
            open(A_FREE, ids, 64u);
        }
        close(A_COMMIT);
        close(A_NEAR);
        return;
    }
    let n = listed();
    let jobs = job_total();
    open(A_FREE, max(max(max(n, jobs), min(atomicLoad(&control.spills), SPILLS)), ids), 64u);
    open(A_COMMIT, max(n, jobs), 64u);
    open(A_NEAR, jobs, 64u);
    settle_roots();
    control.commits += 1u;
    control.phase = IDLE;
}

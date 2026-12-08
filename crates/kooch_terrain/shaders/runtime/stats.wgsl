// What the CPU learns of the runtime (#2076), a frame late through a ring of three: whether to keep
// recording, and when a pool, the region or the cull's arena has to grow. Appended to common.wgsl.

@group(0) @binding(0) var<uniform> frame: Frame;
@group(0) @binding(1) var<storage, read_write> control: Control;
@group(0) @binding(24) var<storage, read_write> heap: Heap;
@group(0) @binding(30) var<storage, read_write> stats: array<Stats>;

// Mirrors `RuntimeStats` in runtime/layout.rs.
struct Stats {
    frame: u32,
    phase: u32,
    plan: u32,
    commits: u32,
    aborted: u32,
    stalled: u32,
    listed: u32,
    jobs: u32,
    meshed: u32,
    dropped: u32,
    largest: u32,
    worst: f32,
    tau: f32,
    moved: u32,
    moved_over: u32,
    spills: u32,
    // Payload arrays, then mesh ids, broods, slots and draws: what was ever handed out.
    bumps: vec4<u32>,
    ids: u32,
    broods: u32,
    slots: u32,
    draws: u32,
    // Free entries on the brood, slot and draw stacks.
    free_broods: u32,
    free_slots: u32,
    free_draws: u32,
    // Splits and collapses kept back since the start: a new leaf got no mesh.
    held: u32,
    // Payload elements meshes hold now.
    live: vec4<u32>,
    // Refusals since the start, by reason (#2114).
    refused: array<u32, 5>,
    // Frees of a mesh already freed (#2114).
    doubles: u32,
    sigma: f32,
}

@compute @workgroup_size(1)
fn stats_main() {
    var s: Stats;
    s.frame = frame.frame;
    s.phase = control.phase;
    s.plan = control.plan;
    s.commits = control.commits;
    s.aborted = control.aborted;
    s.stalled = control.stalled;
    s.listed = atomicLoad(&control.listed);
    s.jobs = atomicLoad(&control.jobs);
    s.meshed = atomicLoad(&control.meshed);
    s.dropped = atomicLoad(&control.dropped);
    s.largest = atomicLoad(&control.largest);
    s.worst = bitcast<f32>(atomicLoad(&control.worst));
    s.tau = control.tau;
    s.sigma = control.sigma;
    s.moved = atomicLoad(&control.moved);
    s.moved_over = control.moved_over;
    s.spills = atomicLoad(&control.spills);
    s.bumps = vec4<u32>(
        atomicLoad(&heap.bump[0]),
        atomicLoad(&heap.bump[1]),
        atomicLoad(&heap.bump[2]),
        atomicLoad(&heap.bump[3]),
    );
    s.live = vec4<u32>(
        atomicLoad(&heap.live[0]),
        atomicLoad(&heap.live[1]),
        atomicLoad(&heap.live[2]),
        atomicLoad(&heap.live[3]),
    );
    s.ids = atomicLoad(&heap.id_bump);
    s.doubles = atomicLoad(&heap.doubles);
    for (var r = 0u; r < 5u; r++) {
        s.refused[r] = atomicLoad(&control.refused[r]);
    }
    s.broods = atomicLoad(&control.brood_bump);
    s.slots = atomicLoad(&control.slot_bump);
    s.draws = atomicLoad(&control.draw_bump);
    s.free_broods = atomicLoad(&control.brood_top);
    s.free_slots = atomicLoad(&control.slot_top);
    s.free_draws = atomicLoad(&control.draw_top);
    s.held = atomicLoad(&control.held);
    stats[frame.frame % 3u] = s;
}

// Edits (#2076): every node an edited box reaches forgets its answer and, if it shows a tile, has
// it generated again. One in flight is retried at its commit, as it may have read the old stamps.
// The edit boxes lead `boxes`, `frame.edits` of them, widened by the CPU like a stamp's.
// Appended to common.wgsl and rules.wgsl.

@group(0) @binding(0) var<uniform> frame: Frame;
@group(0) @binding(1) var<storage, read_write> control: Control;
@group(0) @binding(3) var<storage, read_write> nodes: array<Node>;
@group(0) @binding(7) var<storage, read> planets: array<Planet>;
@group(0) @binding(8) var<storage, read> levels: array<Level>;
@group(0) @binding(9) var<storage, read> views: array<ViewCell>;
@group(0) @binding(10) var<storage, read> eyes: array<Eye>;
@group(0) @binding(11) var<storage, read> boxes: array<Box>;

@compute @workgroup_size(64)
fn mark_main(
    @builtin(workgroup_id) wid: vec3<u32>,
    @builtin(num_workgroups) groups: vec3<u32>,
    @builtin(local_invocation_index) lid: u32,
) {
    let x = flat(wid, groups) * 64u + lid;
    if ((frame.flags & F_EDIT) == 0u || x >= frame.nodes || (nodes[x].flags & LIVE) == 0u) {
        return;
    }
    let tag = nodes[x].tag;
    let p = planet_of(tag);
    let r = planet_box(p, level_of(tag), nodes[x].cell);
    // A tile reads two voxels past its block, as `retry_within` did.
    let pad = vec3<f32>(2.0 * level_row(p, level_of(tag)).voxel);
    var hit = false;
    for (var i = 0u; i < frame.edits; i++) {
        let b = boxes[i];
        hit = hit || (b.planet == p && all(r.lo - pad <= b.hi) && all(r.hi + pad >= b.lo));
    }
    if (!hit) {
        return;
    }
    if (nodes[x].answer[SURFACE_WORDS] != NONE) {
        nodes[x].answer[SURFACE_WORDS] |= ANSWER_STALE;
    }
    if ((nodes[x].flags & PRESENT) != 0u && nodes[x].brood == NONE) {
        nodes[x].flags |= STALE_TILE;
    }
    let flight = control.phase != IDLE && nodes[x].gen == control.plan
        && (nodes[x].op & (S_ENTER | S_REGEN)) != 0u;
    if (flight) {
        atomicOr(&nodes[x].need, NEED_RETRY);
    }
}

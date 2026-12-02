// Seams a generation changes (#2076): each listed node marks the present leaves of the final
// staged tree beside it, once each, so their borders are rebuilt against what it became. A leaf
// one level coarser is found through the same-level cells it covers.
// Appended to common.wgsl and tree.wgsl.

@group(0) @binding(0) var<uniform> frame: Frame;
@group(0) @binding(1) var<storage, read_write> control: Control;
@group(0) @binding(3) var<storage, read_write> nodes: array<Node>;
@group(0) @binding(5) var<storage, read_write> lists: array<u32>;
@group(0) @binding(7) var<storage, read> planets: array<Planet>;

fn mark(n: u32, x: u32, level: u32) {
    if (n == NONE || n == x || node_level(n) < level || !staged_present(n)) {
        return;
    }
    // Entering and regenerated leaves get their seam with their interior.
    if (staged(n) && (nodes[n].op & (S_ENTER | S_REGEN)) != 0u) {
        return;
    }
    if ((atomicOr(&nodes[n].need, NEED_SEAM) & NEED_SEAM) != 0u) {
        return;
    }
    let i = atomicAdd(&control.seams, 1u);
    if (i < frame.nodes) {
        lists[frame.list_s + i] = n;
    }
}

@compute @workgroup_size(64)
fn touch_main(
    @builtin(workgroup_id) wid: vec3<u32>,
    @builtin(num_workgroups) groups: vec3<u32>,
    @builtin(local_invocation_index) lid: u32,
) {
    let i = flat(wid, groups) * 64u + lid;
    if (i >= min(atomicLoad(&control.listed), frame.nodes)) {
        return;
    }
    let x = lists[frame.list_g + i];
    let level = node_level(x);
    let c = nodes[x].cell;
    for (var d = 0u; d < 26u; d++) {
        mark(find(x, level, c + direction(d)), x, level);
    }
    if (level == 0u) {
        return;
    }
    let first = c * 2 - vec3<i32>(1);
    for (var k = 0u; k < 64u; k++) {
        let at = first + vec3<i32>(i32(k % 4u), i32((k / 4u) % 4u), i32(k / 16u));
        if (all(coarser(at, 1u) == c)) {
            continue;
        }
        let n = find(x, level - 1u, at);
        if (n != NONE && node_level(n) == level - 1u) {
            mark(n, x, level - 1u);
        }
    }
}

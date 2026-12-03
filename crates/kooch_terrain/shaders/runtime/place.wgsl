// Rows between generations (#2076): what they drew last frame becomes their previous transform,
// a moved planet or world origin rewrites them, and the moved list gets its header.
// Appended to common.wgsl, rows.wgsl and placement.wgsl.

@group(0) @binding(0) var<uniform> frame: Frame;
@group(0) @binding(1) var<storage, read_write> control: Control;
@group(0) @binding(3) var<storage, read_write> nodes: array<Node>;
@group(0) @binding(4) var<storage, read> draws: array<Draw>;
@group(0) @binding(7) var<storage, read> planets: array<Planet>;
@group(0) @binding(8) var<storage, read> levels: array<Level>;
@group(0) @binding(17) var<storage, read_write> meshes: array<Mesh>;
@group(0) @binding(18) var<storage, read_write> descriptors: array<Descriptor>;
@group(0) @binding(19) var<storage, read_write> bounds: array<vec4<f32>>;
@group(0) @binding(20) var<storage, read_write> instances: array<Instance>;
@group(0) @binding(21) var<storage, read_write> previous: array<mat4x4<f32>>;
@group(0) @binding(22) var<storage, read> templates: array<Instance>;
@group(0) @binding(23) var<storage, read_write> moved: array<vec4<f32>>;

// First in the frame, before any row changes.
@compute @workgroup_size(64)
fn settle_main(
    @builtin(workgroup_id) wid: vec3<u32>,
    @builtin(num_workgroups) groups: vec3<u32>,
    @builtin(local_invocation_index) lid: u32,
) {
    let r = flat(wid, groups) * 64u + lid;
    if (r < frame.rows) {
        previous[r] = instances[r].transform;
    }
}

// Only an origin shift moves nothing on screen: it adds no spheres.
@compute @workgroup_size(64)
fn place_main(
    @builtin(workgroup_id) wid: vec3<u32>,
    @builtin(num_workgroups) groups: vec3<u32>,
    @builtin(local_invocation_index) lid: u32,
) {
    let d = flat(wid, groups) * 64u + lid;
    if ((frame.flags & F_PLACE) == 0u || d >= min(frame.draws, frame.rows / 2u)) {
        return;
    }
    let x = draws[d].node;
    if (x == NONE || nodes[x].draw != d) {
        return;
    }
    let tag = nodes[x].tag;
    let p = planet_of(tag);
    let flags = planets[p].flags;
    if ((flags & P_PLACED) == 0u) {
        return;
    }
    let posed = (flags & P_POSED) != 0u;
    let transform = placed(p, level_of(tag), nodes[x].cell);
    for (var r = 2u * d; r < 2u * d + 2u; r++) {
        if (posed) {
            moved_row(r);
        }
        instances[r].transform = transform;
        if (posed) {
            moved_row(r);
        }
    }
}

fn describe(m: u32, voxel: f32, near: Near) {
    if (!holds_mesh(m)) {
        return;
    }
    let held = meshes[m];
    let at = select(held.first, vec4<u32>(0u), held.first == vec4<u32>(NONE));
    descriptors[m] = Descriptor(at.w | TERRAIN_MESHLET, held.sizes.w, at.x, at.y, at.z * 4u, 0u, 0u, 0u);
    bounds[m] = sphere(voxel, near);
}

// The renderer lost the region's rows, descriptors and bounds: written again from what the runtime
// keeps. The payload itself survives every repack.
@compute @workgroup_size(64)
fn republish_main(
    @builtin(workgroup_id) wid: vec3<u32>,
    @builtin(num_workgroups) groups: vec3<u32>,
    @builtin(local_invocation_index) lid: u32,
) {
    let d = flat(wid, groups) * 64u + lid;
    if ((frame.flags & F_REPUBLISH) == 0u || d >= min(frame.draws, frame.rows / 2u)) {
        return;
    }
    let x = draws[d].node;
    if (x == NONE || nodes[x].draw != d) {
        return;
    }
    let tag = nodes[x].tag;
    let voxel = levels[planet_of(tag) * LEVELS + level_of(tag)].voxel;
    var near: Near;
    near.cell = array<i32, 3>(nodes[x].cell.x, nodes[x].cell.y, nodes[x].cell.z);
    near.sides = draws[d].near;
    describe(nodes[x].shown.x, voxel, near);
    describe(nodes[x].shown.y, voxel, near);
    write_row(2u * d, x, nodes[x].shown.x);
    write_row(2u * d + 1u, x, nodes[x].shown.y);
}

// Last in the frame: the count the renderer reads, and one sphere over all when the list ran out.
@compute @workgroup_size(1)
fn finish_main() {
    let count = atomicLoad(&control.moved);
    let room = max(frame.moved, 2u) - 1u;
    if (count > room) {
        control.moved_over = 1u;
        moved[room] = vec4<f32>(0.0, 0.0, 0.0, 3.0e38);
    }
    moved[0] = vec4<f32>(f32(min(count, room)), 0.0, 0.0, 0.0);
}

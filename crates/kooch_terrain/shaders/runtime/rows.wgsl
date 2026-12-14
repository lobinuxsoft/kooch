// Instance rows (#2076): draw d owns rows 2d (interior) and 2d+1 (seam). A row cut or rewritten
// adds its sphere to the moved list, so the shadow pages it reached are drawn again.
// Needs `frame`, `control`, `nodes`, `planets`, `levels`, `instances`, `previous`, `templates`,
// `bounds` and `moved`, and placement.wgsl.

// Mirrors `MeshInstance` in kooch_render.
struct Instance {
    transform: mat4x4<f32>,
    mesh_id: u32,
    material_id: u32,
    lod_bias: f32,
    lod_force_level: i32,
    group_base: u32,
    flags: u32,
    layers: u32,
    tint: u32,
}

// Mirrors `INSTANCE_EMPTY` in kooch_render.
const INSTANCE_EMPTY: u32 = 16u;
// Mirrors `INSTANCE_PLANET` in kooch_render.
const INSTANCE_PLANET: u32 = 32u;

// After the header the renderer reads its count from.
fn push_moved(sphere: vec4<f32>) {
    let i = atomicAdd(&control.moved, 1u);
    if (i + 1u < frame.moved) {
        moved[i + 1u] = sphere;
    }
}

// Mirrors `MeshBounds::transformed`.
fn row_sphere(r: u32) -> vec4<f32> {
    let row = instances[r];
    if ((row.flags & INSTANCE_EMPTY) != 0u || !holds_mesh(row.mesh_id)) {
        return vec4<f32>(0.0);
    }
    let b = bounds[row.mesh_id];
    let t = row.transform;
    let scale = max(length(t[0].xyz), max(length(t[1].xyz), length(t[2].xyz)));
    return vec4<f32>((t * vec4<f32>(b.xyz, 1.0)).xyz, b.w * scale);
}

fn moved_row(r: u32) {
    let s = row_sphere(r);
    if (s.w > 0.0) {
        push_moved(s);
    }
}

// A row nothing shows: no layer, so every cull skips it. Mirrors `hidden` in draw/rows.rs.
fn hide_row(r: u32) {
    moved_row(r);
    instances[r].flags |= INSTANCE_EMPTY;
    instances[r].layers = 0u;
}

// Row `r` drawing mesh `m` at `x`'s block: a cut, so it has no motion to blur from.
fn write_row(r: u32, x: u32, m: u32) {
    let tag = nodes[x].tag;
    let p = planet_of(tag);
    var row = templates[planets[p].row_template];
    row.transform = placed(p, level_of(tag), nodes[x].cell);
    row.mesh_id = select(0u, m, holds_mesh(m));
    row.flags = select(row.flags | INSTANCE_EMPTY, row.flags & ~INSTANCE_EMPTY, holds_mesh(m));
    row.layers = select(0u, row.layers, holds_mesh(m));
    row.flags = row.flags | INSTANCE_PLANET;
    // The planet in the high half, which a surfel's anchor checks; the row in the low, for colour.
    row.tint = (((p + 1u) * 0x9e3779b9u) & 0xffff0000u) | ((r * 0x85ebca6bu) >> 16u);
    instances[r] = row;
    previous[r] = row.transform;
    moved_row(r);
}

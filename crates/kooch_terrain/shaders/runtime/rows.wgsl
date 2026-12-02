// Instance rows (#2076): draw d owns rows 2d (interior) and 2d+1 (seam). A row cut or rewritten
// adds its sphere to the moved list, so the shadow pages it reached are drawn again.
// Needs `frame`, `control`, `instances`, `bounds` and `moved`.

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

fn hide_row(r: u32) {
    moved_row(r);
    instances[r].flags |= INSTANCE_EMPTY;
}

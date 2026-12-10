// shadow_mesh.wgsl — the cascade, spot and point rasters as a mesh shader (#2134): one workgroup per
// visible meshlet, each vertex placed once. Appended after `shadow_depth.wgsl`, the coverage and
// `mesh_walk.wgsl`; `fs_shadow_alpha` reads its `ShadowCorner`s unchanged.

// The cull's mesh grid; `[3]` is the survivor count. Beside `visible_meshlets`, in its group.
@group(2) @binding(1) var<storage, read> shadow_grid: array<u32>;

struct ShadowMeshTriangle {
    @builtin(triangle_indices) corners: vec3<u32>,
}

struct ShadowMeshOutput {
    @builtin(vertices) vertices: array<ShadowCorner, 128>,
    @builtin(primitives) primitives: array<ShadowMeshTriangle, 128>,
    @builtin(vertex_count) vertex_count: u32,
    @builtin(primitive_count) primitive_count: u32,
}

var<workgroup> shadow_mesh: ShadowMeshOutput;

@mesh(shadow_mesh)
@workgroup_size(128)
fn ms_shadow(
    @builtin(workgroup_id) group: vec3<u32>,
    @builtin(local_invocation_index) lane: u32,
) {
    let slot = mesh_slot(group);
    var visible = vec2<u32>(0u);
    var verts = 0u;
    var tris = 0u;
    if slot < min(shadow_grid[3], arrayLength(&visible_meshlets)) {
        visible = visible_meshlets[slot];
        let desc = meshlet_at(visible.y);
        verts = min(desc.vertex_count, MESH_LANES);
        tris = min(desc.triangle_count, MESH_LANES);
    }
    if lane == 0u {
        shadow_mesh.vertex_count = verts;
        shadow_mesh.primitive_count = tris;
    }
    let desc = meshlet_at(visible.y);
    if lane < verts {
        shadow_mesh.vertices[lane] = shadow_place(
            visible.x,
            vertex_id(visible.y, desc.vertex_offset + lane),
        );
    }
    if lane < tris {
        shadow_mesh.primitives[lane].corners = mesh_corners(visible.y, desc, lane);
    }
}

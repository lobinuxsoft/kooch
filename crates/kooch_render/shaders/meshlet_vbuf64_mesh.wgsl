// meshlet_vbuf64_mesh.wgsl — the R64 visibility raster as a mesh shader (#2134): one workgroup per
// visible meshlet, each vertex transformed once. Appended after `meshlet_vbuf64.wgsl`,
// `meshlet_terrain.wgsl` and `mesh_walk.wgsl`.

// The cull's mesh grid; `[3]` is the survivor count. Beside `visible_meshlets`, in its group.
@group(2) @binding(1) var<storage, read> vbuf64_grid: array<u32>;

struct Vbuf64MeshVertex {
    @builtin(position) clip_position: vec4<f32>,
}

// The triangle id is per primitive here: vertices are shared, so a flat vertex output would carry
// whichever triangle wrote it last.
struct Vbuf64MeshTriangle {
    @builtin(triangle_indices) corners: vec3<u32>,
    @per_primitive @location(0) @interpolate(flat) packed_id: u32,
}

struct Vbuf64MeshOutput {
    @builtin(vertices) vertices: array<Vbuf64MeshVertex, 128>,
    @builtin(primitives) primitives: array<Vbuf64MeshTriangle, 128>,
    @builtin(vertex_count) vertex_count: u32,
    @builtin(primitive_count) primitive_count: u32,
}

var<workgroup> vbuf64_mesh: Vbuf64MeshOutput;

@mesh(vbuf64_mesh)
@workgroup_size(128)
fn ms_vbuf64_scene(
    @builtin(workgroup_id) group: vec3<u32>,
    @builtin(local_invocation_index) lane: u32,
) {
    let slot = mesh_slot(group);
    var visible = vec2<u32>(0u);
    var verts = 0u;
    var tris = 0u;
    if slot < min(vbuf64_grid[3], arrayLength(&visible_meshlets)) {
        visible = visible_meshlets[slot];
        // A masked instance draws in its material's bin, where its alpha decides (#452).
        if (instances[visible.x].flags & INSTANCE_MASKED) == 0u {
            let desc = meshlet_at(visible.y);
            verts = min(desc.vertex_count, MESH_LANES);
            tris = min(desc.triangle_count, MESH_LANES);
        }
    }
    if lane == 0u {
        vbuf64_mesh.vertex_count = verts;
        vbuf64_mesh.primitive_count = tris;
    }
    let desc = meshlet_at(visible.y);
    if lane < verts {
        let v = vertex_at(vertex_id(visible.y, desc.vertex_offset + lane));
        let pos = vec3<f32>(v.position[0], v.position[1], v.position[2]);
        let world = instances[visible.x].transform * vec4<f32>(pos, 1.0);
        vbuf64_mesh.vertices[lane].clip_position = camera.view_proj * world;
    }
    if lane < tris {
        vbuf64_mesh.primitives[lane].corners = mesh_corners(visible.y, desc, lane);
        // Same packing as `vs_vbuf64_scene`: the visible slot, then the triangle.
        vbuf64_mesh.primitives[lane].packed_id = (slot << 7u) | (lane & 0x7Fu);
    }
}

struct Vbuf64MeshPrimitive {
    @per_primitive @location(0) @interpolate(flat) packed_id: u32,
}

@fragment
fn fs_vbuf64_mesh(@builtin(position) clip_position: vec4<f32>, primitive: Vbuf64MeshPrimitive) {
    vbuf64_write(clip_position, primitive.packed_id);
}

// masked_mesh.wgsl — a masked material's R64 raster as a mesh shader (#2134): one workgroup per
// binned meshlet, each vertex placed once. Appended after the composed R64 masked shader and
// `mesh_walk.wgsl`.

// `BinArgs` per bin as `vec4`s: the instanced draw, then the grid whose `.w` is the bin's count.
@group(0) @binding(6) var<storage, read> masked_args: array<vec4<u32>>;

struct MaskedMeshVertex {
    @builtin(position) position: vec4<f32>,
    @location(0) @interpolate(flat) slot: u32,
}

struct MaskedMeshTriangle {
    @builtin(triangle_indices) corners: vec3<u32>,
    @per_primitive @location(1) @interpolate(flat) triangle: u32,
}

struct MaskedMeshOutput {
    @builtin(vertices) vertices: array<MaskedMeshVertex, 128>,
    @builtin(primitives) primitives: array<MaskedMeshTriangle, 128>,
    @builtin(vertex_count) vertex_count: u32,
    @builtin(primitive_count) primitive_count: u32,
}

var<workgroup> masked_mesh: MaskedMeshOutput;

@mesh(masked_mesh)
@workgroup_size(128)
fn ms_masked(
    @builtin(workgroup_id) group: vec3<u32>,
    @builtin(local_invocation_index) lane: u32,
) {
    let at = mesh_slot(group);
    var slot = 0u;
    var packed = vec2<u32>(0u);
    var verts = 0u;
    var tris = 0u;
    if at < masked_args[screen.bin * 2u + 1u].w {
        slot = masked_slots[masked_bases[screen.bin] + at];
        packed = visible_meshlets[slot];
        let desc = meshlet_at(packed.y);
        verts = min(desc.vertex_count, MESH_LANES);
        tris = min(desc.triangle_count, MESH_LANES);
    }
    if lane == 0u {
        masked_mesh.vertex_count = verts;
        masked_mesh.primitive_count = tris;
    }
    let desc = meshlet_at(packed.y);
    if lane < verts {
        let vertex = vertex_id(packed.y, desc.vertex_offset + lane);
        masked_mesh.vertices[lane].position =
            camera.view_proj * corner_world_position(instances[packed.x], vertex);
        masked_mesh.vertices[lane].slot = slot;
    }
    if lane < tris {
        masked_mesh.primitives[lane].corners = mesh_corners(packed.y, desc, lane);
        masked_mesh.primitives[lane].triangle = lane;
    }
}

struct MaskedMeshPrimitive {
    @per_primitive @location(1) @interpolate(flat) triangle: u32,
}

@fragment
fn fs_masked_mesh(
    @builtin(position) position: vec4<f32>,
    @location(0) @interpolate(flat) slot: u32,
    primitive: MaskedMeshPrimitive,
) {
    masked_write(MaskedOut(position, slot, primitive.triangle));
}

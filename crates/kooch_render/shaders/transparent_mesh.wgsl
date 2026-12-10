// transparent_mesh.wgsl — the transparent vertex stage as a mesh shader (#2134): one workgroup per
// forward-list entry of a run. A mesh dispatch has no first instance, so the run's first slot and
// length ride in the immediates. Appended after the composed shader and `mesh_walk.wgsl`.

var<immediate> forward_run: vec2<u32>;

struct ForwardMeshVertex {
    @builtin(position) position: vec4<f32>,
    @location(0) @interpolate(flat) slot: u32,
}

struct ForwardMeshTriangle {
    @builtin(triangle_indices) corners: vec3<u32>,
    @per_primitive @location(1) @interpolate(flat) triangle: u32,
}

struct ForwardMeshOutput {
    @builtin(vertices) vertices: array<ForwardMeshVertex, 128>,
    @builtin(primitives) primitives: array<ForwardMeshTriangle, 128>,
    @builtin(vertex_count) vertex_count: u32,
    @builtin(primitive_count) primitive_count: u32,
}

var<workgroup> forward_mesh: ForwardMeshOutput;

@mesh(forward_mesh)
@workgroup_size(128)
fn ms_forward(
    @builtin(workgroup_id) group: vec3<u32>,
    @builtin(local_invocation_index) lane: u32,
) {
    let at = mesh_slot(group);
    var slot = 0u;
    var packed = vec2<u32>(0u);
    var verts = 0u;
    var tris = 0u;
    if at < forward_run.y {
        slot = forward_run.x + at;
        packed = visible_meshlets[slot];
        let desc = meshlet_at(packed.y);
        verts = min(desc.vertex_count, MESH_LANES);
        tris = min(desc.triangle_count, MESH_LANES);
    }
    if lane == 0u {
        forward_mesh.vertex_count = verts;
        forward_mesh.primitive_count = tris;
    }
    let desc = meshlet_at(packed.y);
    if lane < verts {
        let vertex = vertex_id(packed.y, desc.vertex_offset + lane);
        forward_mesh.vertices[lane].position =
            camera.view_proj * corner_world_position(instances[packed.x], vertex);
        forward_mesh.vertices[lane].slot = slot;
    }
    if lane < tris {
        forward_mesh.primitives[lane].corners = mesh_corners(packed.y, desc, lane);
        forward_mesh.primitives[lane].triangle = lane;
    }
}

struct ForwardMeshPrimitive {
    @per_primitive @location(1) @interpolate(flat) triangle: u32,
}

// page_mesh.wgsl — the depth pass as a mesh shader (#2134): one workgroup per pair, so each meshlet
// vertex is placed once rather than once per corner, and no lane is spent on a short meshlet's tail.
// Appended after `page_depth_clipped.wgsl` and `mesh_walk.wgsl`; the mesh path exists only where clip distances do.

// `cs_draw_args`' output; `[1]` is the pair count, which the last row of the grid overshoots.
// Group 4: group 3 is the transparent casters' coverage, as in the instanced draw.
@group(4) @binding(0) var<storage, read> page_mesh_args: array<u32>;

struct PageMeshVertex {
    @builtin(position) clip: vec4<f32>,
    @builtin(clip_distances) planes: array<f32, 4>,
    // Read only by `fs_page_alpha_clipped`, at the locations the instanced draw gives them.
    @location(1) uv: vec2<f32>,
    @location(2) @interpolate(flat) material: u32,
}

struct PageMeshTriangle {
    @builtin(triangle_indices) corners: vec3<u32>,
}

struct PageMeshOutput {
    @builtin(vertices) vertices: array<PageMeshVertex, 128>,
    @builtin(primitives) primitives: array<PageMeshTriangle, 128>,
    @builtin(vertex_count) vertex_count: u32,
    @builtin(primitive_count) primitive_count: u32,
}

var<workgroup> page_mesh: PageMeshOutput;

@mesh(page_mesh)
@workgroup_size(128)
fn ms_page(
    @builtin(workgroup_id) group: vec3<u32>,
    @builtin(local_invocation_index) lane: u32,
) {
    let at = mesh_slot(group);
    var pair = vec4<u32>(0u);
    var verts = 0u;
    var tris = 0u;
    if at < page_mesh_args[1] {
        pair = pairs[at];
        // The same layer gate as the vertex path: a page in another layer emits nothing.
        if page_layer(pair.y, raster.views.z) == raster.layer.x {
            let desc = meshlet_at(pair.w);
            verts = min(desc.vertex_count, MESH_LANES);
            tris = min(desc.triangle_count, MESH_LANES);
        }
    }
    if lane == 0u {
        page_mesh.vertex_count = verts;
        page_mesh.primitive_count = tris;
    }
    if lane < verts {
        let desc = meshlet_at(pair.w);
        let geom = page_vertex(pair, vertex_id(pair.w, desc.vertex_offset + lane));
        page_mesh.vertices[lane].clip = geom.clip;
        page_mesh.vertices[lane].planes = page_planes(geom);
        page_mesh.vertices[lane].uv = geom.uv;
        page_mesh.vertices[lane].material = geom.material;
    }
    if lane < tris {
        page_mesh.primitives[lane].corners = mesh_corners(pair.w, meshlet_at(pair.w), lane);
    }
}

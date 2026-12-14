// The terrain's triangles for the hardware rays' BLAS (#2155): one workgroup per (row, meshlet) of
// the terrain rows leading the instance buffer, each triangle written in world space with the row
// it came from. The count lands in `count` whether or not it fits, so the CPU learns the size.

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

// Mirrors `MeshDescriptor` in kooch_render.
struct Descriptor {
    first_meshlet: u32,
    meshlet_count: u32,
    vertex_offset: u32,
    meshlet_vertex_offset: u32,
    meshlet_triangle_offset: u32,
    group_base: u32,
    group_count: u32,
    _pad0: u32,
}

struct Meshlet {
    vertex_offset: u32,
    triangle_offset: u32,
    vertex_count: u32,
    triangle_count: u32,
    aabb_min: vec3<f32>,
    parent_meshlet_index: u32,
    aabb_max: vec3<f32>,
    lod_error: f32,
    bounds_center: vec3<f32>,
    bounding_radius: f32,
    cone_apex: vec3<f32>,
    cone_cutoff: f32,
    cone_axis: vec3<f32>,
    group_index: u32,
    children_group_index: u32,
    lod_level: u32,
    _pad4: u32,
    _pad5: u32,
}

struct Params {
    // Terrain rows, then the triangles the output holds.
    rows: u32,
    capacity: u32,
    _pad: vec2<u32>,
}

const TERRAIN_MESHLET: u32 = 0x80000000u;
// Mirror `INSTANCE_TRANSPARENT` and `INSTANCE_EMPTY` in kooch_render.
const INSTANCE_TRANSPARENT: u32 = 2u;
const INSTANCE_EMPTY: u32 = 16u;
// A stored vertex is position, normal and uv: eight floats.
const VERTEX_FLOATS: u32 = 8u;

@group(0) @binding(0) var<uniform> params: Params;
@group(0) @binding(1) var<storage, read> instances: array<Instance>;
@group(0) @binding(2) var<storage, read> descriptors: array<Descriptor>;
@group(0) @binding(3) var<storage, read> terrain_vertices: array<f32>;
@group(0) @binding(4) var<storage, read> terrain_indices: array<u32>;
@group(0) @binding(5) var<storage, read> terrain_triangles: array<u32>;
@group(0) @binding(6) var<storage, read> terrain_meshlets: array<Meshlet>;
@group(0) @binding(7) var<storage, read_write> positions: array<f32>;
@group(0) @binding(8) var<storage, read_write> triangle_rows: array<u32>;
@group(0) @binding(9) var<storage, read_write> count: atomic<u32>;

var<workgroup> first: u32;

// Meshlet `m` of row `row`, or NONE when the row draws nothing the rays should see.
fn meshlet_of(row: u32, m: u32) -> u32 {
    if row >= params.rows || row >= arrayLength(&instances) {
        return 0xffffffffu;
    }
    let inst = instances[row];
    if (inst.flags & (INSTANCE_EMPTY | INSTANCE_TRANSPARENT)) != 0u || inst.layers == 0u
        || inst.mesh_id >= arrayLength(&descriptors) {
        return 0xffffffffu;
    }
    let d = descriptors[inst.mesh_id];
    if m >= d.meshlet_count || (d.first_meshlet & TERRAIN_MESHLET) == 0u {
        return 0xffffffffu;
    }
    let at = (d.first_meshlet & ~TERRAIN_MESHLET) + m;
    return select(0xffffffffu, at, at < arrayLength(&terrain_meshlets));
}

fn corner(byte: u32) -> u32 {
    let word = terrain_triangles[min(byte / 4u, arrayLength(&terrain_triangles) - 1u)];
    return (word >> ((byte & 3u) * 8u)) & 0xffu;
}

@compute @workgroup_size(128, 1, 1)
fn gi_terrain_blas(
    @builtin(workgroup_id) group: vec3<u32>,
    @builtin(local_invocation_index) lane: u32,
) {
    let row = group.x;
    let m = meshlet_of(row, group.y);
    var tris = 0u;
    if m != 0xffffffffu {
        tris = terrain_meshlets[m].triangle_count;
    }
    if lane == 0u {
        first = select(0u, atomicAdd(&count, tris), tris > 0u);
    }
    let base = workgroupUniformLoad(&first);
    let at = base + lane;
    if lane >= tris || at >= params.capacity {
        return;
    }
    let meshlet = terrain_meshlets[m];
    let transform = instances[row].transform;
    let vertex_count = arrayLength(&terrain_vertices) / VERTEX_FLOATS;
    for (var c = 0u; c < 3u; c = c + 1u) {
        let local = corner(meshlet.triangle_offset + lane * 3u + c);
        let index = meshlet.vertex_offset + local;
        var v = 0u;
        if index < arrayLength(&terrain_indices) {
            v = min(terrain_indices[index], vertex_count - 1u);
        }
        let p = vec3<f32>(
            terrain_vertices[v * VERTEX_FLOATS],
            terrain_vertices[v * VERTEX_FLOATS + 1u],
            terrain_vertices[v * VERTEX_FLOATS + 2u],
        );
        let w = (transform * vec4<f32>(p, 1.0)).xyz;
        let out = (at * 3u + c) * 3u;
        positions[out] = w.x;
        positions[out + 1u] = w.y;
        positions[out + 2u] = w.z;
    }
    triangle_rows[at] = row;
}

// meshlet_terrain.wgsl — the terrain's payload, held in buffers of its own (#2078) so its growth
// never repacks the shared pool. A meshlet or vertex id with `TERRAIN_MESHLET` set reads them.
// Appended to every shader that reads the pool's geometry at group 1, after its own structs.

const TERRAIN_MESHLET: u32 = 0x80000000u;

@group(1) @binding(4) var<storage, read> terrain_vertices: array<MeshVertexStored>;
@group(1) @binding(5) var<storage, read> terrain_indices: array<u32>;
@group(1) @binding(6) var<storage, read> terrain_triangles: array<u32>;
@group(1) @binding(7) var<storage, read> terrain_meshlets: array<MeshletDescriptor>;

fn meshlet_at(m: u32) -> MeshletDescriptor {
    if ((m & TERRAIN_MESHLET) != 0u) {
        return terrain_meshlets[m & ~TERRAIN_MESHLET];
    }
    return descriptors[m];
}

// Meshlet `m`'s corner byte `at` of its triangle stream: a vertex index local to the meshlet.
fn corner_at(m: u32, at: u32) -> u32 {
    var packed: u32;
    if ((m & TERRAIN_MESHLET) != 0u) {
        packed = terrain_triangles[at / 4u];
    } else {
        packed = meshlet_triangles[at / 4u];
    }
    return (packed >> ((at & 3u) * 8u)) & 0xffu;
}

// The vertex id behind meshlet `m`'s entry `i`; a terrain one carries the bit into `vertex_at`.
fn vertex_id(m: u32, i: u32) -> u32 {
    if ((m & TERRAIN_MESHLET) != 0u) {
        return terrain_indices[i] | TERRAIN_MESHLET;
    }
    return meshlet_vertices[i];
}

fn vertex_at(v: u32) -> MeshVertexStored {
    if ((v & TERRAIN_MESHLET) != 0u) {
        return terrain_vertices[v & ~TERRAIN_MESHLET];
    }
    return vertices[v];
}

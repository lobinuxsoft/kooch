// mesh_walk.wgsl — what every meshlet mesh shader shares (#2134): one workgroup per visible entry,
// one lane per vertex and per triangle. Appended after the including shader's meshlet helpers.

// The grid's row width, as `mesh_grid.wgsl` and `cs_draw_args` write it. Vulkan guarantees 65535
// mesh workgroups per dimension.
const MESH_ROW: u32 = 65535u;
// Lanes per workgroup, and so the most vertices and triangles a meshlet may bring. The vbuf's
// triangle id already caps a meshlet at 128.
const MESH_LANES: u32 = 128u;

// The visible entry this workgroup draws. The grid's last row overshoots the count.
fn mesh_slot(group: vec3<u32>) -> u32 {
    return group.y * MESH_ROW + group.x;
}

// Triangle `t` of meshlet `m`, as indices into the workgroup's own vertices.
fn mesh_corners(m: u32, desc: MeshletDescriptor, t: u32) -> vec3<u32> {
    let base = desc.triangle_offset + t * 3u;
    return vec3<u32>(corner_at(m, base), corner_at(m, base + 1u), corner_at(m, base + 2u));
}

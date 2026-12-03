
// Phase 1.E.3c — multi-mesh scene-wide cull (#446). One dispatch enumerates (instance,
// meshlet_offset) pairs across the entire GlobalMeshPool. Each instance carries `mesh_id` which
// redirects every per-meshlet read through `pool_mesh_descriptors[mesh_id]`.

struct PoolMeshDescriptor {
    first_meshlet: u32,
    meshlet_count: u32,
    vertex_offset: u32,
    meshlet_vertex_offset: u32,
    meshlet_triangle_offset: u32,
    // Pool-global base id this mesh's meshlet group_index values were shifted by at registration.
    // Subtract from `m.group_index` to recover the mesh-local group id when computing the
    // per-instance slot in `group_max_err` (#474).
    group_base: u32,
    // Distinct group_ids this mesh contributes (`max_local + 1`); each
    // instance reserves this many slots in `group_max_err` starting at
    // `inst.group_base` (#474). Mirrors Rust `MeshDescriptor.group_count`.
    group_count: u32,
    _pad0: u32,
}

@group(1) @binding(0) var<storage, read> pool_mesh_descriptors: array<PoolMeshDescriptor>;
@group(1) @binding(1) var<storage, read> pool_meshlets: array<MeshletDescriptor>;
// The terrain's meshlets, held apart from the pool (#2078): a `first_meshlet` with the bit set.
@group(1) @binding(2) var<storage, read> terrain_meshlets: array<MeshletDescriptor>;

const TERRAIN_MESHLET: u32 = 0x80000000u;

fn pool_meshlet(m: u32) -> MeshletDescriptor {
    if ((m & TERRAIN_MESHLET) != 0u) {
        return terrain_meshlets[m & ~TERRAIN_MESHLET];
    }
    return pool_meshlets[m];
}
// The pool's full bind-group layout exposes vertices / meshlet_vertices / meshlet_triangles at
// bindings 2-4 for the rasterizer + deferred shader.


fn lod_pixel_error_pool(lod_error: f32, world_center: vec3<f32>, world_scale: f32) -> f32 {
    // 🔴 Orthographic views do not shrink error with distance.
    let world_error = lod_error * world_scale;
    if (params.lod_orthographic == 1u) {
        return world_error * params.lod_error_to_pixel_factor;
    }
    let to_cam = world_center - params.camera_position;
    let dist = max(length(to_cam), 0.0001);
    return world_error * params.lod_error_to_pixel_factor / dist;
}

fn run_cull_scene_pool(thread_id: u32) {
    // `meshlets_per_mesh` carries the worst-case (max) meshlet count across every registered mesh;
    // the per-thread bounds check against the instance's actual mesh_descriptor.meshlet_count
    // covers shorter meshes.
    let max_meshlets = scene_params.meshlets_per_mesh;
    let total_threads = scene_params.instance_count * max_meshlets;
    if (thread_id >= total_threads) {
        return;
    }
    let instance_id = thread_id / max_meshlets;
    let meshlet_offset = thread_id % max_meshlets;

    let inst = instances[instance_id];
    let mesh_desc = pool_mesh_descriptors[inst.mesh_id];
    if (skipped(inst.flags, inst.layers)) {
        return;
    }

    if (meshlet_offset >= mesh_desc.meshlet_count) {
        return;
    }

    let global_meshlet_idx = mesh_desc.first_meshlet + meshlet_offset;
    let desc = pool_meshlet(global_meshlet_idx);

    // LOD selection — same boundary rule as run_cull_scene; parent indices are pool-global, and a
    // terrain meshlet has none.
    if (desc.parent_meshlet_index != 0xFFFFFFFFu) {
        let parent = pool_meshlet(desc.parent_meshlet_index);
        let world_center_self = (inst.transform * vec4<f32>(desc.bounds_center, 1.0)).xyz;
        let world_center_parent = (inst.transform * vec4<f32>(parent.bounds_center, 1.0)).xyz;
        let scale = instance_world_scale(inst.transform);
        let my_err_px = lod_pixel_error_pool(desc.lod_error, world_center_self, scale);
        let parent_err_px = lod_pixel_error_pool(parent.lod_error, world_center_parent, scale);
        if (!(my_err_px <= params.lod_target_error_pixels
            && parent_err_px > params.lod_target_error_pixels))
        {
            return;
        }
    }

    let world_center = (inst.transform * vec4<f32>(desc.bounds_center, 1.0)).xyz;
    if (sphere_outside_frustum(world_center, desc.bounding_radius)) {
        return;
    }

    let world_apex = (inst.transform * vec4<f32>(desc.cone_apex, 1.0)).xyz;
    let world_axis = normalize(
        (inst.transform * vec4<f32>(desc.cone_axis, 0.0)).xyz
    );
    if (camera_in_cone(world_apex, world_axis, desc.cone_cutoff)) {
        return;
    }

    // A word each, so neither the instance nor the pool's meshlet count has a ceiling (#773).
    let slot = atomicAdd(&visible_count, 1u);
    visible_meshlets[slot] = vec2<u32>(instance_id, global_meshlet_idx);
}

@compute @workgroup_size(64, 1, 1)
fn cs_cull_scene_pool(
    @builtin(global_invocation_id) gid: vec3<u32>,
    @builtin(num_workgroups) groups: vec3<u32>,
) {
    run_cull_scene_pool(linear_thread(gid, groups));
}

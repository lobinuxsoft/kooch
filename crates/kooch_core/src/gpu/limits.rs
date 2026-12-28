use wgpu::Adapter;

/// Targets from wgpu capabilities audit §C.1: SSAO tiles (8×8×16 = 1024 invocations)
/// and bloom downsample (~32 KiB LDS) need more than wgpu defaults of 256 / 16 KiB.
/// Clamped against adapter-reported limits so older GPUs fall back gracefully.
pub(super) const TARGET_MAX_COMPUTE_INVOCATIONS_PER_WORKGROUP: u32 = 1024;
pub(super) const TARGET_MAX_COMPUTE_WORKGROUP_STORAGE_SIZE: u32 = 32_768;
/// Hi-Z SPD (#486) binds 12 storage texture slots in one bind group. wgpu's default
/// `max_storage_textures_per_shader_stage` is 4, so the SPD pipeline-layout creation rejects
/// without raising it. Most desktop GPUs (RX 9070 XT included) advertise ≥ 16.
pub(super) const TARGET_MAX_STORAGE_TEXTURES_PER_STAGE: u32 = 16;
/// The atomic R64 visibility-buffer raster pipeline (#493) uses bind groups 0..4 (camera.
pub(super) const TARGET_MAX_BIND_GROUPS: u32 = 6;
/// The scene-pool atomic cull pipeline already binds 8 storage buffers (params + visible IDs +
/// count + 2 pool descriptors + instances + group_max_err + reject_reasons). #454.6 adds a 9th for
/// per-stage cull survivor counts. wgpu's default `max_storage_buffers_per_shader_stage` is 8.
/// The shared geometry group holds 8 since the terrain's payload got its own buffers (#2078), and
/// the compute shading layout alone reaches 14.
pub(super) const TARGET_MAX_STORAGE_BUFFERS_PER_STAGE: u32 = 24;

/// The largest a SINGLE buffer may be, and the largest a single storage BINDING may be. Both are
/// wgpu's conservative defaults, restated here on purpose.
pub const MAX_WORKGROUPS_PER_DIM: u32 = 65_535;

/// Split `threads` into a 2-D workgroup count that no dimension overflows, given a 1-D
/// `workgroup_size`.
pub fn tiled_workgroups(threads: u32, workgroup_size: u32) -> (u32, u32) {
    debug_assert!(workgroup_size > 0, "a workgroup cannot be empty");
    let groups = threads.div_ceil(workgroup_size.max(1)).max(1);
    if groups <= MAX_WORKGROUPS_PER_DIM {
        (groups, 1)
    } else {
        (
            MAX_WORKGROUPS_PER_DIM,
            groups.div_ceil(MAX_WORKGROUPS_PER_DIM),
        )
    }
}

/// The floor every device must reach; the engine asks for the adapter's own limit above it.
pub(super) const TARGET_MAX_BUFFER_SIZE: u64 = 256 << 20;
pub(super) const TARGET_MAX_STORAGE_BUFFER_BINDING_SIZE: u64 = 128 << 20;
/// Top of what the engine asks for, so byte offsets stay clear of `u32` overflow. Pools grow on
/// demand, so headroom costs nothing until a scene uses it (#2073).
const HEADROOM: u64 = 2 << 30;

/// The limits the engine asks every device for. Public so a test device asks for the same and
/// cannot drift from a hand-kept copy (#1587).
pub fn elevated_compute_limits(adapter: &Adapter) -> wgpu::Limits {
    let adapter_limits = adapter.limits();

    let invocations = TARGET_MAX_COMPUTE_INVOCATIONS_PER_WORKGROUP
        .min(adapter_limits.max_compute_invocations_per_workgroup);
    let storage = TARGET_MAX_COMPUTE_WORKGROUP_STORAGE_SIZE
        .min(adapter_limits.max_compute_workgroup_storage_size);
    let storage_textures = TARGET_MAX_STORAGE_TEXTURES_PER_STAGE
        .min(adapter_limits.max_storage_textures_per_shader_stage);
    // Every one it has: a material binds as many textures as the device allows (#2047).
    let sampled_textures = adapter_limits.max_sampled_textures_per_shader_stage;
    let bind_groups = TARGET_MAX_BIND_GROUPS.min(adapter_limits.max_bind_groups);
    let storage_buffers = TARGET_MAX_STORAGE_BUFFERS_PER_STAGE
        .min(adapter_limits.max_storage_buffers_per_shader_stage);
    let buffer_size = HEADROOM.min(adapter_limits.max_buffer_size);
    let binding_size = HEADROOM
        .min(adapter_limits.max_storage_buffer_binding_size)
        .min(buffer_size);
    let workgroups_per_dim =
        MAX_WORKGROUPS_PER_DIM.min(adapter_limits.max_compute_workgroups_per_dimension);

    if invocations < TARGET_MAX_COMPUTE_INVOCATIONS_PER_WORKGROUP {
        tracing::warn!(
            requested = TARGET_MAX_COMPUTE_INVOCATIONS_PER_WORKGROUP,
            granted = invocations,
            "adapter clamped max_compute_invocations_per_workgroup; compute-heavy passes (SSAO, bloom) may run degraded"
        );
    }
    if storage < TARGET_MAX_COMPUTE_WORKGROUP_STORAGE_SIZE {
        tracing::warn!(
            requested = TARGET_MAX_COMPUTE_WORKGROUP_STORAGE_SIZE,
            granted = storage,
            "adapter clamped max_compute_workgroup_storage_size; tile-based compute passes may need smaller tiles"
        );
    }
    if storage_textures < TARGET_MAX_STORAGE_TEXTURES_PER_STAGE {
        tracing::warn!(
            requested = TARGET_MAX_STORAGE_TEXTURES_PER_STAGE,
            granted = storage_textures,
            "adapter clamped max_storage_textures_per_shader_stage; Hi-Z SPD pyramid build (#486) requires ≥ 12"
        );
    }
    if bind_groups < TARGET_MAX_BIND_GROUPS {
        tracing::warn!(
            requested = TARGET_MAX_BIND_GROUPS,
            granted = bind_groups,
            "adapter clamped max_bind_groups; meshlet pipeline requires ≥ 6 (atomic R64 vbuf #493 + density accumulator #454)"
        );
    }
    if storage_buffers < TARGET_MAX_STORAGE_BUFFERS_PER_STAGE {
        tracing::warn!(
            requested = TARGET_MAX_STORAGE_BUFFERS_PER_STAGE,
            granted = storage_buffers,
            "adapter clamped max_storage_buffers_per_shader_stage; per-stage cull survivor counters (#454.6) need ≥ 9"
        );
    }

    if buffer_size < TARGET_MAX_BUFFER_SIZE {
        tracing::warn!(
            requested_mib = TARGET_MAX_BUFFER_SIZE / (1 << 20),
            granted_mib = buffer_size / (1 << 20),
            "adapter clamped max_buffer_size; a buffer past it is not rejected at creation — wgpu returns an INVALID buffer and every later submit fails naming a label and no cause"
        );
    }
    if workgroups_per_dim < MAX_WORKGROUPS_PER_DIM {
        // 🔴 Not a graceful degradation.
        tracing::warn!(
            requested = MAX_WORKGROUPS_PER_DIM,
            granted = workgroups_per_dim,
            "adapter reports fewer workgroups per dimension than every backend guarantees; tiled cull dispatches will be rejected on this device"
        );
    }
    if binding_size < TARGET_MAX_STORAGE_BUFFER_BINDING_SIZE {
        tracing::warn!(
            requested_mib = TARGET_MAX_STORAGE_BUFFER_BINDING_SIZE / (1 << 20),
            granted_mib = binding_size / (1 << 20),
            "adapter clamped max_storage_buffer_binding_size; the page table, the mesh pool and the cull arenas all bind as storage"
        );
    }
    wgpu::Limits {
        max_compute_invocations_per_workgroup: invocations,
        max_compute_workgroup_storage_size: storage,
        max_storage_textures_per_shader_stage: storage_textures,
        max_sampled_textures_per_shader_stage: sampled_textures,
        max_bind_groups: bind_groups,
        max_storage_buffers_per_shader_stage: storage_buffers,
        max_buffer_size: buffer_size,
        max_storage_buffer_binding_size: binding_size,
        max_compute_workgroups_per_dimension: workgroups_per_dim,
        ..wgpu::Limits::default()
    }
}

/// `limits` with the adapter's own mesh-shader limits: wgpu's defaults are zero, and a mesh pipeline
/// is validated against them.
pub fn with_mesh_limits(limits: wgpu::Limits, adapter: &wgpu::Limits) -> wgpu::Limits {
    wgpu::Limits {
        max_task_workgroup_total_count: adapter.max_task_workgroup_total_count,
        max_task_workgroups_per_dimension: adapter.max_task_workgroups_per_dimension,
        max_mesh_workgroup_total_count: adapter.max_mesh_workgroup_total_count,
        max_mesh_workgroups_per_dimension: adapter.max_mesh_workgroups_per_dimension,
        max_task_invocations_per_workgroup: adapter.max_task_invocations_per_workgroup,
        max_task_invocations_per_dimension: adapter.max_task_invocations_per_dimension,
        max_mesh_invocations_per_workgroup: adapter.max_mesh_invocations_per_workgroup,
        max_mesh_invocations_per_dimension: adapter.max_mesh_invocations_per_dimension,
        max_task_payload_size: adapter.max_task_payload_size,
        max_mesh_output_vertices: adapter.max_mesh_output_vertices,
        max_mesh_output_primitives: adapter.max_mesh_output_primitives,
        max_mesh_output_layers: adapter.max_mesh_output_layers,
        max_immediate_size: adapter.max_immediate_size.min(128),
        ..limits
    }
}

/// The adapter's own acceleration-structure limits; wgpu's defaults are zero.
pub fn with_ray_limits(limits: wgpu::Limits, adapter: &wgpu::Limits) -> wgpu::Limits {
    wgpu::Limits {
        max_blas_primitive_count: adapter.max_blas_primitive_count,
        max_blas_geometry_count: adapter.max_blas_geometry_count,
        max_tlas_instance_count: adapter.max_tlas_instance_count,
        max_acceleration_structures_per_shader_stage: adapter
            .max_acceleration_structures_per_shader_stage,
        ..limits
    }
}

#[cfg(test)]
mod tests;

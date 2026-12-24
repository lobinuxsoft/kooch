//! Meshlet pipeline — virtual geometry foundation for Phase 1.D (#117).

mod asset;
mod blit;
mod builder;
mod caps;
mod casters;
mod cull;
mod debug;
pub(crate) mod deferred;
mod dispatcher;
mod drawer;
mod generated;
mod gpu_meshes;
mod gpu_meshlet;
mod gpu_timers;
mod instance_slots;
mod loader;
mod masked;
mod material_pass;
mod pool;
mod reject_overlay;
mod render_stage;
mod room;
mod scene;
mod stage_counters;
mod submitted;
mod surface;
mod system;
pub mod trim;
mod vbuf64_stage;
mod vis_buffer;

pub use asset::{
    DEFAULT_MAX_TRIANGLES, DEFAULT_MAX_VERTICES, MESHLET_GROUP_NONE, MESHLET_ROOT_PARENT,
    MeshletDescriptor, MeshletMesh,
};
pub use blit::MeshletBlit;
pub use builder::{
    LodConfig, MeshletBuildError, build_default_meshlets, build_meshlets_from_mesh,
    build_meshlets_lod_chain,
};
pub use caps::MeshletDebugCaps;
pub use cull::{
    CullParams, camera_in_backface_cone, extract_frustum_planes, projection_scale_y,
    sphere_outside_frustum,
};
pub use debug::{MeshletDebugMode, MeshletLodSettings};
pub use deferred::{DEFERRED_COLOR_FORMAT, MeshletDeferredShader};
pub use dispatcher::{
    DrawIndirectArgs, HiZTestParams, MESH_LANES, MESH_ROW, MESH_WALK, MeshletCull,
    MeshletCullPipelines, chunks_for, mesh_module, mesh_options, mesh_ready, mesh_visible_entries,
    mesh_visible_layout,
};
pub use drawer::MeshletDrawer;
pub use generated::GeneratedMeshes;
pub use gpu_meshes::{GpuMeshes, GpuRegion, PoolBuffers, PoolUsage, RegionAsk};
pub use gpu_meshlet::{
    GpuMeshletMesh, PoolBinding, PoolKeys, binding, mesh_stage, meshlet_bind_group,
    meshlet_bind_group_layout, pool_meshlet_bind_group,
};
pub use gpu_timers::MeshletGpuTimers;
pub use loader::MeshletMeshLoader;
pub use masked::{
    MASKED_BINS, MaskedBins, MaskedDraw, MaskedFrame, MaskedRaster, MaskedTarget,
    compose_masked_shader,
};
pub(crate) use material_pass::validate_body;
pub use material_pass::{
    DEFAULT_SURFACE_SHADER, MATERIAL_COMPUTE_FRAME, MATERIAL_DEPTH_FORMAT, MATERIAL_FORWARD_FRAME,
    MATERIAL_FRAGMENT_FRAME, MATERIAL_PASS_CONTACT_DEPTH_BINDING,
    MATERIAL_PASS_CONTACT_UBO_BINDING, MATERIAL_PASS_INTI_GROUP, MATERIAL_POST_FRAME,
    MATERIAL_PREVIEW_FRAME, MATERIAL_SURFACE_PRELUDE, NEW_SURFACE_SHADER,
    RESOLVE_MATERIAL_DEPTH_SHADER, SHADING_TILE_SIZE, SURFACE_RECONSTRUCT_SHADER,
    TRANSPARENT_ARGS_SHADER, TRANSPARENT_CLIP_INSERT_FRAME, TRANSPARENT_LAYERS,
    TRANSPARENT_SHADE_FRAME, TRANSPARENT_TAIL_FRAME, VISIBILITY_BUFFER_RESOLVE_SHADER,
    compose_material_shader, compose_post_shader, compose_preview_shader, compose_sky_shader,
    compose_transparent_composite, compose_transparent_insert, shader_scope, validate_post,
    validate_preview, validate_sky, validate_surface,
};
pub use pool::{
    GlobalMeshPool, GpuGlobalMeshPool, GpuMeshSizes, Holes, MeshBounds, MeshDescriptor, MeshHandle,
    RegionSize, Span, TerrainField, TerrainPayload,
};
pub use reject_overlay::{MeshletRejectOverlay, RejectReason};
pub use render_stage::{MeshletRenderStage, MeshletRenderStageConfig, MeshletRenderStats, ViewId};
pub use scene::{
    INSTANCE_EMITS_LIGHT, INSTANCE_EMPTY, INSTANCE_PLANET, INSTANCE_TRANSPARENT, MeshInstance,
    MeshletScene, SceneCullParams,
};
pub use stage_counters::{CounterRing, CullStageCounts, MeshletStageCounters};
pub use submitted::{DrawKey, Submitted, for_each_drawn};
pub use surface::{SurfaceHit, base_triangles, ray_hit, support};
pub use system::{MESH_MAX_AGE, MeshletPipeline, instance_at_origin};
pub use trim::{AlphaTrim, TRIM_SIDE};
pub(crate) use vbuf64_stage::ShaderPipelines;
pub use vbuf64_stage::{CursorPick, JITTER_BASE_PHASES, Jitter, PickHit, ShadingRate, Vbuf64Stage};

/// `KOOCH_COMPUTE_SHADING`, when it says anything. See
/// [`crate::quality`] for why the variable outranks the settings asset.
pub fn compute_shading_override() -> Option<bool> {
    vbuf64_stage::compute_shading_override()
}

/// `KOOCH_SHADING_RATE`, when it says anything.
pub fn shading_rate_override() -> Option<ShadingRate> {
    vbuf64_stage::shading_rate_override()
}
pub use vis_buffer::{MeshletVisRasterizer, VISIBILITY_BUFFER_FORMAT};

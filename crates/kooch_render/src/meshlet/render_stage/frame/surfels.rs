//! Driving the GI surfel pool from a camera's frame (#2149).

use glam::{Mat4, Vec3};

use kooch_core::resource::Resources;

use crate::gi::{GiSettings, SurfelPass, SurfelView};
use crate::meshlet::MeshletDebugMode;

use super::super::ViewId;
use super::super::stage::MeshletRenderStage;

impl MeshletRenderStage {
    /// One frame of this camera's surfels. Runs only under the "GI surfels" view: nothing shades
    /// from the pool yet, and a pass nothing reads is GPU time spent on nothing.
    #[allow(clippy::too_many_arguments)]
    pub(super) fn record_surfels(
        &mut self,
        device: &wgpu::Device,
        queue: &wgpu::Queue,
        encoder: &mut wgpu::CommandEncoder,
        resources: &Resources,
        view_id: ViewId,
        clip_from_world: Mat4,
        eye: Vec3,
        debug: MeshletDebugMode,
    ) {
        if debug != MeshletDebugMode::Surfels {
            self.surfel_pools.clear();
            return;
        }
        profiling::scope!("gi surfels");
        let pass = self
            .surfel_pass
            .get_or_insert_with(|| SurfelPass::new(device));
        let Some(view) = self.views.get(view_id) else {
            return;
        };
        let world = (
            resources
                .get::<kooch_ecs::SceneManager>()
                .map_or(0, |m| m.epoch()),
            kooch_ecs::hierarchy::WorldOrigin::get(resources).offset(),
        );
        let frame = resources
            .get::<kooch_core::time::Time>()
            .map_or(0, |t| t.frame_count() as u32);
        let settings = resources.get::<GiSettings>().copied().unwrap_or_default();
        let scopes = resources.get::<kooch_core::gpu::GpuScopes>();
        let query = scopes.map(|s| s.begin("gi surfels", encoder));
        let mut pool = self.surfel_pools.remove(view_id);
        pass.record(
            device,
            queue,
            encoder,
            &mut pool,
            &SurfelView {
                depth: &view.depth_sample_view,
                color: &view.color_view,
                render_size: view.render_size,
                size: view.size,
                clip_from_world,
                eye,
                frame,
                world,
                paint: true,
            },
            settings,
        );
        if let Some(pool) = pool {
            self.surfel_pools.insert(view_id, pool);
        }
        if let (Some(scopes), Some(query)) = (scopes, query) {
            scopes.end(encoder, query);
        }
    }
}

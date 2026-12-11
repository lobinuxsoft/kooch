//! Driving the GI surfel pool from a camera's frame (#2149, #2150).

use glam::{Mat4, Vec3};

use kooch_core::resource::Resources;

use crate::gi::{GiSettings, SurfelPaint, SurfelPass, SurfelView};
use crate::meshlet::MeshletDebugMode;

use super::super::ViewId;
use super::super::stage::MeshletRenderStage;

fn paint_of(debug: MeshletDebugMode) -> SurfelPaint {
    match debug {
        MeshletDebugMode::Surfels => SurfelPaint::Surfels,
        MeshletDebugMode::GiIrradiance => SurfelPaint::Irradiance,
        _ => SurfelPaint::Off,
    }
}

impl MeshletRenderStage {
    /// This camera's surfels, between the raster that fills the depth and the shading that reads
    /// their irradiance. Off unless the GI is on or one of its debug views is up: a pool nothing
    /// reads is GPU time spent on nothing.
    #[allow(clippy::too_many_arguments)]
    pub(super) fn record_surfel_update(
        &mut self,
        device: &wgpu::Device,
        queue: &wgpu::Queue,
        encoder: &mut wgpu::CommandEncoder,
        resources: &Resources,
        view_id: ViewId,
        clip_from_world: Mat4,
        eye: Vec3,
        debug: MeshletDebugMode,
        exposure: f32,
    ) {
        let settings = resources.get::<GiSettings>().copied().unwrap_or_default();
        let paint = paint_of(debug);
        if !settings.enabled && paint == SurfelPaint::Off {
            self.surfel_pools.clear();
            self.lights.bind_gi(device, None);
            return;
        }
        profiling::scope!("gi surfels");
        let pass = self
            .surfel_pass
            .get_or_insert_with(|| SurfelPass::new(device));
        let Some(view) = self.views.get(view_id) else {
            return;
        };
        let Some(vbuf64) = view.vbuf64_stage.as_ref() else {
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
        let scopes = resources.get::<kooch_core::gpu::GpuScopes>();
        let query = scopes.map(|s| s.begin("gi surfels", encoder));
        let mut pool = self.surfel_pools.remove(view_id);
        pass.record_update(
            device,
            queue,
            encoder,
            &mut pool,
            &SurfelView {
                depth: &view.depth_sample_view,
                color: &view.color_view,
                radiance: vbuf64.radiance_view(),
                vbuf: vbuf64.vbuf_view(),
                visible: view.cull.visible_meshlets_buffer(),
                instances: self.scene.instance_buffer(),
                render_size: view.render_size,
                size: view.size,
                clip_from_world,
                eye,
                frame,
                world,
                paint,
                ambient: resources
                    .get::<kooch_lighting::AmbientLight>()
                    .copied()
                    .unwrap_or_default(),
                exposure,
            },
            settings,
        );
        if let (Some(scopes), Some(query)) = (scopes, query) {
            scopes.end(encoder, query);
        }
        let irradiance = pool
            .as_ref()
            .filter(|_| settings.enabled)
            .map(|p| p.irradiance());
        self.lights.bind_gi(device, irradiance);
        if let Some(pool) = pool {
            self.surfel_pools.insert(view_id, pool);
        }
    }

    /// The surfels' rays, once the shading has drawn the radiance they read.
    pub(super) fn record_surfel_trace(&self, encoder: &mut wgpu::CommandEncoder, view_id: ViewId) {
        if let (Some(pass), Some(pool)) =
            (self.surfel_pass.as_ref(), self.surfel_pools.get(view_id))
        {
            pass.record_trace(encoder, pool);
        }
    }

    /// The GI debug views, over the final colour: after the shading and after any upscaler cut.
    pub(super) fn record_surfel_paint(
        &self,
        encoder: &mut wgpu::CommandEncoder,
        view_id: ViewId,
        debug: MeshletDebugMode,
    ) {
        if paint_of(debug) == SurfelPaint::Off {
            return;
        }
        if let (Some(pass), Some(pool)) =
            (self.surfel_pass.as_ref(), self.surfel_pools.get(view_id))
        {
            pass.record_paint(encoder, pool);
        }
    }
}

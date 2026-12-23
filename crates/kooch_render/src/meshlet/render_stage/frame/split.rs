//! Driving a camera's split-cascade probes (#2202).

use glam::{Mat4, Vec3};

use kooch_core::resource::Resources;

use crate::gi::{GiSettings, SplitPaint, SplitPass, SplitView};
use crate::meshlet::MeshletDebugMode;

use super::super::ViewId;
use super::super::stage::MeshletRenderStage;

fn paint_of(debug: MeshletDebugMode) -> Option<SplitPaint> {
    match debug {
        MeshletDebugMode::GiProbes => Some(SplitPaint::Probes),
        MeshletDebugMode::GiProbeAge => Some(SplitPaint::Age),
        _ => None,
    }
}

impl MeshletRenderStage {
    /// This camera's probe tables. Only under their debug views while no light reads them.
    #[allow(clippy::too_many_arguments)]
    pub(super) fn record_split_update(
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
        let Some(paint) = paint_of(debug) else {
            self.split_pools.remove(view_id);
            return;
        };
        profiling::scope!("gi probes");
        let settings = resources.get::<GiSettings>().copied().unwrap_or_default();
        let origin = kooch_ecs::hierarchy::WorldOrigin::get(resources);
        let epoch = resources
            .get::<kooch_ecs::SceneManager>()
            .map_or(0, |m| m.epoch());
        let bodies = resources
            .get::<kooch_lighting::Bodies>()
            .map(|b| b.spaces(origin.cell, eye))
            .unwrap_or_default();
        let Some(view) = self.views.get(view_id) else {
            return;
        };
        let pass = self
            .split_pass
            .get_or_insert_with(|| SplitPass::new(device));
        let scopes = resources.get::<kooch_core::gpu::GpuScopes>();
        let query = scopes.map(|s| s.begin("gi probes", encoder));
        let mut pool = self.split_pools.remove(view_id);
        pass.record_update(
            device,
            queue,
            encoder,
            &mut pool,
            &SplitView {
                depth: &view.depth_sample_view,
                color: &view.color_view,
                render_size: view.render_size,
                size: view.size,
                clip_from_world,
                eye,
                world: (epoch, origin.offset()),
                bodies: &bodies,
                paint,
            },
            &settings,
        );
        if let (Some(scopes), Some(query)) = (scopes, query) {
            scopes.end(encoder, query);
        }
        if let Some(pool) = pool {
            self.split_pools.insert(view_id, pool);
        }
    }

    /// The probe views, over the final colour: after the shading and after any upscaler cut.
    pub(super) fn record_split_paint(&self, encoder: &mut wgpu::CommandEncoder, view_id: ViewId) {
        if let (Some(pass), Some(pool), Some(view)) = (
            self.split_pass.as_ref(),
            self.split_pools.get(view_id),
            self.views.get(view_id),
        ) {
            pass.record_paint(encoder, pool, view.render_size);
        }
    }

    /// After the frame's submit: maps the counters' copy and steers the levels by the last read.
    pub(super) fn note_split_counts(
        &mut self,
        view_id: ViewId,
        scopes: Option<&kooch_core::gpu::GpuScopes>,
    ) {
        if let Some(pool) = self.split_pools.get_mut(view_id) {
            pool.note_counts(scopes);
        }
    }
}

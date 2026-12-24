//! Driving a camera's split-cascade probes (#2202).

use glam::{Mat4, Vec3};

use kooch_core::resource::Resources;

use crate::gi::{
    GiSettings, HardwareRays, RAYS_SCREEN, RayScene, SceneRays, SplitGeometry, SplitPaint,
    SplitPass, SplitView,
};
use crate::meshlet::MeshletDebugMode;

use super::super::ViewId;
use super::super::stage::MeshletRenderStage;
use super::surfels::{pages_of, sun_of};

fn paint_of(debug: MeshletDebugMode) -> Option<SplitPaint> {
    match debug {
        MeshletDebugMode::GiProbes => Some(SplitPaint::Probes),
        MeshletDebugMode::GiProbeAge => Some(SplitPaint::Age),
        MeshletDebugMode::GiProbeLight => Some(SplitPaint::Light),
        MeshletDebugMode::GiProbeCells => Some(SplitPaint::Cells),
        _ => None,
    }
}

/// Whether the probes run this frame: they light it, or a view of theirs is up.
pub(super) fn runs(settings: &GiSettings, debug: MeshletDebugMode) -> bool {
    settings.probes_light() || paint_of(debug).is_some()
}

impl MeshletRenderStage {
    /// This camera's probes, their rays and the irradiance the shading reads from them.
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
        exposure: f32,
        meshlets: &wgpu::BindGroup,
    ) {
        let settings = resources.get::<GiSettings>().copied().unwrap_or_default();
        if !runs(&settings, debug) {
            self.split_pools.remove(view_id);
            return;
        }
        profiling::scope!("gi probes");
        let origin = kooch_ecs::hierarchy::WorldOrigin::get(resources);
        let epoch = resources
            .get::<kooch_ecs::SceneManager>()
            .map_or(0, |m| m.epoch());
        let bodies = resources
            .get::<kooch_lighting::Bodies>()
            .map(|b| b.spaces(origin.cell, eye))
            .unwrap_or_default();
        let hardware = settings.ray_provider != RAYS_SCREEN && crate::gi::hardware_rays(device);
        // The surfels built the scene already this frame when they run.
        if hardware && !super::surfels::runs(&settings, debug) {
            self.surfel_rays
                .get_or_insert_with(|| SceneRays::new(device))
                .record(
                    device,
                    encoder,
                    self.pipeline.pool(),
                    self.slots.rows(),
                    self.slots.reserved_len() as usize,
                );
        }
        let rays = self
            .surfel_rays
            .as_ref()
            .filter(|_| hardware)
            .map(|scene| HardwareRays { tlas: scene.tlas() });
        if self
            .split_pass
            .as_ref()
            .is_some_and(|p| p.hardware() != hardware)
        {
            self.split_pass = None;
        }
        let Some(view) = self.views.get(view_id) else {
            return;
        };
        let materials = resources.get::<crate::material::MaterialPipeline>();
        let terrain = resources
            .get::<crate::meshlet::GpuMeshes>()
            .and_then(|m| m.field().cloned());
        let field = resources.get::<crate::gi::GiField>();
        let Some(vbuf64) = view.vbuf64_stage.as_ref() else {
            return;
        };
        let sky = vbuf64.atmosphere_sky();
        let view = SplitView {
            depth: &view.depth_sample_view,
            geometry: SplitGeometry {
                vbuf: vbuf64.vbuf_view(),
                visible: view.cull.visible_meshlets_buffer(),
                pool: meshlets,
            },
            color: &view.color_view,
            render_size: view.render_size,
            size: view.size,
            clip_from_world,
            eye,
            world: (epoch, origin.offset()),
            bodies: &bodies,
            paint: paint_of(debug),
            ambient: resources
                .get::<kooch_lighting::AmbientLight>()
                .copied()
                .unwrap_or_default(),
            sky: sky.as_ref(),
            sun: self.light_frame.as_ref().and_then(|(_, f)| sun_of(f)),
            lamps: self.light_frame.as_ref().map_or(&[], |(_, f)| {
                let l = f.lights();
                l.lights.get(l.directional_count as usize..).unwrap_or(&[])
            }),
            exposure,
            scene: RayScene {
                instances: self.scene.instance_buffer(),
                rays,
                materials: materials.as_ref().map(|m| m.pool().buffer()),
                terrain: terrain.as_ref(),
                field,
                pages: pages_of(&self.page_raster, &self.page_marker, resources, view_id),
            },
        };
        let pass = self
            .split_pass
            .get_or_insert_with(|| SplitPass::new(device, hardware));
        let mut pool = self.split_pools.remove(view_id);
        let scopes = resources.get::<kooch_core::gpu::GpuScopes>();
        let query = scopes.map(|s| s.begin("gi probe normals", encoder));
        pass.record_normals(device, queue, encoder, &mut pool, &view, &settings);
        if let (Some(scopes), Some(query)) = (scopes, query) {
            scopes.end(encoder, query);
        }
        if let Some(pool) = pool.as_mut() {
            let query = scopes.map(|s| s.begin("gi probes", encoder));
            pass.record_table(device, queue, encoder, pool, &view, &settings);
            if let (Some(scopes), Some(query)) = (scopes, query) {
                scopes.end(encoder, query);
            }
            let query = scopes.map(|s| s.begin("gi probe rays", encoder));
            pass.record_rays(encoder, pool);
            if let (Some(scopes), Some(query)) = (scopes, query) {
                scopes.end(encoder, query);
            }
            let query = scopes.map(|s| s.begin("gi probe merge", encoder));
            pass.record_merge(encoder, pool);
            if let (Some(scopes), Some(query)) = (scopes, query) {
                scopes.end(encoder, query);
            }
        }
        if settings.probes_light() {
            self.lights
                .bind_gi(device, pool.as_ref().map(|p| p.irradiance()));
        }
        if let Some(pool) = pool {
            self.split_pools.insert(view_id, pool);
        }
    }

    /// The probe views, over the final colour: after the shading and after any upscaler cut.
    pub(super) fn record_split_paint(
        &self,
        encoder: &mut wgpu::CommandEncoder,
        view_id: ViewId,
        debug: MeshletDebugMode,
    ) {
        if paint_of(debug).is_none() {
            return;
        }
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

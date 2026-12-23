//! Driving the GI surfel pool from a camera's frame (#2149, #2150).

use glam::{Mat4, Vec3};

use kooch_core::resource::Resources;

use crate::gi::{
    FAR_STAGE, GiBudget, GiSettings, HardwareRays, RAYS_SCREEN, RAYS_STAGE, RayScene, SCENE_STAGE,
    SceneRays, SurfelPaint, SurfelPass, SurfelView,
};
use crate::meshlet::MeshletDebugMode;

use super::super::ViewId;
use super::super::stage::MeshletRenderStage;

fn paint_of(debug: MeshletDebugMode) -> SurfelPaint {
    match debug {
        MeshletDebugMode::Surfels => SurfelPaint::Surfels,
        MeshletDebugMode::GiIrradiance => SurfelPaint::Irradiance,
        MeshletDebugMode::GiRays => SurfelPaint::Rays,
        MeshletDebugMode::GiSurfelAge => SurfelPaint::Age,
        MeshletDebugMode::GiCascades => SurfelPaint::Cascades,
        _ => SurfelPaint::Off,
    }
}

/// Whether the surfels run this frame: they light it, or a view of theirs is up.
pub(super) fn runs(settings: &GiSettings, debug: MeshletDebugMode) -> bool {
    settings.surfels_light() || paint_of(debug) != SurfelPaint::Off
}

/// The casting sun's direction and its colour times its intensity, as the shading lights with it.
pub(super) fn sun_of(frame: &kooch_lighting::LightFrame) -> Option<(Vec3, Vec3)> {
    let sun = frame.sun()?;
    let lights = frame.lights();
    lights
        .lights
        .iter()
        .take(lights.directional_count as usize)
        .find(|l| Vec3::from(l.direction).abs_diff_eq(sun, 1e-5))
        .map(|l| (sun, Vec3::from(l.color) * l.intensity))
}

/// What `bind_page_shadows` hands the shading, so a ray's hit is shadowed as the screen is.
pub(super) fn pages_of<'a>(
    raster: &'a Option<crate::shadow::pages::raster::PageRasterizer>,
    marker: &'a Option<crate::shadow::pages::mark::PageMarker>,
    resources: &Resources,
    view_id: ViewId,
) -> Option<crate::gi::SurfelPages<'a>> {
    let (Some(raster), Some(marker)) = (raster, marker) else {
        return None;
    };
    super::pages::page_settings(resources)
        .enabled
        .then(|| crate::gi::SurfelPages {
            uniform: raster.uniform_buffer(),
            span: raster.uniform_span(super::pages::page_view_index(view_id)),
            slots: marker.pool().slots(),
            atlas: raster.atlas(),
        })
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
        if !runs(&settings, debug) {
            self.surfel_pools.clear();
            self.gi_budgets.clear();
            // The probes trace the same scene, and build it themselves when they need it.
            if !super::split::runs(&settings, debug) {
                self.surfel_rays = None;
            }
            if !settings.probes_light() {
                self.lights.bind_gi(device, None);
            }
            return;
        }
        profiling::scope!("gi surfels");
        if !self.gi_budgets.contains_key(view_id) {
            self.gi_budgets
                .insert(view_id, crate::gi::GiBudget::new(device, queue));
        }
        let mut budget = self.gi_budgets.get_mut(view_id);
        if let Some(budget) = budget.as_deref_mut() {
            budget.begin([settings.rays_ms, settings.far_ms]);
        }
        let steered = GiSettings {
            ray_budget: budget
                .as_deref()
                .map_or(settings.ray_budget, |b| b.ray_budget(settings.ray_budget)),
            ..settings
        };
        let hardware = settings.ray_provider != RAYS_SCREEN && crate::gi::hardware_rays(device);
        if self
            .surfel_pass
            .as_ref()
            .is_some_and(|p| p.hardware() != hardware)
        {
            self.surfel_pass = None;
        }
        let pass = self
            .surfel_pass
            .get_or_insert_with(|| SurfelPass::new(device, hardware));
        // Timed with or without hardware rays, as the far stage: a frame resolves whole or not at all.
        if let Some(budget) = budget.as_deref() {
            budget.start(encoder, SCENE_STAGE);
        }
        if hardware {
            self.surfel_rays
                .get_or_insert_with(|| SceneRays::new(device))
                .record(
                    device,
                    encoder,
                    self.pipeline.pool(),
                    self.slots.rows(),
                    self.slots.reserved_len() as usize,
                );
        } else {
            self.surfel_rays = None;
        }
        if let Some(budget) = budget.as_deref_mut() {
            budget.end(encoder, SCENE_STAGE);
        }
        let materials = resources.get::<crate::material::MaterialPipeline>();
        let rays = self
            .surfel_rays
            .as_ref()
            .map(|scene| HardwareRays { tlas: scene.tlas() });
        let terrain = resources
            .get::<crate::meshlet::GpuMeshes>()
            .and_then(|m| m.field().cloned());
        let field = resources.get::<crate::gi::GiField>();
        let far = resources.get::<crate::gi::GiFar>();
        let sun = self.light_frame.as_ref().and_then(|(_, f)| sun_of(f));
        // Timed with or without a planet: the resolve reads only a frame that wrote both stages.
        if let Some(budget) = budget.as_deref() {
            budget.start(encoder, FAR_STAGE);
        }
        if let Some(far) = far.as_deref() {
            let levels = budget.as_deref_mut().map_or(1, GiBudget::far_levels);
            let pass = self
                .far_pass
                .get_or_insert_with(|| crate::gi::FarPass::new(device));
            for _ in 0..levels {
                pass.record(
                    device,
                    queue,
                    encoder,
                    far,
                    sun.map(|(d, _)| d),
                    settings.far_albedo,
                );
            }
        }
        if let Some(budget) = budget {
            budget.end(encoder, FAR_STAGE);
        }
        let pages = pages_of(&self.page_raster, &self.page_marker, resources, view_id);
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
        let sky = vbuf64.atmosphere_sky();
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
                albedo: vbuf64.albedo_view(),
                vbuf: vbuf64.vbuf_view(),
                visible: view.cull.visible_meshlets_buffer(),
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
                sun,
                body: resources.get::<kooch_lighting::Bodies>().and_then(|b| {
                    b.nearest(kooch_ecs::hierarchy::WorldOrigin::get(resources).cell, eye)
                }),
                scene: RayScene {
                    instances: self.scene.instance_buffer(),
                    rays,
                    materials: materials.as_ref().map(|m| m.pool().buffer()),
                    terrain: terrain.as_ref(),
                    field: field.as_deref(),
                    pages,
                },
                far: far.as_deref(),
                sky: sky.as_ref(),
            },
            steered,
        );
        if let (Some(scopes), Some(query)) = (scopes, query) {
            scopes.end(encoder, query);
        }
        let irradiance = pool
            .as_ref()
            .filter(|_| settings.surfels_light())
            .map(|p| p.irradiance());
        // The probes bind their own, after this.
        if !settings.probes_light() {
            self.lights.bind_gi(device, irradiance);
        }
        if let Some(pool) = pool {
            self.surfel_pools.insert(view_id, pool);
        }
    }

    /// The surfels' rays, once the shading has drawn the albedo they learn (#2158).
    /// The rays, and with a capture listening, a copy of who asked for them.
    pub(super) fn record_surfel_trace(
        &mut self,
        encoder: &mut wgpu::CommandEncoder,
        view_id: ViewId,
        noted: bool,
    ) {
        if let Some(budget) = self.gi_budgets.get(view_id) {
            budget.start(encoder, RAYS_STAGE);
        }
        if let (Some(pass), Some(pool)) = (
            self.surfel_pass.as_ref(),
            self.surfel_pools.get_mut(view_id),
        ) {
            pass.record_trace(encoder, pool);
        }
        if let Some(budget) = self.gi_budgets.get_mut(view_id) {
            budget.end(encoder, RAYS_STAGE);
        }
        // After the timer's end: the copy is the capture's, not the rays' cost.
        if let (true, Some(pool)) = (noted, self.surfel_pools.get_mut(view_id)) {
            pool.copy_requests(encoder);
        }
    }

    /// After the frame's submit: maps the requester copy and notes the last counts read.
    pub(super) fn note_surfel_requests(
        &mut self,
        view_id: ViewId,
        scopes: &kooch_core::gpu::GpuScopes,
    ) {
        if let Some(pool) = self.surfel_pools.get_mut(view_id) {
            pool.note_requests(scopes);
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

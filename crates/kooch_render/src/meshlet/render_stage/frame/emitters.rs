//! The lights of the meshes marked `emits_light` (#2208).

use kooch_core::resource::Resources;
use kooch_lighting::{Exposure, GpuLight, LightFrame};

use super::super::stage::MeshletRenderStage;

impl MeshletRenderStage {
    /// The frame's lights: the scene's, then one for each marked mesh whose material glows.
    pub(super) fn frame_lights(&self, resources: &Resources) -> LightFrame {
        let mut frame = LightFrame::extract(resources);
        let Some(materials) = resources.get::<crate::material::MaterialPipeline>() else {
            return frame;
        };
        let exposure = resources
            .get::<Exposure>()
            .copied()
            .unwrap_or_default()
            .multiplier()
            .clamp(1e-9, 1e9);
        // Only the pages can leave the mesh out of its own light's shadow.
        let casts = super::pages::page_settings(resources).enabled;
        let pool = self.pipeline.pool();
        crate::meshlet::for_each_drawn(resources, |key, renderer, matrix| {
            if !renderer.emits_light || !renderer.visible || renderer.layer_mask() == 0 {
                return;
            }
            let glow = materials.slot_glow(materials.lookup_or_fallback(renderer.material));
            let Some(mesh) = renderer.mesh.and_then(|guid| self.pipeline.lookup(guid)) else {
                return;
            };
            let area = pool.world_area(mesh.mesh_id, *matrix);
            if !(glow.max_element() > 0.0) || !(area > 0.0) {
                return;
            }
            let bounds = pool
                .mesh_bounds
                .get(mesh.mesh_id as usize)
                .copied()
                .unwrap_or_default();
            let (centre, _) = bounds.transformed(*matrix);
            let radius = (area / (4.0 * std::f32::consts::PI)).sqrt();
            let source = crate::meshlet::system::tint(key);
            let light = GpuLight::emitter(centre, radius, glow, exposure, source);
            frame.push_emitter(key.0, light, casts);
        });
        frame
    }
}

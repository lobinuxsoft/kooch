//! Driving the short-range occlusion (#2162) from a camera's frame.

use glam::{Mat4, Vec3};

use kooch_core::resource::Resources;

use crate::ao::{AoPass, AoSettings};
use crate::meshlet::MeshletDebugMode;

use super::super::ViewId;
use super::super::stage::MeshletRenderStage;

impl MeshletRenderStage {
    /// Traces this view's occlusion and binds it for the shading; binds "open" when it is off.
    #[allow(clippy::too_many_arguments)]
    pub(super) fn record_ao(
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
        let settings = resources.get::<AoSettings>().copied().unwrap_or_default();
        // The debug view shows it even while the setting is off, so it can be tuned before enabling.
        if !settings.enabled && debug != MeshletDebugMode::AmbientOcclusion {
            self.ao_targets.clear();
            self.lights.bind_ao(device, None);
            return;
        }
        let Some(view) = self.views.get(view_id) else {
            return;
        };
        profiling::scope!("ao");
        let pass = self
            .ao_pass
            .get_or_insert_with(|| AoPass::new(device, queue));
        let mut targets = self.ao_targets.remove(view_id);
        let radiance = view.vbuf64_stage.as_ref().map(|v| v.last_radiance());
        pass.record(
            device,
            queue,
            encoder,
            &mut targets,
            &view.depth_sample_view,
            radiance,
            view.render_size,
            clip_from_world,
            eye,
            &settings,
        );
        if let Some(targets) = targets {
            self.lights.bind_ao(device, Some(targets.occlusion()));
            self.ao_targets.insert(view_id, targets);
        }
    }
}

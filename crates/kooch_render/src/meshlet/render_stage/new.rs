use super::super::DEFAULT_MAX_TRIANGLES;
use super::super::deferred::MeshletDeferredShader;
use super::super::dispatcher::{MeshletCull, MeshletCullPipelines};
use super::super::gpu_meshlet::meshlet_bind_group_layout;
use super::super::gpu_timers::MeshletGpuTimers;
use super::super::scene::MeshletScene;
use super::super::system::MeshletPipeline;
use super::super::vis_buffer::MeshletVisRasterizer;
use super::config::MeshletRenderStageConfig;
use super::stage::MeshletRenderStage;
use super::stage::ViewId;
use crate::hi_z::HiZ;

impl MeshletRenderStage {
    pub fn new(device: &wgpu::Device, config: MeshletRenderStageConfig) -> Self {
        let MeshletRenderStageConfig {
            size,
            instance_capacity,
            meshlet_capacity,
            vbuf64,
            debug_caps,
        } = config;
        assert!(
            size.0 > 0 && size.1 > 0,
            "MeshletRenderStage size must be > 0"
        );
        assert!(
            instance_capacity > 0,
            "MeshletRenderStage instance_capacity must be > 0"
        );

        let meshlet_bgl = meshlet_bind_group_layout(device);

        // Pipelines are shared by every view; only the buffers below
        // are per view (#592).
        let cull_pipelines = MeshletCullPipelines::new(device);
        let scene = MeshletScene::new(device, instance_capacity);
        let rasterizer = MeshletVisRasterizer::new(
            device,
            Some(wgpu::TextureFormat::Depth32Float),
            cull_pipelines.meshlet_bind_group_layout(),
            None,
        );
        let deferred =
            MeshletDeferredShader::new(device, cull_pipelines.meshlet_bind_group_layout());

        // Everything per view lives together — see `view_targets` for
        // why the boundary is drawn here rather than at the fields.
        let mut views = slotmap::SlotMap::with_key();
        let primary = views.insert(super::view_targets::MeshletView::new(
            device,
            size,
            // Nothing has selected a technique yet, so a fresh view
            // renders at its panel's size.
            size,
            debug_caps,
            vbuf64,
            cull_pipelines.meshlet_bind_group_layout(),
            meshlet_capacity,
            DEFAULT_MAX_TRIANGLES as u32,
        ));

        let masked = crate::meshlet::MaskedRaster::new(
            device,
            match vbuf64.is_supported() {
                true => crate::meshlet::MaskedTarget::R64,
                false => crate::meshlet::MaskedTarget::R32,
            },
            cull_pipelines.meshlet_bind_group_layout(),
            wgpu::TextureFormat::Depth32Float,
        );

        // Reject-reason overlay (#454.4). Same atomic gate as the density texture above — both ride
        // the `MeshletDebugCaps::supports_texture_atomic` baseline split.
        let reject_overlay = if debug_caps.supports_texture_atomic() {
            Some(super::super::reject_overlay::MeshletRejectOverlay::new(
                device,
                &cull_pipelines,
            ))
        } else {
            None
        };

        Self {
            pipeline: MeshletPipeline::new(),
            scene,
            cull_pipelines,
            rasterizer,
            deferred,
            lights: kooch_lighting::GpuLights::new(device),
            light_frame: None,
            page_masks: None,
            // Built on the first frame that finds the environment
            // variable set; see the field's doc.
            page_marker: None,
            surfel_pass: None,
            far_pass: None,
            surfel_pools: slotmap::SecondaryMap::new(),
            split_pass: None,
            split_pools: slotmap::SecondaryMap::new(),
            gi_budgets: slotmap::SecondaryMap::new(),
            surfel_rays: None,
            ao_pass: None,
            ao_targets: slotmap::SecondaryMap::new(),
            lamp_pace: Default::default(),
            page_marking_last: None,
            page_marking_logged: Vec::new(),
            page_raster: None,
            page_raster_last: None,
            page_raster_logged: Vec::new(),
            page_pool_config: None,
            page_clipmap: None,
            page_casters: None,
            page_epoch: None,
            // Allocated on the first frame that finds a sun; see the
            // field's doc for why not here.
            shadows: None,
            shadow_alloc: Default::default(),
            point_shadows_over_budget: false,
            point_shadow_holders: Vec::new(),
            upscale_technique: crate::quality::UpscaleTechnique::None,
            render_scale: 100,
            casters: Default::default(),
            moved_casters: (None, [0; 2]),
            forward_list: Default::default(),
            shadow_alpha: crate::shadow::ShadowAlpha::new(device),
            masked,
            slots: Default::default(),
            cull_meshlets: 1,
            kept: Default::default(),
            region: Default::default(),
            point_cube_cache: Vec::new(),
            gpu_pool: None,
            pool_binding: None,
            pool_dirty: false,
            unresolved: std::collections::HashSet::new(),
            meshlet_bgl,
            views,
            primary,
            config,
            reject_overlay,
            stage_counters: super::super::stage_counters::MeshletStageCounters::new(
                device,
                "meshlet_stage_counters",
            ),
            instance_capacity,
            // GPU timers default to disabled — tests don't pay for them, and the editor / game
            // runtime opts in via [`Self::enable_gpu_timers`] at startup once the queue and adapter
            // are available.
            gpu_timers: MeshletGpuTimers::new_disabled_for_default(),
            frames_recorded: 0,
            pick: None,
            pick_at: None,
            picked: None,
            frame_bind_groups: [Vec::new(), Vec::new(), Vec::new()],
            frame_bind_groups_index: 0,
        }
    }

    /// Swaps the current Hi-Z pyramid into the `prev` slot. The SPD-backed orchestrator follow-up
    /// (#486) will call this at end of frame so the next frame's pass A reads the pyramid this
    /// frame just built. No-op when pyramids haven't been allocated yet.
    #[allow(dead_code)]
    pub(super) fn swap_hi_z_pyramids(&mut self) {
        let view = &mut self.views[self.primary];
        std::mem::swap(&mut view.hiz_prev, &mut view.hiz_curr);
    }

    /// Read-only access to the pyramid pass B samples (= the one
    /// rebuilt from this frame's depth between cull A and cull B).
    /// `None` until the SPD orchestrator (#486) allocates them.
    pub fn hi_z_curr(&self) -> Option<&HiZ> {
        self.views[self.primary].hiz_curr.as_ref()
    }

    /// What this stage holds on the device, summed from the owners rather than counted by them.
    ///
    /// 🔴 A sum, not a running total. Every `add` / `sub` pair this replaced was a chance to
    /// report a growth and forget the shrink, which is exactly how the figure came to miss
    /// 128 MiB of shadow pages (#1586).
    ///
    /// ⚠️ Does not reach into `Vbuf64Stage`: its upscalers, TAA history and half-rate targets each
    /// own their own, and none of them answers yet.
    pub fn device_bytes(&self) -> u64 {
        let views: u64 = self.views.iter().map(|(_, view)| view.device_bytes()).sum();
        views
            + self.scene.device_bytes()
            + self
                .gpu_pool
                .as_ref()
                .map_or(0, crate::meshlet::GpuGlobalMeshPool::bytes)
            + self.shadows.as_ref().map_or(0, |pass| pass.atlas_bytes())
            + self
                .page_marker
                .as_ref()
                .map_or(0, |marker| marker.device_bytes())
            + self
                .page_raster
                .as_ref()
                .map_or(0, |raster| raster.device_bytes())
    }

    /// Activates the GPU frame timer (#463.4). Call this once at startup from the editor / game
    /// runtime, passing the engine's [`GpuContext`](kooch_core::gpu::GpuContext) device + queue +
    /// adapter.
    pub fn enable_gpu_timers(
        &mut self,
        device: &wgpu::Device,
        queue: &wgpu::Queue,
        adapter: &wgpu::Adapter,
    ) {
        // 3 stages per frame so the per-pass HUD (#252) can split the timer into cull / raster /
        // post on the R64 path and pass A / Hi-Z build / pass B on the 2-pass path.
        self.gpu_timers = MeshletGpuTimers::new_with_stages(device, queue, adapter, 3);
    }

    /// Most recent GPU frame time in milliseconds, or `None` if the
    /// adapter does not expose `TIMESTAMP_QUERY` or the first
    /// readback hasn't completed yet.
    pub fn gpu_frame_ms(&self) -> Option<f32> {
        self.gpu_timers.last_frame_ms()
    }

    /// The point-light cube array, for the same reason as the atlas above: a test that reads the
    /// map answers "is the occluder in there" without going through the sampling path, the filter,
    /// the bias and a surface shader — four places a picture can lie.
    pub fn shadow_cubes_texture(&self) -> Option<&wgpu::Texture> {
        self.shadows.as_ref().map(|s| s.cubes_texture())
    }

    pub fn pipeline(&self) -> &MeshletPipeline {
        &self.pipeline
    }

    /// Read-only access to the cull dispatcher. Mainly here so integration tests can read back
    /// `visible_count` / `culled_count` to verify the Hi-Z 2-pass cull behaviour (#445)
    /// frame-to-frame.
    pub fn cull(&self) -> &MeshletCull {
        &self.views[self.primary].cull
    }

    pub fn color_view(&self) -> &wgpu::TextureView {
        &self.views[self.primary].color_view
    }

    pub fn vbuf_view(&self) -> &wgpu::TextureView {
        &self.views[self.primary].vbuf_view
    }

    /// Per-pixel triangle-density accumulator (#454). `Some` only when the construction-time
    /// `MeshletDebugCaps.supports_texture_atomic` was true.
    pub fn triangle_density_view(&self) -> Option<&wgpu::TextureView> {
        self.views[self.primary].triangle_density_view.as_ref()
    }

    /// Backing texture for [`Self::triangle_density_view`]. Exposed so
    /// the per-frame orchestrator can clear it (`COPY_DST` / compute
    /// reset) before the raster passes that accumulate into it.
    pub fn triangle_density_texture(&self) -> Option<&wgpu::Texture> {
        self.views[self.primary].triangle_density_texture.as_ref()
    }

    /// Underlying color texture (Rgba8Unorm). Exposed so callers can
    /// copy it out for readback or composite it onto another target.
    pub fn color_texture(&self) -> &wgpu::Texture {
        &self.views[self.primary].color_texture
    }

    /// The primary view's motion vectors (#481), when it runs the R64
    /// path. `None` on the fallback, which has no vbuf to reconstruct
    /// from.
    pub fn motion_vector_texture(&self) -> Option<&wgpu::Texture> {
        self.views[self.primary]
            .vbuf64_stage
            .as_ref()
            .map(|stage| stage.motion_vector_texture())
    }

    /// The primary view's most recent temporal resolve (#481), for a
    /// test to read back. `None` on the R32 fallback.
    pub fn resolved_texture(&self) -> Option<&wgpu::Texture> {
        self.views[self.primary]
            .vbuf64_stage
            .as_ref()
            .map(|stage| stage.resolved_texture())
    }

    /// Switches temporal anti-aliasing on or off across every view (#481), which is also what
    /// switches the sub-pixel jitter.
    pub fn set_temporal_aa(&mut self, on: bool) -> usize {
        let mut switched = 0;
        for (_, view) in self.views.iter_mut() {
            if let Some(stage) = view.vbuf64_stage.as_mut() {
                stage.set_temporal_aa(on);
                switched += 1;
            }
        }
        switched
    }

    /// Selects the temporal technique on every view that has the R64
    /// stage, and returns how many took it (#536).
    pub fn set_upscale(&mut self, technique: crate::quality::UpscaleTechnique) -> usize {
        self.upscale_technique = technique;
        let mut applied = 0;
        for (_, view) in self.views.iter_mut() {
            if let Some(stage) = view.vbuf64_stage.as_mut() {
                stage.set_upscale(technique);
                applied += 1;
            }
        }
        applied
    }

    /// How hard RCAS sharpens the finished image on every view that has
    /// the R64 stage, 0..=100 (#481 step 5). Returns how many took it.
    pub fn set_sharpening(&mut self, percent: u32) -> usize {
        let mut applied = 0;
        for (_, view) in self.views.iter_mut() {
            if let Some(stage) = view.vbuf64_stage.as_mut() {
                stage.set_sharpening(percent);
                applied += 1;
            }
        }
        applied
    }

    /// How much smaller than its panel each view renders, 1..=100.
    pub fn set_render_scale(&mut self, scale: u32) {
        self.render_scale = scale.clamp(1, 100);
    }

    /// Whether any view shades in compute.
    fn compute_shading_active(&self) -> bool {
        self.views
            .iter()
            .filter_map(|(_, view)| view.vbuf64_stage.as_ref())
            .any(|stage| stage.compute_shading())
    }

    /// What a fragment coordinate is multiplied by to find its froxel.
    pub fn cluster_tile_factors(&self) -> glam::Vec2 {
        self.lights.clusters().grid().tile_factors
    }

    /// What a view of `output` renders at, under the current technique.
    pub(super) fn render_size_for(&self, output: (u32, u32)) -> (u32, u32) {
        // 🔴 The fragment path renders at the window's size whatever the settings say.
        if !self.compute_shading_active() {
            return output;
        }
        // 🔴 DLSS picks its own, and the engine's arithmetic does not get a vote (#536). NGX's
        // MINIMUM render resolution is its optimal — it will not reconstruct from fewer pixels than
        // the mode asks for — so a percentage that rounds a pixel low is refused outright.
        if self.upscale_technique == crate::quality::UpscaleTechnique::Dlss {
            if let Some(size) = self.dlss_render_size(output) {
                return size;
            }
            // Unusable: no vendor upscaler, so nothing will enlarge the frame and it has to be
            // rendered at the output's own size. The resolve that runs instead is the engine's TAA,
            // which antialiases and does not reconstruct.
            if self.dlss_unusable() {
                return output;
            }
        }
        self.upscale_technique
            .render_size(output, self.render_scale)
    }

    /// What DLSS wants a view of `output` rendered at, asked of the
    /// views because that is where its per-camera context lives.
    fn dlss_render_size(&self, output: (u32, u32)) -> Option<(u32, u32)> {
        self.views
            .iter()
            .find_map(|(_, view)| view.vbuf64_stage.as_ref()?.dlss_render_size(output))
    }

    /// Whether every view that could run DLSS has given up on it.
    fn dlss_unusable(&self) -> bool {
        self.views.iter().any(|(_, view)| {
            view.vbuf64_stage
                .as_ref()
                .is_some_and(|s| s.dlss_unusable())
        })
    }

    /// The lens both the cull and SGSR 2's edge mask are derived from.
    pub fn set_camera_lens(&mut self, fov_y_rad: f32, aspect: f32, near: f32) -> usize {
        let mut applied = 0;
        for (_, view) in self.views.iter_mut() {
            if let Some(stage) = view.vbuf64_stage.as_mut() {
                stage.set_camera_lens(fov_y_rad, aspect, near);
                applied += 1;
            }
        }
        applied
    }

    /// Switches every view between the fragment shading path and the compute one (#824), overriding
    /// `KOOCH_COMPUTE_SHADING`.
    pub fn set_compute_shading(&mut self, on: bool) -> usize {
        let mut switched = 0;
        for (_, view) in self.views.iter_mut() {
            if let Some(stage) = view.vbuf64_stage.as_mut() {
                stage.set_compute_shading(on);
                switched += 1;
            }
        }
        switched
    }

    /// How many pixels share one shaded sample (#825), across every view.
    pub fn set_shading_rate(&mut self, rate: crate::meshlet::ShadingRate) -> usize {
        let mut switched = 0;
        for (_, view) in self.views.iter_mut() {
            if let Some(stage) = view.vbuf64_stage.as_mut()
                && stage.set_shading_rate(rate)
            {
                switched += 1;
            }
        }
        switched
    }

    /// The primary view's current shading rate (#825). `Full` when the
    /// view has no R64 stage, which is the rate it renders at.
    pub fn shading_rate(&self) -> crate::meshlet::ShadingRate {
        self.views[self.primary]
            .vbuf64_stage
            .as_ref()
            .map(|s| s.shading_rate())
            .unwrap_or_default()
    }

    pub fn vbuf_texture(&self) -> &wgpu::Texture {
        &self.views[self.primary].vbuf_texture
    }

    /// The stage's depth, as something a shader can read.
    pub fn depth_sample_view(&self) -> &wgpu::TextureView {
        &self.views[self.primary].depth_sample_view
    }

    pub fn depth_texture(&self) -> &wgpu::Texture {
        &self.views[self.primary].depth_texture
    }

    pub fn size(&self) -> (u32, u32) {
        self.views[self.primary].size
    }

    pub fn instance_capacity(&self) -> u32 {
        self.instance_capacity
    }

    /// This stage's primary view — the one the single-view accessors
    /// read.
    pub fn primary_view(&self) -> ViewId {
        self.primary
    }

    /// Adds a view at `size` and returns its handle.
    pub fn create_view(&mut self, device: &wgpu::Device, size: (u32, u32)) -> ViewId {
        let render_size = self.render_size_for(size);
        self.views.insert(super::view_targets::MeshletView::new(
            device,
            size,
            render_size,
            self.config.debug_caps,
            self.config.vbuf64,
            self.cull_pipelines.meshlet_bind_group_layout(),
            self.config.meshlet_capacity,
            DEFAULT_MAX_TRIANGLES as u32,
        ))
    }

    /// Drops a view and its attachments. The primary is refused: the single-view accessors read it,
    /// and a stage without one is not a stage.
    pub fn remove_view(&mut self, id: ViewId) -> bool {
        if id == self.primary {
            return false;
        }
        self.surfel_pools.remove(id);
        self.split_pools.remove(id);
        self.gi_budgets.remove(id);
        self.ao_targets.remove(id);
        self.views.remove(id).is_some()
    }

    /// Number of live views, primary included.
    pub fn view_count(&self) -> usize {
        self.views.len()
    }

    /// Colour target of `id`, or `None` if the handle is stale.
    pub fn view_color_view(&self, id: ViewId) -> Option<&wgpu::TextureView> {
        self.views.get(id).map(|v| &v.color_view)
    }

    /// Sampleable depth of `id`, or `None` if the handle is stale.
    pub fn view_depth_sample(&self, id: ViewId) -> Option<&wgpu::TextureView> {
        self.views.get(id).map(|v| &v.depth_sample_view)
    }

    /// Colour TEXTURE of `id`, or `None` if the handle is stale.
    pub fn view_color_texture(&self, id: ViewId) -> Option<&wgpu::Texture> {
        self.views.get(id).map(|v| &v.color_texture)
    }

    /// Size of `id`, or `None` if the handle is stale.
    pub fn view_size(&self, id: ViewId) -> Option<(u32, u32)> {
        self.views.get(id).map(|v| v.size)
    }

    /// Cull buffers of `id`, or `None` if the handle is stale. Each
    /// view owns a set — sharing them is what makes two overlapping
    /// viewports cull each other's geometry away.
    pub fn view_cull(&self, id: ViewId) -> Option<&MeshletCull> {
        self.views.get(id).map(|v| &v.cull)
    }
}

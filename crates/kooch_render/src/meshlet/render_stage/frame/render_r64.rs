//! Atomic R64 visibility-buffer path (#493) — single-pass cull → R64 winner-takes-all raster →
//! deferred shade. Routed by [`MeshletRenderStage::render`] when `vbuf64_stage` is `Some`.

use glam::{Mat4, Vec3};

use kooch_core::resource::Resources;

use crate::meshlet::cull::CullParams;
use crate::meshlet::debug::MeshletDebugMode;
use crate::meshlet::scene::SceneCullParams;

use super::super::{MeshletRenderStage, MeshletRenderStats, ViewId};

impl MeshletRenderStage {
    /// Atomic R64 vbuf path. Same observable contract as the legacy path: 4 logical passes (cull +
    /// clear + raster + shade).
    #[allow(clippy::too_many_arguments)]
    pub(super) fn render_path_r64(
        &mut self,
        view_id: ViewId,
        device: &wgpu::Device,
        queue: &wgpu::Queue,
        mut encoder: wgpu::CommandEncoder,
        resources: &Resources,
        view_proj: Mat4,
        // The camera's own matrix, before the sub-pixel jitter (#481).
        // Equal to `view_proj` when the temporal resolve is off.
        unjittered_view_proj: Mat4,
        cam_pos: Vec3,
        cull_params: &CullParams,
        scene_params: &SceneCullParams,
        // Every instance, transparent included: what casts into the shadow pages (#452).
        shadow_params: &SceneCullParams,
        meshlet_bg: &wgpu::BindGroup,
        contact: &crate::contact_shadow::ContactShadowUbo,
        timer_slot: Option<usize>,
        instance_count: u32,
    ) -> MeshletRenderStats {
        let gpu_pool = self.gpu_pool.as_ref().expect("checked by render() prelude");

        profiling::scope!("path: R64 atomic vbuf");

        // #785 — the GPU counterpart of the CPU scopes below. Read
        // once: `begin`/`end` take `&self`, so this borrow coexists
        // with everything else this function reads out of `resources`.
        let scopes = resources.get::<kooch_core::gpu::GpuScopes>();

        // #536 — the DLSS handles. Their own resource rather than a
        // field of `GpuContext`, because the frame's systems have taken
        // the context out of `Resources` for the duration of this call.
        let dlss_runtime = resources.get::<kooch_core::gpu::DlssRuntime>();

        // Stage 0 (Cull). render() already called `write_start`
        // which lands on stage 0; just close it after the dispatch.
        {
            profiling::scope!("cull: view");
            let query = scopes.map(|s| s.begin("cull", &mut encoder));
            // per cell of an `instances × heaviest mesh` rectangle. The switch exists so the two
            // shapes stay comparable in one build; it is not a fallback for a path that works.
            let two_level = resources
                .get::<crate::meshlet::MeshletLodSettings>()
                .copied()
                .unwrap_or_default()
                .two_level;
            let cull = &self.views[view_id].cull;
            if two_level {
                cull.dispatch_scene_pool_atomic_chunked(
                    &self.cull_pipelines,
                    device,
                    queue,
                    &mut encoder,
                    gpu_pool,
                    &self.scene,
                    cull_params,
                    scene_params,
                );
            } else {
                cull.dispatch_scene_pool_atomic(
                    &self.cull_pipelines,
                    device,
                    queue,
                    &mut encoder,
                    gpu_pool,
                    &self.scene,
                    cull_params,
                    scene_params,
                );
            }
            if let (Some(scopes), Some(query)) = (scopes, query) {
                scopes.end(&mut encoder, query);
            }
        }
        if timer_slot.is_some() {
            self.gpu_timers.write_stage_end(&mut encoder, 0);
        }
        let debug_mode = resources
            .get::<MeshletDebugMode>()
            .copied()
            .unwrap_or_default();
        // Overdraw modes (and falls back to the TriangleDensity count for the reject overlay modes
        // still being wired in later subtasks).
        let density_mode: u32 = match debug_mode {
            MeshletDebugMode::TriangleDensity
            | MeshletDebugMode::HiZRejected
            | MeshletDebugMode::BackfaceRejected => 1,
            MeshletDebugMode::Overdraw => 2,
            _ => 0,
        };
        let density_view = self.views[view_id]
            .triangle_density_view
            .as_ref()
            .expect("density texture must be allocated whenever vbuf64 path is active")
            .clone();
        // Stage 1 (Raster — R64 atomic vbuf is raster + fused shading
        // in one fragment shader; no separate deferred pass on this
        // path).
        if timer_slot.is_some() {
            self.gpu_timers.write_stage_start(&mut encoder, 1);
        }
        let material_pipeline = resources.get::<crate::material::MaterialPipeline>();
        // #452 — the masked bins: after the cull that fills them, before the raster that draws
        // them.
        if self.masked.any() {
            let stage = self.views[view_id]
                .vbuf64_stage
                .as_ref()
                .expect("path selected only when vbuf64_stage is Some");
            let frame = crate::meshlet::MaskedFrame {
                view_proj,
                camera_position: cam_pos,
                size: stage.render_size(),
                mip_bias_scale: stage.mip_bias_scale(),
                time: kooch_core::time::Time::of(resources).elapsed_secs(),
            };
            self.masked.frame(queue, &frame);
            let view = &mut self.views[view_id];
            self.masked.bin(
                device,
                &mut encoder,
                &mut view.masked_bins,
                &view.cull,
                &self.scene,
            );
        }
        // Hoisted out of the call below: the page-marking debug view
        // needs it too, to divide out what the tonemap multiplies back
        // in (#866).
        let exposure = resources
            .get::<kooch_lighting::Exposure>()
            .copied()
            .unwrap_or_default()
            .multiplier();
        // 🔴 Braced, like `upload instances`: a `profiling::scope!` lives to the end of its block,
        // and mid-function this one reported the overlay dispatch, the readbacks and `Queue::
        // submit` as part of the raster. The CPU cost of submitting is not the cost of shading.
        let vbuf64 = self.views[view_id]
            .vbuf64_stage
            .as_ref()
            .expect("path selected only when vbuf64_stage is Some");
        // 1. The RASTER, which is what fills this frame's depth.
        let raster_query = scopes.map(|s| s.begin("raster", &mut encoder));
        {
            profiling::scope!("raster");
            vbuf64.render_geometry(
                device,
                queue,
                &mut encoder,
                &self.views[view_id].depth_view,
                &density_view,
                density_mode,
                meshlet_bg,
                &self.views[view_id].cull,
                &self.scene,
                view_proj,
                /* clear_depth */ true,
                material_pipeline.map(|materials| crate::meshlet::MaskedDraw {
                    raster: &self.masked,
                    bins: &self.views[view_id].masked_bins,
                    materials,
                }),
                resources
                    .get::<crate::meshlet::MeshletLodSettings>()
                    .is_some_and(|lod| lod.mesh_shaders),
            );
        }
        if let (Some(scopes), Some(query)) = (scopes, raster_query) {
            scopes.end(&mut encoder, query);
        }
        self.record_pick(view_id, device, queue, &mut encoder);

        // 2. 🔴 Shadow pages (#866), BETWEEN the raster and the shading, which is Unreal's order and
        // the only window where both halves can be right at once.
        self.record_page_marking(
            device,
            queue,
            &mut encoder,
            resources,
            view_id,
            unjittered_view_proj,
            cam_pos,
            shadow_params,
            meshlet_bg,
            debug_mode,
        );
        self.bind_page_shadows(device, resources, view_id);
        // The GI surfels (#450), after the pages the shading binds and before the shading that
        // reads their irradiance. Jittered, as the depth they reconstruct from was drawn.
        self.record_surfel_update(
            device,
            queue,
            &mut encoder,
            resources,
            view_id,
            view_proj,
            cam_pos,
            debug_mode,
            exposure,
        );
        self.record_split_update(
            device,
            queue,
            &mut encoder,
            resources,
            view_id,
            view_proj,
            cam_pos,
            debug_mode,
            exposure,
            meshlet_bg,
        );
        // The occlusion (#2162) over the same jittered depth, before the shading that reads it.
        self.record_ao(
            device,
            queue,
            &mut encoder,
            resources,
            view_id,
            view_proj,
            cam_pos,
            debug_mode,
        );

        // 3. The SHADING, which samples the atlas the step above just
        //    filled.
        let vbuf64 = self.views[view_id]
            .vbuf64_stage
            .as_ref()
            .expect("path selected only when vbuf64_stage is Some");
        // #1159 — the clock a moving surface reads, taken once for the whole frame so every
        // material's pass agrees on what time it is.
        let time = kooch_core::time::Time::of(resources).elapsed_secs();
        vbuf64.set_forward_mesh(
            resources
                .get::<crate::meshlet::MeshletLodSettings>()
                .is_some_and(|lod| lod.mesh_shaders),
        );
        let atmosphere =
            crate::atmosphere::atmosphere_frame(resources, unjittered_view_proj, cam_pos, exposure);
        let frame_dlss_commands = {
            profiling::scope!("shade");
            let shade_query = scopes.map(|s| s.begin("shade", &mut encoder));
            let dlss_commands = vbuf64.render_shading(
                device,
                queue,
                &mut encoder,
                &self.views[view_id].depth_view,
                &self.views[view_id].depth_sample_view,
                &self.views[view_id].color_view,
                &density_view,
                meshlet_bg,
                material_pipeline.as_deref(),
                self.lights.bind_group(),
                &self.views[view_id].cull,
                &self.scene,
                view_proj,
                unjittered_view_proj,
                contact,
                debug_mode.as_u32(),
                time,
                // #732 — the tonemap is its own pass now, so the scalar
                // it used to read out of the Inti uniform is passed to
                // the stage instead.
                exposure,
                scopes.as_deref(),
                shade_query.as_ref(),
                dlss_runtime.as_deref(),
                &self.forward_list,
                atmosphere.as_ref(),
            );
            if let (Some(scopes), Some(query)) = (scopes.as_deref(), shade_query) {
                scopes.end(&mut encoder, query);
            }
            // The next frame's occlusion gathers its near bounce from this radiance (#2185).
            if self.ao_targets.contains_key(view_id) {
                vbuf64.keep_radiance(&mut encoder);
            }
            let rays_query = scopes.as_deref().map(|s| s.begin("gi rays", &mut encoder));
            self.record_surfel_trace(&mut encoder, view_id, scopes.is_some());
            if let (Some(scopes), Some(query)) = (scopes.as_deref(), rays_query) {
                scopes.end(&mut encoder, query);
            }
            // 🔴 Kept until the submit below, where it goes in the SAME submission and immediately
            // after this encoder.
            dlss_commands
        };

        // 🔴 The frame is CUT here when DLSS ran, and the rest of it — the debug overlay below, the
        // GPU timer resolve, the final submit — continues in the encoder the stage handed back.
        if let Some(deferred) = frame_dlss_commands {
            queue.submit([encoder.finish(), deferred.dlss]);
            encoder = deferred.post;
        }
        // The debug paint, which is all that is left here. See `PageMarker::record_paint`: the
        // marking itself moved to the top of the frame, but the paint writes the view's FINAL
        // colour and has to land after the fused pass and after the DLSS cut.
        self.record_page_paint(&mut encoder, view_id);
        self.record_surfel_paint(&mut encoder, view_id, debug_mode);
        self.record_split_paint(&mut encoder, view_id, debug_mode);

        if timer_slot.is_some() {
            self.gpu_timers.write_stage_end(&mut encoder, 1);
            self.gpu_timers.write_stage_start(&mut encoder, 2);
        }

        // Reject-reason overlay (#454.4). Dispatched only when the current debug mode is one the
        // cull pass tagged into `reject_reasons[]` AND the stage owns the overlay pipeline (i.e.
        // `MeshletDebugCaps::supports_texture_atomic` was true at construction).
        if let (Some(reject_code), Some(overlay), Some(gpu_pool)) = (
            debug_mode.reject_reason_code(),
            self.reject_overlay.as_ref(),
            self.gpu_pool.as_ref(),
        ) {
            let total_threads = scene_params.instance_count * scene_params.meshlets_per_mesh;
            let reason = match reject_code {
                2 => crate::meshlet::RejectReason::Frustum,
                3 => crate::meshlet::RejectReason::Backface,
                4 => crate::meshlet::RejectReason::HiZ,
                _ => crate::meshlet::RejectReason::Skipped,
            };
            overlay.dispatch(
                device,
                queue,
                &mut encoder,
                &self.views[view_id].color_view,
                &self.cull_pipelines,
                &self.views[view_id].cull,
                &self.scene,
                gpu_pool,
                view_proj,
                self.views[view_id].render_size,
                reason,
                /* line_thickness_px */ 2,
                total_threads,
            );
        }

        // frames. The cull shader only writes the SSBO when `params.debug_active != 0`; if it
        // didn't this frame, the copy would just shuttle stale zeros (or last-frame's values when
        // the user just toggled the mode off). Skip entirely in that case.
        let stage_slot = if cull_params.debug_active != 0 {
            let slot = self.stage_counters.acquire_slot();
            if let Some(idx) = slot {
                self.stage_counters.write_copy(
                    &mut encoder,
                    self.views[view_id].cull.stage_counters_buffer(),
                    0,
                    idx,
                );
            }
            slot
        } else {
            None
        };

        if let Some(slot_idx) = timer_slot {
            // Stage 2 (Overlay + stage-counters copy). Closes the
            // last stage and emits the single resolve_and_copy for
            // every timestamp in the slot.
            self.gpu_timers.write_stage_end(&mut encoder, 2);
            self.gpu_timers.resolve_and_copy(&mut encoder, slot_idx);
        }
        if let Some(budget) = self.gi_budgets.get(view_id) {
            budget.resolve(&mut encoder);
        }
        queue.submit(std::iter::once(encoder.finish()));
        // The counters' ring maps after the submit, the way every other
        // readback here does.
        self.report_page_marking(resources);
        self.report_page_raster(resources);
        self.poll_pick();
        if let Some(slot_idx) = timer_slot {
            self.gpu_timers.submit_readback(slot_idx);
        }
        if let Some(slot_idx) = stage_slot {
            self.stage_counters.submit_readback(slot_idx);
        }
        if let Some(budget) = self.gi_budgets.get_mut(view_id) {
            budget.submit();
        }
        if let Some(scopes) = scopes.as_deref() {
            self.note_surfel_requests(view_id, scopes);
        }
        self.note_split_counts(view_id, scopes);

        let pool = self.pipeline.pool();
        let pool_meshlets_total = pool.meshlets.len() as u32;
        let pool_meshlets_roots = pool
            .meshlets
            .iter()
            .filter(|m| m.parent_meshlet_index == crate::meshlet::asset::MESHLET_ROOT_PARENT)
            .count() as u32;
        let stage_timings = self.gpu_timers.last_frame_stage_timings().and_then(|t| {
            if t.len() == 3 {
                Some([("Cull", t[0]), ("Raster", t[1]), ("Overlay", t[2])])
            } else {
                None
            }
        });
        MeshletRenderStats {
            instances_uploaded: instance_count,
            cull_threads: scene_params.instance_count * scene_params.meshlets_per_mesh,
            cam_pos: cam_pos.to_array(),
            pool_meshlets_total,
            pool_meshlets_roots,
            gpu_frame_ms: self.gpu_timers.last_frame_ms(),
            // Only when this frame asked for them. The cache holds whatever the last debug-active
            // frame read, and handing that to the HUD draws a number from an unknown moment as if
            // it described the frame on screen (#703).
            cluster_occupancy: self.lights.clusters().occupancy(),
            // 🔴 THIS view's counts, not the last readback to land. The stats a view publishes have
            // to describe the camera that produced them, or a panel drawn beside one viewport
            // reports the other one's frustum.
            page_marking: self.page_marking_for(view_id),
            page_raster: self.page_raster_for(view_id),
            moved_casters: self.moved_casters.1,
            cull_stage_counts: if cull_params.debug_active != 0 {
                self.stage_counters.last_frame_counts()
            } else {
                None
            },
            stage_timings,
            gi_budget: self.gi_budgets.get(view_id).map(crate::gi::GiBudget::stats),
        }
    }
}

//! `pub fn render_with_assets` + `pub fn render` — the per-frame orchestrator entry points.

use kooch_core::resource::Resources;

use crate::meshlet::cull::CullParams;
use crate::meshlet::debug::{MeshletDebugMode, MeshletLodSettings};
use crate::meshlet::gpu_meshlet::{PoolBinding, PoolKeys, pool_meshlet_bind_group};
use crate::meshlet::scene::SceneCullParams;
use crate::view_camera::ViewCamera;

use super::super::{MeshletRenderStage, MeshletRenderStats, ViewId};

impl MeshletRenderStage {
    /// Records + submits one frame of the meshlet pipeline driven by `resources`'s ECS query
    /// against the multi-mesh `GpuGlobalMeshPool`. Lazy-rebuilds the GPU pool when
    /// `Self::pool_dirty` is set.
    pub fn render_with_assets(
        &mut self,
        view_id: ViewId,
        device: &wgpu::Device,
        queue: &wgpu::Queue,
        resources: &Resources,
        camera: &ViewCamera,
        aspect: f32,
    ) -> MeshletRenderStats {
        // The root of every frame's flamegraph (#785). Named for what a reader is looking for —
        // "the frame" — rather than for the function, because a flamegraph of function names tells
        // nobody which part of the engine to open.
        profiling::scope!("frame");
        if !self.sync_pool(device, queue) {
            return MeshletRenderStats::default();
        }
        self.render(view_id, device, queue, resources, camera, aspect)
    }

    /// Brings the GPU pool up to the CPU one when it changed. Whether there is a pool to draw.
    pub(crate) fn sync_pool(&mut self, device: &wgpu::Device, queue: &wgpu::Queue) -> bool {
        if !self.pool_dirty && self.gpu_pool.is_some() {
            return true;
        }
        profiling::scope!("meshlet: pool sync");
        if self.pipeline.registered_count() == 0 && self.pipeline.region().is_none() {
            return false;
        }
        match self.gpu_pool.as_mut() {
            Some(gpu) => gpu.sync(device, queue, self.pipeline.pool_mut()),
            None => self.gpu_pool = Some(self.pipeline.pool_mut().upload(device, queue)),
        }
        self.pool_dirty = false;
        tracing::debug!(
            target: "kooch_render::meshlet::render",
            meshes = self.pipeline.registered_count(),
            meshlets = self.pipeline.pool().meshlets.len(),
            "rebuilt GpuGlobalMeshPool",
        );
        true
    }

    /// Same as [`Self::render_with_assets`], for this stage's primary
    /// view. Kept because most callers own exactly one.
    pub fn render_with_assets_primary(
        &mut self,
        device: &wgpu::Device,
        queue: &wgpu::Queue,
        resources: &Resources,
        camera: &ViewCamera,
        aspect: f32,
    ) -> MeshletRenderStats {
        self.render_with_assets(self.primary, device, queue, resources, camera, aspect)
    }

    /// The pool bind group, built once and kept until `sync` replaces a buffer it reads.
    ///
    /// 🔴 Returns a clone, not a borrow: the group is an `Arc` handle, and the frame path below
    /// needs `&mut self` for the rest of the frame.
    fn pool_binding(&mut self, device: &wgpu::Device) -> wgpu::BindGroup {
        let pool = self.gpu_pool.as_ref().expect("checked above");
        let keys = PoolKeys::of(pool);
        if !self
            .pool_binding
            .as_ref()
            .is_some_and(|held| held.keys == keys)
        {
            let group = pool_meshlet_bind_group(device, &self.meshlet_bgl, pool);
            self.pool_binding = Some(PoolBinding { group, keys });
        }
        self.pool_binding
            .as_ref()
            .expect("just built")
            .group
            .clone()
    }

    /// Records + submits one frame against the current `gpu_pool`. Caller must have populated the
    /// pool via [`Self::ensure_gpu_mesh`] before invoking.
    pub fn render(
        &mut self,
        view_id: ViewId,
        device: &wgpu::Device,
        queue: &wgpu::Queue,
        resources: &Resources,
        camera: &ViewCamera,
        aspect: f32,
    ) -> MeshletRenderStats {
        // The lens rather than the matrix, because the shadow cascades
        // need the near and far planes to place themselves and a
        // `Mat4` has already thrown them away (#476).
        let unjittered_view_proj = camera.view_proj(aspect);

        // 🔴 This is the only place the two matrices are still together.
        let temporal = resources.get::<crate::quality::TemporalSettings>().copied();
        let shading = resources.get::<crate::quality::ShadingSettings>().copied();
        // 🔴 Recorded on the stage BEFORE the per-view borrow below, because what a view renders at
        // is decided by the technique and the scale, and `resize_view` is where that turns into
        // textures.
        if let Some(temporal) = temporal {
            self.upscale_technique = temporal.technique;
            self.render_scale = temporal.render_scale;
        }
        let jitter = match self.views[view_id].vbuf64_stage.as_mut() {
            Some(stage) => {
                if let Some(shading) = shading {
                    // Path first, rate second: a reduced rate needs the
                    // compute path and is refused rather than
                    // half-applied on the fragment one.
                    stage.set_compute_shading(shading.compute);
                    let _ = stage.set_shading_rate(shading.rate);
                }
                if let Some(temporal) = temporal {
                    stage.set_upscale(temporal.technique);
                    // Applied per frame rather than at resize: unlike the scale, this allocates
                    // nothing and changes no texture's size, so it can land immediately and be
                    // judged by dragging the slider and looking.
                    stage.set_sharpening(temporal.sharpening);
                }
                // SGSR 2's depth-clip threshold scales by the lens, so it has to be told. Set
                // unconditionally: a technique that ignores it costs nothing, and one that needs it
                // and does not get it fails as a wrong edge mask rather than as an error.
                stage.set_camera_lens(camera.fov_y_rad, aspect, camera.near);
                stage.next_jitter(unjittered_view_proj)
            }
            // The legacy R32 path has neither motion vectors nor a
            // history, so jitter there is a wobble and nothing else.
            None => crate::meshlet::vbuf64_stage::Jitter::none(unjittered_view_proj),
        };
        let view_proj = jitter.view_proj;
        let cam_pos = camera.position();

        // ── Prelude: shared between both GPU paths ───────────────── Extract the per-frame
        // `max_meshlets_per_mesh` immediately so the `&self.gpu_pool` borrow is released before any
        // `&mut self` mutation (cull growth, scene upload).
        let max_meshlets_per_mesh = match self.gpu_pool.as_ref() {
            Some(pool) => pool.max_meshlets_per_mesh.max(1),
            None => {
                tracing::debug!(
                    target: "kooch_render::meshlet::render",
                    "render skipped: gpu_pool not built yet",
                );
                return MeshletRenderStats::default();
            }
        };
        let (drawn, keys) = self
            .pipeline
            .collect_scene_instances_with_entities(resources);
        let empty = self.pipeline.empty_mesh();
        self.keep_submitted(resources);
        {
            profiling::scope!("place instances");
            let descriptors = &self.pipeline.pool().mesh_descriptors;
            let groups = |id: u32| descriptors.get(id as usize).map_or(0, |d| d.group_count);
            self.slots.place(drawn.into_iter().zip(keys), groups, empty);
        }
        if self.slots.rows().is_empty() {
            tracing::debug!(
                target: "kooch_render::meshlet::render",
                pipeline_registered = self.pipeline.registered_count(),
                "render skipped: zero instances",
            );
            return MeshletRenderStats::default();
        }
        // Grow to fit rather than abort. A scene is authored, not declared: the count arrives from
        // the ECS walk above, and the construction-time capacity was only ever a starting guess.
        // Before this, the 257th instance panicked — in the editor and in a shipped game alike.
        // Before the upload: the opaque draws skip what this flags as masked (#452).
        self.masked.set_mesh(
            resources
                .get::<crate::meshlet::MeshletLodSettings>()
                .is_some_and(|lod| lod.mesh_shaders),
        );
        self.masked.assign(
            device,
            queue,
            resources.get::<crate::material::MaterialPipeline>(),
            self.slots.rows_mut(),
        );
        let required = self.slots.rows().len() as u32;
        let reserved = self.pipeline.region().map_or(0, |r| r.rows);
        if self
            .scene
            .ensure_capacity_keeping(device, Some((queue, reserved)), required)
        {
            self.slots.resend();
        }
        self.instance_capacity = self.scene.capacity();

        // 🔴 Braced. A `profiling::scope!` lives until the end of its enclosing block, so this one —
        // declared mid-function — reported everything after it as its own: 1.900 ms of which 0.031
        // was actually the upload, with the whole render path nested underneath.
        {
            profiling::scope!("upload instances");
            self.slots.diff();
            self.scene.upload_rows(
                queue,
                self.slots.rows(),
                self.slots.previous(),
                self.slots.runs(),
            );
        }
        {
            profiling::scope!("casters");
            let pool = self.pipeline.pool();
            let materials = resources.get::<crate::material::MaterialPipeline>();
            let sphere = |row: &crate::meshlet::scene::MeshInstance| {
                let bounds = pool
                    .mesh_bounds
                    .get(row.mesh_id as usize)
                    .copied()
                    .unwrap_or_default();
                bounds.transformed(glam::Mat4::from_cols_array_2d(&row.transform))
            };
            let animated = |row: &crate::meshlet::scene::MeshInstance| {
                materials
                    .and_then(|m| m.slot_surface(row.material_id))
                    .is_some_and(|(_, s)| s.source.contains("input.time"))
            };
            let origin = kooch_ecs::hierarchy::WorldOrigin::get(resources).offset();
            self.casters.update(
                self.slots.rows(),
                self.slots.reserved_len(),
                self.slots.moved(),
                origin,
                sphere,
                animated,
            );
            // The region's rows change on the GPU alone; its producer says where (#2076).
            self.casters.extend_moved(self.region.moved.drain(..));
            let frame = resources
                .get::<kooch_core::time::Time>()
                .map(|t| t.frame_count());
            if frame.is_none() || self.moved_casters.0 != frame {
                self.moved_casters = (frame, self.casters.moved_counts());
            }
            self.forward_list.rebuild(
                self.slots.rows(),
                self.slots.opaque(),
                |i| self.casters.centre(i),
                cam_pos,
                &pool.mesh_descriptors,
                &pool.meshlets,
            );
        }

        // 🔴 The shadow culls — the cascades', the pages' — see every instance, so transparent ones
        // cast a solid shadow (#452; by alpha is #1224). The view's cull sees the opaque ones alone:
        // they lead the buffer, and only the transparent passes draw the rest.
        let opaque = self.slots.opaque();
        let scene_params =
            SceneCullParams::new(self.slots.rows().len() as u32, max_meshlets_per_mesh);
        // 🔴 What the rows' meshes hold, not instances × the heaviest mesh: that rectangle, on
        // every one of the ~33 culls, lost the device on dense.scene (#689).
        let (required_capacity, required_chunks) =
            self.pipeline.pool().cull_bound(self.slots.rows());
        self.cull_meshlets = required_capacity;
        // group_max_err sized to the rows' group ranges, holes included (#2014), not the pool's
        // group_capacity.
        let required_group_capacity = self.slots.groups().max(1);
        // 🔴 Carried on the params so the LAMP cull sizes its arena by the same number.
        let scene_params = scene_params
            .with_groups(required_group_capacity)
            .with_chunks(required_chunks);

        // 🎯 ONE walk of the light archetypes, for the whole view.
        let stamp = resources
            .get::<kooch_core::time::Time>()
            .map(|t| t.frame_count());
        let mut lights = match self.light_frame.take() {
            Some((taken, frame)) if stamp.is_some() && Some(taken) == stamp => frame,
            _ => kooch_lighting::LightFrame::extract(resources),
        };

        // The sun's cascades (#476). Ahead of the encoder because it can
        // allocate the atlas and grow four culls, and `None` when
        // nothing casts.
        let shadows = self.prepare_shadows(
            device,
            resources,
            camera,
            aspect,
            required_capacity,
            required_group_capacity,
            &lights,
        );
        // Inti's per-frame walk, and the froxel grid it builds from it (#780). Ahead of the encoder
        // for the same reason `ensure_capacity` is: growing a buffer replaces it, and a replaced
        // buffer must not be one an already-recorded pass references.
        let size = self.views[view_id].render_size;
        self.lights.update(
            device,
            queue,
            resources,
            kooch_lighting::ClusterCamera::new(
                cam_pos,
                camera.view(),
                camera.projection(aspect),
                glam::Vec2::new(size.0 as f32, size.1 as f32),
            ),
            shadows.as_ref().map(|s| s.frame),
            &mut lights,
        );
        // Back on the stage for the rest of this frame's views. Dropped
        // when there is no stamp, so it can never go stale.
        if let Some(stamp) = stamp {
            self.light_frame = Some((stamp, lights));
        }
        // Worst-case meshlet stride covers every mesh; the pool path bounds-checks per-instance
        // against pool_mesh_descriptors.
        let proj_scale_y = crate::meshlet::cull::projection_scale_y(view_proj);
        // Render size for the same reason: the LOD selector compares a meshlet's projected error
        // against a PIXEL, and the pixels that exist are the rasterised ones.
        let viewport_h_px = self.views[view_id].render_size.1 as f32;
        let lod_settings = resources
            .get::<MeshletLodSettings>()
            .copied()
            .unwrap_or_default();
        let lod_target = lod_settings.target_error_pixels.max(0.01);
        let debug_mode_enum = resources
            .get::<MeshletDebugMode>()
            .copied()
            .unwrap_or_default();
        let debug_mode = debug_mode_enum.as_u32();
        // Reject-overlay modes need the cull pass to record per-thread reasons into the
        // `reject_reasons[]` SSBO. Production rendering and every non-reject debug mode leaves this
        // off so the cull hot path doesn't pay the conditional store.
        let debug_active = debug_mode_enum.reject_reason_code().is_some();
        let cull_params = CullParams::new(view_proj, cam_pos, max_meshlets_per_mesh)
            .with_lod(viewport_h_px, proj_scale_y, lod_target)
            .with_debug_mode(debug_mode)
            .with_debug_active(debug_active)
            // 🔴 Read only by `cs_cull_instances`, so it reaches the main view and NOT the cascades:
            // a shadow cascade is orthographic and its "pixels" are shadow texels, where this
            // number is authored against the screen.
            .with_min_screen_pixels(lod_settings.min_screen_pixels)
            // Per view, in the cull itself: the editor's own camera keeps every layer while the
            // game's keeps what its component says, and neither pays a CPU pass for it (#1219).
            .with_culling_mask(camera.culling_mask);

        // Sized to this frame's rows, back down too, so a heavy scene is not kept for the session.
        let cull = &mut self.views[view_id].cull;
        cull.ensure_capacity(device, required_capacity);
        cull.ensure_group_capacity(device, required_group_capacity);
        cull.ensure_chunk_capacity(device, required_chunks);
        // Indexed by thread, so only the debug overlay pays for the rectangle.
        cull.set_rejects(debug_active);
        cull.ensure_rejects(
            device,
            scene_params
                .instance_count
                .saturating_mul(scene_params.meshlets_per_mesh),
        );

        // Build the meshlet + material bind groups. The `gpu_pool`
        // re-borrow lives only as long as `meshlet_bg` construction;
        // after that the path methods own &mut self exclusively.
        let meshlet_bg = self.pool_binding(device);
        // `MaterialPipeline` is the single source of truth for the material pool — see #447.
        let material_bg = resources
            .get::<crate::material::MaterialPipeline>()
            .expect(
                "MaterialPipeline missing in Resources; \
                 insert one before calling render_with_assets",
            )
            .pool()
            .bind_group(device);

        // last frame, then acquire a fresh slot for this frame's start/end timestamps. `None` means
        // timers are disabled or every ring slot is in flight; either way the render path proceeds
        // normally and the HUD keeps the previously-sampled value.
        self.gpu_timers.drain_ready();
        let timer_slot = self.gpu_timers.acquire_slot();

        // ring. Drain whatever the wgpu driver thread completed since last frame so
        // `MeshletRenderStats.cull_stage_counts` reports the freshest value the editor stats
        // overlay can surface.
        self.stage_counters.drain_ready();

        let mut encoder = device.create_command_encoder(&wgpu::CommandEncoderDescriptor {
            label: Some("meshlet_render_stage_encoder"),
        });

        if timer_slot.is_some() {
            self.gpu_timers.write_start(&mut encoder);
        }

        let instance_count = self.slots.rows().len() as u32;
        let view_params = SceneCullParams {
            instance_count: opaque as u32,
            ..scene_params
        };

        // Contact shadows (#735). Built here rather than in each path because both need it and only
        // this function still holds the camera's lens: `near` and `far` are what turn a stored
        // depth back into metres, and a `Mat4` has thrown them away.
        self.frames_recorded = self.frames_recorded.wrapping_add(1);
        let contact = crate::contact_shadow::ContactShadowUbo::new(
            view_proj,
            camera.near,
            &resources
                .get::<crate::contact_shadow::ContactShadowSettings>()
                .copied()
                .unwrap_or_default(),
            self.frames_recorded,
        );

        // Before any shadow raster: the transparent and masked casters' coverage they read (#1224,
        // #452).
        if let Some(materials) = resources.get::<crate::material::MaterialPipeline>() {
            use crate::meshlet::scene::{
                INSTANCE_CASTS_NO_SHADOW, INSTANCE_EMPTY, INSTANCE_MASKED,
            };
            let see_through: Vec<u32> = self
                .slots
                .rows()
                .iter()
                .enumerate()
                .filter(|(at, i)| *at >= opaque || i.flags & INSTANCE_MASKED != 0)
                .filter(|(_, i)| i.flags & (INSTANCE_CASTS_NO_SHADOW | INSTANCE_EMPTY) == 0)
                .map(|(_, i)| i.material_id)
                .collect();
            let time = kooch_core::time::Time::of(resources).elapsed_secs();
            self.shadow_alpha
                .bake(device, queue, &mut encoder, materials, &see_through, time);
        }

        // First in the encoder: every shading pass below samples the atlas this fills. Inside the
        // timer, because a shadow pass that costs four culls and four rasters is part of the frame
        // whether or not the HUD says so.
        if let Some(prepared) = shadows.as_ref() {
            // #785 — the shadow passes are four culls and four rasters
            // plus a cube face per point light, and until now their
            // cost was inside whatever number the frame reported.
            let scopes = resources.get::<kooch_core::gpu::GpuScopes>();
            let query = scopes.map(|s| s.begin("shadows", &mut encoder));
            self.record_shadows(
                device,
                queue,
                &mut encoder,
                prepared,
                &meshlet_bg,
                instance_count,
                max_meshlets_per_mesh,
                lod_target,
            );
            if let (Some(scopes), Some(query)) = (scopes, query) {
                scopes.end(&mut encoder, query);
            }
        }

        // The froxel grid (#780), after the shadows and before any shading: shading reads what it
        // writes. Scoped, because the whole point of it is a number that moves — the grid costs
        // four small passes and buys back the light loop.
        {
            let scopes = resources.get::<kooch_core::gpu::GpuScopes>();
            let query = scopes.map(|s| s.begin("cluster grid", &mut encoder));
            self.lights.record_clusters(&mut encoder);
            if let (Some(scopes), Some(query)) = (scopes, query) {
                scopes.end(&mut encoder, query);
            }
        }

        // ── Path switch ─────────────────────────────────────────────
        // Atomic R64 vbuf path (#493) when the device supports it;
        // otherwise the legacy R32 + Hi-Z 2-pass orchestrator.
        if self.views[view_id].vbuf64_stage.is_some() {
            return self.render_path_r64(
                view_id,
                device,
                queue,
                encoder,
                resources,
                view_proj,
                unjittered_view_proj,
                cam_pos,
                &cull_params,
                &view_params,
                &scene_params,
                &meshlet_bg,
                &contact,
                timer_slot,
                opaque as u32,
            );
        }

        self.render_path_hi_z_two_pass(
            view_id,
            device,
            queue,
            encoder,
            resources,
            view_proj,
            cam_pos,
            &cull_params,
            &view_params,
            &meshlet_bg,
            &material_bg,
            &contact,
            timer_slot,
            opaque as u32,
        )
    }
}

//! GPU mesh cache upkeep + ECS asset sync for [`MeshletRenderStage`].

use kooch_core::Guid;
use kooch_core::asset_database::AssetDatabase;
use kooch_core::asset_loader::AssetServer;
use kooch_core::assets::Assets;
use kooch_core::resource::Resources;

use crate::meshlet::asset::MeshletMesh;

use super::super::MeshletRenderStage;

impl MeshletRenderStage {
    /// Registers `mesh` under `guid` in the global mesh pool. Idempotent — the underlying
    /// `MeshletPipeline::register_mesh` caches by GUID, so a repeat call with the same GUID is a
    /// no-op.
    pub fn ensure_gpu_mesh(&mut self, _device: &wgpu::Device, guid: Guid, mesh: &MeshletMesh) {
        let before = self.pipeline.registered_count();
        self.pipeline.register_mesh(guid, mesh);
        if self.pipeline.registered_count() > before {
            self.pool_dirty = true;
        }
    }

    /// Registers `mesh` under `guid`, replacing whatever was there, and marks the pool for a
    /// rebuild.
    ///
    /// 🔴 Says nothing to the VRAM tracker. The CPU pool reuses the ranges a released mesh left
    /// (#1087), so it both grows and shrinks, and either way these bytes are not on the GPU yet —
    /// the mirror's `sync` is what allocates, and what reports.
    pub fn replace_gpu_mesh(&mut self, guid: Guid, mesh: &MeshletMesh) {
        self.pipeline.replace_mesh(guid, mesh);
        // Unconditionally: the pool's contents changed even when its
        // count did not, and the GPU mirror is what draws.
        self.pool_dirty = true;
    }

    /// Number of distinct meshlet meshes currently registered in the
    /// pool. The GPU mirror tracks the same count once it has been
    /// rebuilt at the next render call.
    pub fn gpu_mesh_count(&self) -> u32 {
        self.pipeline.registered_count()
    }

    /// Grants what a compute producer asked for. A pool that is now mostly holes is repacked first,
    /// so the grants land in the packed layout.
    fn serve_gpu_meshes(&mut self, resources: &mut Resources) {
        let Some(mut meshes) = resources.remove::<crate::meshlet::GpuMeshes>() else {
            return;
        };
        profiling::scope!("meshlet: serve gpu meshes");
        let (released, reserved) = meshes.take_asked();
        self.pool_dirty |= !released.is_empty() || !reserved.is_empty();
        let region = meshes.region_ask().map(|ask| ask.size);
        self.pool_dirty |= self.pipeline.region() != region;
        if self.pipeline.set_region(region) {
            self.region.resized();
        }
        for guid in released {
            self.pipeline.release_gpu(guid);
        }
        {
            profiling::scope!("meshlet: repack");
            self.pipeline.defragment();
        }
        for (guid, sizes, bounds) in reserved {
            match self.pipeline.reserve_gpu(guid, sizes, bounds) {
                Some(descriptor) => meshes.grant(guid, descriptor),
                None => meshes.refuse(guid),
            }
        }
        resources.insert(meshes);
    }

    /// Syncs the pool and hands the producer the buffers and grants as they stand at the end of
    /// the asset sync.
    ///
    /// 🔴 Last, after the sweep and the loads: either may repack or grow the pool, and the
    /// producer writes next frame into whatever was published here. Published any earlier, it
    /// writes a moved grant into a buffer the repack already left.
    fn publish_gpu_meshes(
        &mut self,
        device: &wgpu::Device,
        queue: &wgpu::Queue,
        resources: &mut Resources,
    ) {
        let Some(mut meshes) = resources.remove::<crate::meshlet::GpuMeshes>() else {
            return;
        };
        profiling::scope!("meshlet: publish gpu meshes");
        if self.sync_pool(device, queue)
            && let Some(pool) = &self.gpu_pool
        {
            meshes.publish(crate::meshlet::PoolBuffers::of(pool));
        }
        let pool = self.pipeline.pool();
        meshes.publish_usage(crate::meshlet::PoolUsage {
            used: pool.live(),
            room: pool.room(),
        });
        meshes.refresh(|guid| {
            let handle = self.pipeline.lookup(guid)?;
            pool.mesh_descriptors.get(handle.mesh_id as usize).copied()
        });
        self.publish_region(device, queue, resources, &mut meshes);
        resources.insert(meshes);
    }

    /// Resolves every visible `MeshRenderer.mesh` GUID through the `AssetServer`, fetches the
    /// meshlet asset from `Assets<MeshletMesh>`, and uploads any GUID that is not yet GPU-resident.
    pub fn sync_assets_to_gpu(
        &mut self,
        device: &wgpu::Device,
        queue: &wgpu::Queue,
        resources: &mut Resources,
    ) {
        profiling::scope!("meshlet: assets");
        self.sync_assets(device, queue, resources);
        self.publish_gpu_meshes(device, queue, resources);
    }

    fn sync_assets(
        &mut self,
        device: &wgpu::Device,
        queue: &wgpu::Queue,
        resources: &mut Resources,
    ) {
        // Before the material sync and the generated drain below: what the trim publishes this call
        // is uploaded by the same call, so the cut mesh draws on the next frame (#452).
        {
            profiling::scope!("meshlet: trim");
            self.trim_static_masks(device, queue, resources);
        }

        let mut textures_freed = false;
        // Material pool sync first: the meshlet scene system reads
        // `MaterialPipeline.lookup_or_fallback` when assembling `MeshInstance.material_id`, so any
        // newly-picked GUID has to be in the registry before the cull dispatch fires.
        if let Some(mut material_pipeline) = resources.remove::<crate::material::MaterialPipeline>()
        {
            profiling::scope!("meshlet: materials");
            material_pipeline.sync_from_resources(device, queue, resources);
            textures_freed = material_pipeline.take_released();
            resources.insert(material_pipeline);
        } else {
            tracing::debug!(
                target: "kooch_render::material::sync",
                "sync_assets_to_gpu: MaterialPipeline absent from Resources; material sync skipped",
            );
        }

        // Meshes built this frame reach the pool before anything is looked up on disk, so a
        // generated GUID never counts as pending and never sends the AssetServer after a file that
        // does not exist.
        if let Some(mut generated) = resources.remove::<crate::meshlet::GeneratedMeshes>() {
            for (guid, mesh) in generated.drain() {
                // 🔴 Replace, not ensure. A generated mesh is published again every time it CHANGES,
                // and `ensure` answers with the handle it cached the first time — the block kept
                // the shape it was born with while its file and its collider both moved.
                self.replace_gpu_mesh(guid, &mesh);
            }
            resources.insert(generated);
        }

        self.serve_gpu_meshes(resources);

        let referenced = {
            profiling::scope!("meshlet: referenced");
            self.pipeline.collect_referenced_guids(resources)
        };
        let pending: Vec<Guid> = referenced
            .iter()
            .copied()
            .filter(|guid| self.pipeline.lookup(*guid).is_none())
            // ⚠️ The unfinished half of #1091. A block's renderer still names the GUID of the file
            // its mesh was generated FROM, so on the frame before the drain publishes, this would
            // ask the server for a `.block`.
            .filter(|guid| reads_as_mesh(resources, *guid))
            .collect();
        // 🔴 Before the frame's instances are built, and before the early return below: a mesh
        // nothing has asked to draw for a second goes back to the pool (#1589). `referenced`
        // already skips invisible renderers, so a despawned entity, a closed scene and a hidden
        // renderer are the same event to this.
        let released = {
            profiling::scope!("meshlet: sweep");
            self.pipeline
                .sweep(&referenced, crate::meshlet::MESH_MAX_AGE)
        };
        if !released.is_empty() {
            self.pool_dirty = true;
            // The pool slot is the GPU half; `Assets<MeshletMesh>` holds a second full copy in
            // RAM, and the server's path cache would hand it back on the next load.
            if let Some(mut server) = resources.remove::<AssetServer>() {
                for guid in &released {
                    server.unload_by_guid::<MeshletMesh>(*guid, resources);
                }
                resources.insert(server);
            }
            tracing::debug!(
                target: "kooch_render::meshlet::sync",
                released = released.len(),
                live = self.pipeline.registered_count(),
                "released meshes nothing asked to draw",
            );
        }
        // Once per frame, and only on a frame that freed something: a scene change, a deletion.
        if textures_freed || !released.is_empty() {
            profiling::scope!("meshlet: return freed");
            let took = kooch_core::memory::return_freed();
            tracing::debug!(
                target: "kooch_render::memory",
                meshes = released.len(),
                textures = textures_freed,
                ms = took.as_secs_f32() * 1000.0,
                "returned freed heap to the OS",
            );
        }
        if !referenced.is_empty() {
            tracing::debug!(
                target: "kooch_render::meshlet::sync",
                referenced = referenced.len(),
                pending = pending.len(),
                cached = self.pipeline.registered_count(),
                "meshlet asset sync tick",
            );
        }
        // Dropped the moment a GUID stops being pending, so a mesh that
        // comes back and breaks again is reported again.
        self.unresolved.retain(|guid| pending.contains(guid));

        if pending.is_empty() {
            return;
        }

        // Failures new this frame, said after the loop: whether they are N warnings or one broken
        // run is only known once every load has been tried (#2043).
        let mut failed: Vec<(Guid, String)> = Vec::new();
        for guid in pending {
            // Take the AssetServer out so we can pass `resources` (which holds
            // `Assets<MeshletMesh>`) by &mut into the load call. Re-insert before any
            // continue/return so we never leak the resource.
            let Some(mut server) = resources.remove::<AssetServer>() else {
                tracing::warn!(
                    target: "kooch_render::meshlet::sync",
                    "AssetServer resource missing; skipping meshlet asset sync",
                );
                return;
            };
            let load_result = server.load_by_guid::<MeshletMesh>(guid, resources);
            resources.insert(server);

            let handle = match load_result {
                Ok(h) => h,
                Err(e) => {
                    // `insert` answers "was this new" — the retry stays
                    // every frame, because an asset can arrive late; only
                    // the saying stops.
                    if self.unresolved.insert(guid) {
                        failed.push((guid, e.to_string()));
                    }
                    continue;
                }
            };

            let Some(assets) = resources.get::<Assets<MeshletMesh>>() else {
                tracing::warn!(
                    target: "kooch_render::meshlet::sync",
                    "Assets<MeshletMesh> resource missing after load; aborting sync",
                );
                return;
            };
            let Some(mesh) = assets.get(handle) else {
                tracing::warn!(
                    target: "kooch_render::meshlet::sync",
                    guid = %guid,
                    "loaded handle resolved to empty Assets<MeshletMesh> entry",
                );
                continue;
            };

            self.ensure_gpu_mesh(device, guid, mesh);
            tracing::debug!(
                target: "kooch_render::meshlet::sync",
                guid = %guid,
                "uploaded meshlet asset to GPU",
            );
        }
        report(resources, &failed, referenced.len());
    }
}

/// Every mesh the scene draws failed, all of it new this frame: one broken run, not N warnings.
pub(super) fn whole_scene(failed: usize, referenced: usize) -> bool {
    referenced > 0 && failed == referenced
}

/// The failures new this frame: one actionable line for a broken run, else one warning each.
fn report(resources: &Resources, failed: &[(Guid, String)], referenced: usize) {
    let Some((_, first)) = failed.first() else {
        return;
    };
    if !whole_scene(failed.len(), referenced) {
        for (guid, error) in failed {
            tracing::warn!(
                target: "kooch_render::meshlet::sync",
                guid = %guid,
                error = %error,
                "failed to load meshlet asset by GUID; said once until it resolves",
            );
        }
        return;
    }
    if resources
        .get::<AssetDatabase>()
        .is_none_or(AssetDatabase::is_empty)
    {
        tracing::error!(
            target: "kooch_render::meshlet::sync",
            meshes = referenced,
            "not one mesh in this scene loads, so nothing will draw. The asset database is \
             empty: a game started outside the editor needs KOOCH_ENGINE_ROOT to find the \
             engine's own assets",
        );
    } else {
        tracing::error!(
            target: "kooch_render::meshlet::sync",
            meshes = referenced,
            first = %first,
            "not one mesh in this scene loads, so nothing will draw",
        );
    }
}

/// Whether this GUID names a file a mesh loader can read.
fn reads_as_mesh(resources: &Resources, guid: Guid) -> bool {
    let Some(type_name) = resources
        .get::<AssetDatabase>()
        .and_then(|db| db.entry(guid).and_then(|entry| entry.type_name.clone()))
    else {
        return true;
    };
    type_name == std::any::type_name::<crate::mesh::Mesh>()
        || type_name == std::any::type_name::<MeshletMesh>()
}

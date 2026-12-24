//! Scene-builder system: ECS query → MeshInstance buffer.

use std::collections::{HashMap, HashSet};

use glam::Mat4;
use kooch_core::Guid;
use kooch_core::resource::Resources;
use kooch_ecs::entity::Entity;
use kooch_ecs::lod_force_level::LodForceLevel;
use kooch_ecs::query::Query;

use super::asset::MeshletMesh;
use super::pool::{GlobalMeshPool, GpuMeshSizes, MeshBounds, MeshDescriptor, MeshHandle};
use super::scene::{LOD_FORCE_NONE, MeshInstance};
use super::submitted::for_each_drawn;
use super::trim::{AlphaTrim, TrimPair};

/// Owns the CPU-side state that bridges the ECS to the meshlet
/// pipeline: the global mesh pool + a registry of which assets
/// (keyed by `Guid`) have already been registered.
#[derive(Default)]
pub struct MeshletPipeline {
    pool: GlobalMeshPool,
    registry: HashMap<Guid, MeshHandle>,
    /// The frame each registered GUID was last asked to draw. See [`Self::sweep`].
    asked: HashMap<Guid, u32>,
    /// Meshes a compute pass writes. Their producer frees them, never the sweep: only the GPU
    /// holds their data, so a swept one could not be uploaded back.
    owned: HashSet<Guid>,
    /// Counts up for the life of the process, bumped once per sweep.
    frame: u32,
    /// Which masked pairs draw a cut mesh instead of discarding per pixel (#452).
    pub trim: AlphaTrim,
    /// A mesh with no meshlets that free instance slots point at (#2014). Kept by the repack.
    empty: Option<u32>,
    /// Bumped whenever a registered GUID's mesh id changes: a row kept from an earlier frame
    /// (#2014) names a stale id after it.
    generation: u32,
}

/// Frames a mesh may go unasked before its slot goes back to the pool (#1589).
///
/// 🔴 The whole defence against thrash. Evicting on the first unasked frame would re-upload a mesh
/// every time a renderer blinks — the reallocation storm #1558 measured and removed. One second at
/// 60 Hz, the same threshold the shadow page pool evicts on.
pub const MESH_MAX_AGE: u32 = 60;

impl MeshletPipeline {
    pub fn new() -> Self {
        Self::default()
    }

    /// A mesh with no meshlets, for an instance slot nothing holds: it culls to nothing in every
    /// pass. Reserved once, and carried through every repack.
    pub fn empty_mesh(&mut self) -> u32 {
        if let Some(id) = self.empty {
            return id;
        }
        let id = self
            .pool
            .reserve_gpu(GpuMeshSizes::default(), MeshBounds::default())
            .mesh_id;
        self.empty = Some(id);
        id
    }

    pub fn pool_mut(&mut self) -> &mut GlobalMeshPool {
        &mut self.pool
    }

    pub fn pool(&self) -> &GlobalMeshPool {
        &self.pool
    }

    pub fn registered_count(&self) -> u32 {
        self.registry.len() as u32
    }

    /// Returns the `MeshHandle` previously assigned to `guid`, or
    /// `None` if the asset has not been registered with the pool yet.
    pub fn lookup(&self, guid: Guid) -> Option<MeshHandle> {
        self.registry.get(&guid).copied()
    }

    /// Registers `mesh` under `guid` and returns the resulting
    /// `MeshHandle`. Idempotent — repeat calls with the same `guid`
    /// return the cached pool entry without re-uploading.
    pub fn register_mesh(&mut self, guid: Guid, mesh: &MeshletMesh) -> MeshHandle {
        if let Some(cached) = self.registry.get(&guid).copied() {
            return cached;
        }
        let mesh_handle = self.pool.register(mesh);
        self.registry.insert(guid, mesh_handle);
        mesh_handle
    }

    /// Registers `mesh` under `guid`, replacing whatever was there.
    ///
    /// The previous copy's ranges go back to the pool's free lists first, so a republished mesh of
    /// the same size lands in the slot it just vacated and the pool does not grow at all — which
    /// is the case that matters, because a drag republishes the same topology every frame (#1087).
    pub fn replace_mesh(&mut self, guid: Guid, mesh: &MeshletMesh) -> MeshHandle {
        if let Some(stale) = self.registry.get(&guid).copied() {
            self.pool.release(stale.mesh_id);
            self.generation = self.generation.wrapping_add(1);
        }
        self.owned.remove(&guid);
        let mesh_handle = self.pool.register(mesh);
        self.registry.insert(guid, mesh_handle);
        // 🔴 Publishing counts as asking. A renderer spawned with its mesh has no GlobalTransform
        // until the next propagation, and a GUID never asked was swept that same frame — for ever,
        // since a generated mesh has no file to load back.
        self.asked.insert(guid, self.frame);
        self.defragment();
        mesh_handle
    }

    /// Reserves ranges under `guid` for a compute pass to fill, replacing whatever it held, and
    /// returns where they start.
    pub fn reserve_gpu(
        &mut self,
        guid: Guid,
        sizes: GpuMeshSizes,
        bounds: MeshBounds,
    ) -> Option<MeshDescriptor> {
        if let Some(stale) = self.registry.get(&guid).copied() {
            self.pool.release(stale.mesh_id);
            self.registry.remove(&guid);
            self.owned.remove(&guid);
            self.generation = self.generation.wrapping_add(1);
        }
        if !self.pool.admits(sizes) {
            return None;
        }
        let handle = self.pool.reserve_gpu(sizes, bounds);
        self.registry.insert(guid, handle);
        self.owned.insert(guid);
        self.pool
            .mesh_descriptors
            .get(handle.mesh_id as usize)
            .copied()
    }

    /// Frees a mesh [`Self::reserve_gpu`] took. A GUID it did not take is left alone.
    pub fn release_gpu(&mut self, guid: Guid) {
        if !self.owned.remove(&guid) {
            return;
        }
        if let Some(handle) = self.registry.remove(&guid) {
            self.pool.release(handle.mesh_id);
        }
        self.asked.remove(&guid);
    }

    /// Records this frame's ask and releases whatever has gone unasked for [`MESH_MAX_AGE`].
    /// Returns the GUIDs whose slots went back to the pool, so the caller can drop their assets
    /// too — the pool is the GPU half and `Assets<MeshletMesh>` is the other.
    ///
    /// 🔴 Must run before the frame's instances are built. `GlobalMeshPool::release` hands the
    /// `mesh_id` out again on the very next `register`, so the GUID leaves `registry` in the same
    /// breath and nothing is left resolving it.
    pub fn sweep(&mut self, referenced: &[Guid], max_age: u32) -> Vec<Guid> {
        self.frame = self.frame.wrapping_add(1);
        // 🔴 A cut is published under its own GUID and no renderer names it, so without this it
        // aged out a second after it was baked and the instance fell back to the uncut mesh in
        // silence — and `AlphaTrim` remembered it, so it was never cut again.
        let cuts: Vec<Guid> = self.trim.cuts_of(referenced).collect();
        for guid in referenced.iter().chain(&cuts) {
            self.asked.insert(*guid, self.frame);
        }
        // The age is coarse, so the registry is scanned a quarter of it apart, not every frame:
        // with thousands of planet blocks registered the scan was 0.24 ms a frame (#2013).
        if self.frame % (max_age / 4).max(1) != 0 {
            return Vec::new();
        }
        // A GUID asked for but never registered (a file that never loaded) has no slot to age out
        // of, and stayed in `asked` for good.
        let frame = self.frame;
        let registry = &self.registry;
        self.asked.retain(|guid, last| {
            registry.contains_key(guid) || frame.saturating_sub(*last) <= max_age
        });
        let stale: Vec<Guid> = self
            .registry
            .keys()
            .filter(|guid| !self.owned.contains(*guid))
            .filter(|guid| {
                let last = self.asked.get(*guid).copied().unwrap_or(0);
                self.frame.saturating_sub(last) > max_age
            })
            .copied()
            .collect();
        for guid in &stale {
            if let Some(handle) = self.registry.remove(guid) {
                self.pool.release(handle.mesh_id);
            }
            self.asked.remove(guid);
        }
        // 🔴 A scene change releases most of the pool at once, and holes nothing asks for are never
        // refilled: 7.2 MB of holes were held for 170 KB of live meshes. Safe here for the same
        // reason the release is — the registry is repointed before any instance is built.
        if !stale.is_empty() {
            self.trim.forget(&stale);
            self.defragment();
        }
        stale
    }

    /// Repacks the pool once its holes outweigh what is in use.
    ///
    /// Fires when edits keep changing a mesh's size and leave holes nothing fits in, or when a
    /// producer's GPU meshes churn (#773). It re-uploads every CPU mesh and moves every GPU one,
    /// so it waits until the holes outweigh what is live.
    pub(crate) fn defragment(&mut self) {
        let free = self.pool.free_bytes();
        if free <= self.pool.byte_size().saturating_sub(free) {
            return;
        }
        let region = self.pool.region();
        self.repack(region);
    }

    /// Gives the producer region `size` (#2076). True when the producer lost what it wrote: only
    /// its ids lead the arrays, since its payload is the producer's own buffers (#2078).
    pub fn set_region(&mut self, size: Option<super::pool::RegionSize>) -> bool {
        match (self.pool.region(), size) {
            (old, new) if old == new => false,
            (Some(old), Some(new)) if old.meshes == new.meshes => {
                self.pool.resize_region(new);
                false
            }
            // A bigger region starts at 0 like the old one, and the mirror pins its spans.
            (Some(old), Some(new)) if new.meshes > old.meshes => {
                self.repack(size);
                false
            }
            _ => {
                self.repack(size);
                true
            }
        }
    }

    pub fn region(&self) -> Option<super::pool::RegionSize> {
        self.pool.region()
    }

    fn repack(&mut self, region: Option<super::pool::RegionSize>) {
        self.generation = self.generation.wrapping_add(1);
        let live: Vec<(Guid, u32)> = self
            .registry
            .iter()
            .map(|(guid, handle)| (*guid, handle.mesh_id))
            .collect();
        let mut ids: Vec<u32> = live.iter().map(|(_, id)| *id).collect();
        ids.extend(self.empty);
        let mut moved = self.pool.retain_with(&ids, region);
        if self.empty.is_some() {
            self.empty = moved.pop().flatten();
        }
        for ((guid, _), moved) in live.iter().zip(moved) {
            match moved {
                Some(mesh_id) => self.registry.insert(*guid, MeshHandle { mesh_id }),
                None => self.registry.remove(guid),
            };
        }
    }

    /// Changes whenever a registered GUID may name another mesh id.
    pub(crate) fn generation(&self) -> u32 {
        self.generation
    }

    /// Bytes the pool is holding in holes, waiting for a mesh that fits.
    pub fn dead_bytes(&self) -> u64 {
        self.pool.free_bytes()
    }

    /// Walks the ECS query and returns every distinct `Guid` referenced by a visible
    /// `MeshRenderer`. Useful as the input to "ensure all referenced meshes are GPU-resident" —
    /// duplicates collapse, order is unspecified.
    pub fn collect_referenced_guids(&self, resources: &Resources) -> Vec<Guid> {
        use std::collections::HashSet;
        let mut seen: HashSet<Guid> = HashSet::new();
        for_each_drawn(resources, |_, renderer, _| {
            if !renderer.visible {
                return;
            }
            if let Some(guid) = renderer.mesh {
                seen.insert(guid);
            }
        });
        seen.into_iter().collect()
    }

    /// Every visible (mesh, material) whose shader masks by uv alone (#452), each once.
    pub fn collect_trim_pairs(&self, resources: &Resources) -> Vec<TrimPair> {
        let Some(materials) = resources.get::<crate::material::MaterialPipeline>() else {
            return Vec::new();
        };
        let mut out: Vec<TrimPair> = Vec::new();
        for_each_drawn(resources, |_, renderer, _| {
            let (Some(mesh), Some(material)) = (renderer.mesh, renderer.material) else {
                return;
            };
            let known = out
                .iter()
                .any(|pair| pair.mesh == mesh && pair.material == material);
            if !renderer.visible || known || self.lookup(mesh).is_none() {
                return;
            }
            let Some(slot) = materials.lookup(material) else {
                return;
            };
            // Transparent counts too, and gains the most: every fragment it drops is one that never
            // reaches the layers. What it needs is a coverage that cannot move, which `still` is.
            let cuttable = |surface: &crate::material::SurfaceSource| {
                surface.still && (surface.masked || surface.kind.blends())
            };
            if !materials
                .slot_surface(slot)
                .is_some_and(|(_, surface)| cuttable(surface))
            {
                return;
            }
            out.push(TrimPair {
                mesh,
                material,
                slot,
                stamp: materials.slot_stamp(slot),
            });
        });
        out
    }

    /// Walks `Query<&MeshRenderer, &GlobalTransform>` from the ECS world (`resources`) and returns
    /// the per-frame `MeshInstance` slice the scene cull dispatch should consume.
    pub fn collect_scene_instances(&self, resources: &Resources) -> Vec<MeshInstance> {
        self.collect_scene_instances_with_entities(resources).0
    }

    /// The same walk, with the entity each instance came from (#481).
    pub fn collect_scene_instances_with_entities(
        &self,
        resources: &Resources,
    ) -> (Vec<MeshInstance>, Vec<super::DrawKey>) {
        let materials = resources.get::<crate::material::MaterialPipeline>();
        // Side-channel lookup of optional LodForceLevel components. The MeshRenderer query is the
        // primary walk; per-entity we do a separate point query for LodForceLevel so absence costs
        // nothing (most entities don't carry the override).
        let lod_force_lookup = collect_lod_force_levels(resources);
        let mut out = Vec::new();
        let mut entities = Vec::new();
        // Kept apart and appended last: a cull is handed the opaque ones alone (#452).
        let mut transparent = Vec::new();
        for_each_drawn(resources, |key, renderer, matrix| {
            let Some(mut instance) = self.instance(key, renderer, matrix, materials) else {
                return;
            };
            if let Some(&level) = lod_force_lookup.get(&key.0) {
                instance.lod_force_level = level as i32;
            }
            match instance.flags & crate::meshlet::scene::INSTANCE_TRANSPARENT {
                0 => {
                    out.push(instance);
                    entities.push(key);
                }
                _ => transparent.push((instance, key)),
            }
        });
        for (instance, key) in transparent {
            out.push(instance);
            entities.push(key);
        }
        (out, entities)
    }

    /// One renderer's row, or `None` while it is hidden or its mesh is not in the pool.
    pub(crate) fn instance(
        &self,
        key: super::DrawKey,
        renderer: &kooch_ecs::mesh_renderer::MeshRenderer,
        matrix: &glam::Mat4,
        materials: Option<&crate::material::MaterialPipeline>,
    ) -> Option<MeshInstance> {
        if !renderer.visible {
            return None;
        }
        let guid = renderer.mesh?;
        let mesh_handle = self.lookup(guid)?;
        // The hull cut around the coverage (#452). Until one is built the mesh draws as it was,
        // so a pair that cannot be cut is never left undrawn; the material cuts per pixel either way.
        let cut = renderer
            .material
            .and_then(|material| self.trim.mesh_for(guid, material))
            .and_then(|trimmed| self.lookup(trimmed));
        let mesh_id = cut.unwrap_or(mesh_handle).mesh_id;
        let mut instance = self.template(renderer, materials);
        instance.transform = matrix.to_cols_array_2d();
        instance.mesh_id = mesh_id;
        instance.tint = tint(key);
        if renderer.emits_light {
            instance.flags |= crate::meshlet::scene::INSTANCE_EMITS_LIGHT;
        }
        Some(instance)
    }

    /// The row `renderer` draws with, at the origin and with no mesh: material, shadow flags,
    /// layers. A producer region's rows copy it (#2076).
    pub(crate) fn template(
        &self,
        renderer: &kooch_ecs::mesh_renderer::MeshRenderer,
        materials: Option<&crate::material::MaterialPipeline>,
    ) -> MeshInstance {
        let material_id = match materials {
            Some(mp) => mp.lookup_or_fallback(renderer.material),
            None => crate::material::FALLBACK_MATERIAL_ID,
        };
        let mut instance = MeshInstance::new(Mat4::IDENTITY, 0, material_id);
        instance.lod_force_level = LOD_FORCE_NONE;
        // Without this the receive flag was written and never read: unticking it in the Inspector
        // changed nothing at all.
        instance.flags = match renderer.receive_shadows {
            true => crate::meshlet::scene::INSTANCE_RECEIVES_SHADOWS,
            false => 0,
        };
        if !renderer.cast_shadows {
            instance.flags |= crate::meshlet::scene::INSTANCE_CASTS_NO_SHADOW;
        }
        instance.layers = renderer.layer_mask();
        let see_through = materials
            .and_then(|mp| mp.slot_surface(material_id))
            .is_some_and(|(_, s)| s.kind.blends());
        if see_through {
            instance.flags |= crate::meshlet::scene::INSTANCE_TRANSPARENT;
        }
        instance
    }
}

/// Snapshot every entity that carries a [`LodForceLevel`] component into a hashmap so the
/// scene-instance collector can stamp the override on the matching `MeshInstance`. Empty when no
/// entity uses the LOD inspector.
fn collect_lod_force_levels(resources: &Resources) -> HashMap<Entity, u32> {
    let mut out = HashMap::new();
    let query = Query::<&LodForceLevel>::new(resources);
    query.for_each_entity(|entity, force| {
        out.insert(entity, force.level);
    });
    out
}

/// Convenience: identity transform + a fresh material id 0. Used by
/// callers that want to spawn a default instance without building one
/// by hand.
pub fn instance_at_origin(mesh_id: u32) -> MeshInstance {
    MeshInstance::new(Mat4::IDENTITY, mesh_id, 0)
}

/// A [`super::DrawKey`] as one word for the Instance IDs view; the shader hashes it again.
pub(crate) fn tint((entity, part): super::DrawKey) -> u32 {
    entity.index().wrapping_mul(0x9E37_79B1) ^ part.wrapping_mul(0x85EB_CA6B)
}

#[cfg(test)]
mod tests;

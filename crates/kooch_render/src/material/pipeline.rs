//! `MaterialPipeline` — CPU-side coordinator that mirrors `Assets<Material>` into the GPU
//! [`MaterialPool`].

use std::borrow::Cow;
use std::collections::HashMap;

use kooch_core::Guid;
use kooch_core::asset_database::AssetDatabase;
use kooch_core::asset_loader::AssetServer;
use kooch_core::assets::Assets;
use kooch_core::resource::Resources;

use super::{
    Material, MaterialParams, MaterialPool, MaterialTexturePool, PackedParams, Shader, TextureRef,
    texture_shapes,
};
use crate::texture::Image;

mod surfaces;
mod textures;

pub use surfaces::SurfaceSource;
pub use textures::TextureReimports;

/// Static type name [`AssetEntry`s carry] when their loader is
/// [`MaterialLoader`](super::MaterialLoader).
pub const MATERIAL_TYPE_NAME: &str = "kooch_render::material::asset::Material";

/// Default capacity of the GPU pool. The shader hard-codes a runtime-sized `array<MaterialParams>`
/// so this is just the upper bound on registered materials per session — bumping it is a no-op
/// other than a slightly larger storage buffer at startup.
pub const DEFAULT_CAPACITY: u32 = 256;

/// Index of the implicit white-diffuse fallback material. Reserved
/// at construction so resolving a missing GUID always lands on a
/// well-defined slot instead of reading uninitialised memory.
pub const FALLBACK_MATERIAL_ID: u32 = 0;

/// One number for everything a slot draws with: its parameters, its textures and its shader.
fn stamp_of(params: &MaterialParams, packed: &PackedParams, shader: Option<Guid>) -> u64 {
    use std::hash::{Hash, Hasher};
    let mut hasher = std::collections::hash_map::DefaultHasher::new();
    bytemuck::bytes_of(params).hash(&mut hasher);
    bytemuck::cast_slice::<f32, u8>(&packed.values).hash(&mut hasher);
    packed.textures.hash(&mut hasher);
    shader.hash(&mut hasher);
    hasher.finish()
}

/// Coordinates the GPU material pool with the CPU asset storage.
pub struct MaterialPipeline {
    pool: MaterialPool,
    /// GPU texture store + per-material bind group factory for the
    /// two-pass material shader. Populated during sync alongside `pool`.
    texture_pool: MaterialTexturePool,
    /// Set when a sync dropped textures, until [`Self::take_released`] reads it.
    released: bool,
    registry: HashMap<Guid, u32>,
    /// Per-slot textures in group-4 order, parallel to the GPU pool slots: the PBR maps, or a custom
    /// shader's declared textures. The render builds each material's bind group from it.
    slot_textures: Vec<Vec<TextureRef>>,
    /// Per-slot shader, parallel to `slot_textures`. `None` is the default surface.
    slot_shaders: Vec<Option<Guid>>,
    /// Per slot, a hash of what it was last registered with. The geometry trim (#452) cuts against
    /// values, so it has to know when they move.
    slot_stamps: Vec<u64>,
    /// Per slot, its glow in display units (#2208).
    slot_glows: Vec<glam::Vec3>,
    /// Every shader a registered material names, as last loaded.
    surfaces: HashMap<Guid, SurfaceSource>,
    /// The revision each shader was last refused at, so a broken edit is reported once.
    refused: HashMap<Guid, u64>,
    /// How often each texture was reimported: what an array built from it compares.
    reimported: HashMap<Guid, u64>,
    /// Index of the next free slot to hand out. Starts at 1 because
    /// slot 0 is the white-diffuse fallback.
    next_slot: u32,
    capacity: u32,
}

impl MaterialPipeline {
    /// Builds a fresh pipeline with `DEFAULT_CAPACITY` slots and the fallback material
    /// pre-installed at slot 0. Uploads `capacity` copies of the white-diffuse default to the GPU
    /// so reads from any unused slot are well-defined.
    pub fn new(device: &wgpu::Device, queue: &wgpu::Queue) -> Self {
        Self::with_capacity(device, queue, DEFAULT_CAPACITY)
    }

    /// Capacity-explicit constructor. `capacity` must be ≥ 1 — slot 0
    /// is always the fallback.
    pub fn with_capacity(device: &wgpu::Device, queue: &wgpu::Queue, capacity: u32) -> Self {
        assert!(capacity >= 1, "MaterialPipeline capacity must be >= 1");
        let initial = vec![MaterialParams::default(); capacity as usize];
        let pool = MaterialPool::new(device, &initial);
        let texture_pool = MaterialTexturePool::new(device, queue);
        // Slot 0 = fallback material, references no textures.
        let slot_textures = vec![PackedParams::default_surface(&Material::default()).textures];
        Self {
            pool,
            texture_pool,
            released: false,
            registry: HashMap::new(),
            slot_textures,
            slot_shaders: vec![None],
            slot_stamps: vec![0],
            slot_glows: vec![glam::Vec3::ZERO],
            surfaces: HashMap::new(),
            refused: HashMap::new(),
            reimported: HashMap::new(),
            next_slot: 1,
            capacity,
        }
    }

    /// Returns the current slot count (registered materials + fallback).
    pub fn registered_count(&self) -> u32 {
        self.registry.len() as u32
    }

    /// Sets how many samples the material sampler takes along the long axis of a footprint, and
    /// reports whether it changed.
    pub fn set_anisotropy(&mut self, device: &wgpu::Device, samples: u16) -> bool {
        self.texture_pool.set_anisotropy(device, samples)
    }

    /// Uploads a texture straight into the pool under `guid`.
    pub fn register_texture(
        &mut self,
        device: &wgpu::Device,
        queue: &wgpu::Queue,
        guid: Guid,
        image: &Image,
    ) {
        self.texture_pool.register(device, queue, guid, image);
    }

    /// Read-only handle to the underlying GPU pool.
    pub fn pool(&self) -> &MaterialPool {
        &self.pool
    }

    /// Returns the slot previously assigned to `guid`, or `None` if
    /// the material has not been registered yet.
    pub fn lookup(&self, guid: Guid) -> Option<u32> {
        self.registry.get(&guid).copied()
    }

    /// Resolves `guid` to its slot, falling back to
    /// [`FALLBACK_MATERIAL_ID`] when the GUID is unknown. Used by
    /// the meshlet scene system when assembling `MeshInstance`s.
    pub fn lookup_or_fallback(&self, guid: Option<Guid>) -> u32 {
        let Some(g) = guid else {
            return FALLBACK_MATERIAL_ID;
        };
        match self.registry.get(&g) {
            Some(&slot) => slot,
            None => {
                tracing::debug!(
                    target: "kooch_render::material::sync",
                    guid = %g,
                    registered = self.registry.len(),
                    "lookup_or_fallback miss; using FALLBACK_MATERIAL_ID",
                );
                FALLBACK_MATERIAL_ID
            }
        }
    }

    /// Writes `material`'s packed params into the GPU pool and records the assigned slot under
    /// `guid`. Idempotent: calling twice with the same GUID returns the existing slot and
    /// **upgrades the GPU contents** so live edits land without a new slot allocation.
    pub fn register(&mut self, queue: &wgpu::Queue, guid: Guid, material: &Material) -> u32 {
        let params = material.to_params();
        let packed = self.pack(material);
        // Before the map's mean, which cuts no geometry.
        let stamp = stamp_of(&params, &packed, material.shader);
        // A custom shader reads the map as it likes, or not at all.
        let map = material.albedo.filter(|_| material.shader.is_none());
        let mean = map.and_then(|guid| self.texture_pool.mean(guid));
        let params = mean.map_or(params, |mean| params.with_mean(mean));
        if let Some(&slot) = self.registry.get(&guid) {
            self.pool.write(queue, slot, &params);
            self.pool.write_values(queue, slot, &packed.values);
            self.slot_textures[slot as usize] = packed.textures;
            self.slot_shaders[slot as usize] = material.shader;
            self.slot_stamps[slot as usize] = stamp;
            self.slot_glows[slot as usize] = params.glow();
            tracing::debug!(
                target: "kooch_render::material::sync",
                guid = %guid,
                slot,
                "MaterialPipeline.register: refreshed existing slot",
            );
            return slot;
        }
        if self.next_slot >= self.capacity {
            tracing::warn!(
                target: "kooch_render::material::sync",
                guid = %guid,
                capacity = self.capacity,
                "MaterialPipeline pool full; falling back to slot 0",
            );
            return FALLBACK_MATERIAL_ID;
        }
        let slot = self.next_slot;
        self.next_slot += 1;
        self.pool.write(queue, slot, &params);
        self.pool.write_values(queue, slot, &packed.values);
        self.registry.insert(guid, slot);
        debug_assert_eq!(
            self.slot_textures.len(),
            slot as usize,
            "slot_textures must stay parallel to sequential slot allocation",
        );
        self.slot_textures.push(packed.textures);
        self.slot_shaders.push(material.shader);
        self.slot_stamps.push(stamp);
        self.slot_glows.push(params.glow());
        tracing::debug!(
            target: "kooch_render::material::sync",
            guid = %guid,
            slot,
            registered = self.registry.len(),
            "MaterialPipeline.register: assigned new slot",
        );
        slot
    }

    /// What `material` uploads: its shader's parameters when that shader is loaded, the PBR maps
    /// otherwise — the same surface the render picks for it.
    fn pack(&self, material: &Material) -> PackedParams {
        match material.shader.and_then(|guid| self.surfaces.get(&guid)) {
            Some(surface) => PackedParams::for_shader(material, &surface.params),
            None => PackedParams::default_surface(material),
        }
    }

    /// Read-only handle to the texture pool, for building per-material
    /// bind groups in the two-pass render path.
    /// Whether a sync dropped textures since the last call — so the frame can hand the freed heap
    /// back to the OS once, however many sweeps released (#1589).
    pub fn take_released(&mut self) -> bool {
        std::mem::take(&mut self.released)
    }

    /// What materials hold on the device: every uploaded texture, plus the pool's two buffers.
    pub fn device_bytes(&self) -> u64 {
        self.texture_pool.device_bytes() + self.pool().device_bytes()
    }

    pub fn texture_pool(&self) -> &MaterialTexturePool {
        &self.texture_pool
    }

    /// The textures a slot binds for its own surface, in group-4 order.
    pub fn slot_texture_refs(&self, slot: u32) -> Cow<'_, [TextureRef]> {
        self.bound_textures(slot, true)
    }

    /// The group a slot binds for the pipeline that draws it: its own shader's, or the default
    /// surface's when `custom` is false.
    pub fn texture_group(&self, device: &wgpu::Device, slot: u32, custom: bool) -> wgpu::BindGroup {
        let textures = self.bound_textures(slot, custom);
        self.texture_pool
            .material_bind_group(device, slot, &textures)
    }

    /// 🔴 Always what the drawing shader declares: a slot can hold another shader's textures, after
    /// a shader edit its material was not registered over or when the default stands in for it.
    fn bound_textures(&self, slot: u32, custom: bool) -> Cow<'_, [TextureRef]> {
        let surface = self.slot_surface(slot).filter(|_| custom);
        let params = match surface {
            Some((_, surface)) => &surface.params[..],
            None => &Shader::default_surface().params,
        };
        match self.slot_textures.get(slot as usize) {
            Some(held) if held.iter().map(|t| t.shape).eq(texture_shapes(params)) => {
                Cow::Borrowed(held)
            }
            _ => Cow::Owned(TextureRef::unassigned(params).collect()),
        }
    }

    /// A hash of the values a slot was registered with: the geometry trim (#452) cuts against them
    /// and rebuilds when they move.
    pub fn slot_stamp(&self, slot: u32) -> u64 {
        self.slot_stamps.get(slot as usize).copied().unwrap_or(0)
    }

    /// The glow a slot's scalars and its map's mean ask for, in display units: no custom shader.
    pub fn slot_glow(&self, slot: u32) -> glam::Vec3 {
        self.slot_glows
            .get(slot as usize)
            .copied()
            .unwrap_or_default()
    }

    /// The custom surface a slot shades with, or `None` for the default one — including a slot
    /// whose shader has not loaded.
    pub fn slot_surface(&self, slot: u32) -> Option<(Guid, &SurfaceSource)> {
        let guid = (*self.slot_shaders.get(slot as usize)?)?;
        self.surfaces.get(&guid).map(|surface| (guid, surface))
    }

    /// Range of shading slots (`0..next_slot`) the two-pass path issues a per-material fragment
    /// pass for. Includes slot 0 (fallback white): geometry with no picked material resolves to it,
    /// so it must shade too — its branch-free fallback textures reproduce the plain look.
    pub fn shading_slots(&self) -> std::ops::Range<u32> {
        0..self.next_slot
    }

    /// Per-frame sync. Walks every [`Material`] entry the [`AssetDatabase`] knows about, resolves
    /// each GUID through the [`AssetServer`], and registers it. Idempotent — already- registered
    /// GUIDs are re-uploaded so live RON edits land without restarting the editor.
    pub fn sync_from_resources(
        &mut self,
        device: &wgpu::Device,
        queue: &wgpu::Queue,
        resources: &mut Resources,
    ) {
        let pending: Vec<Guid> = match resources.get::<AssetDatabase>() {
            Some(db) => db
                .entries_of_type(MATERIAL_TYPE_NAME)
                .map(|(guid, _)| guid)
                .collect(),
            None => return,
        };
        tracing::debug!(
            target: "kooch_render::material::sync",
            pending = pending.len(),
            type_name = MATERIAL_TYPE_NAME,
            "sync_from_resources: pending materials from AssetDatabase",
        );
        if pending.is_empty() {
            return;
        }

        let Some(mut server) = resources.remove::<AssetServer>() else {
            tracing::warn!(
                target: "kooch_render::material::sync",
                "AssetServer missing; skipping material sync",
            );
            return;
        };

        // Resolve every GUID through the server first (this populates Assets<Material> if not
        // already loaded), then in a second pass read the assets and register them.
        let mut handles: Vec<(Guid, kooch_core::assets::Handle<Material>)> =
            Vec::with_capacity(pending.len());
        for guid in &pending {
            match server.load_by_guid::<Material>(*guid, resources) {
                Ok(h) => handles.push((*guid, h)),
                Err(e) => {
                    tracing::warn!(
                        target: "kooch_render::material::sync",
                        guid = %guid,
                        error = %e,
                        "failed to load material asset by GUID",
                    );
                }
            }
        }
        resources.insert(server);

        let Some(assets) = resources.get::<Assets<Material>>() else {
            tracing::warn!(
                target: "kooch_render::material::sync",
                "Assets<Material> missing after load; aborting material sync",
            );
            return;
        };
        let mut snapshots: Vec<(Guid, Material)> = Vec::with_capacity(handles.len());
        for (guid, handle) in handles {
            match assets.get(handle) {
                Some(m) => snapshots.push((guid, m.clone())),
                None => tracing::debug!(
                    target: "kooch_render::material::sync",
                    guid = %guid,
                    "sync_from_resources: handle resolved but Assets<Material>.get returned None — material dropped from this frame's snapshot",
                ),
            }
        }

        // Before the materials, whose bounce takes their maps' means.
        self.sync_textures(device, queue, &snapshots, resources);
        self.sync_surfaces(device, &snapshots, resources);

        for (guid, mat) in snapshots {
            self.register(queue, guid, &mat);
        }
    }
}

#[cfg(test)]
mod tests;

//! Which textures the drawn materials ask for, and their upload.

use std::collections::HashSet;

use kooch_core::Guid;
use kooch_core::asset_database::AssetDatabase;
use kooch_core::asset_loader::{AssetServer, ReloadedAssets};
use kooch_core::assets::Assets;
use kooch_core::resource::Resources;

use super::MaterialPipeline;
use crate::material::texture_pool::LayerStamp;
use crate::material::{Material, ParamValue};
use crate::texture::{GpuTexture, Image, TEXTURE_ARRAY_TYPE_NAME, TextureArray, layer_pixels};

/// Textures whose `.meta` changed and have to be uploaded again.
#[derive(Debug, Default)]
pub struct TextureReimports(pub std::collections::HashSet<Guid>);

impl TextureReimports {
    /// Marks `guid` for re-upload on the next texture sync.
    pub fn queue(&mut self, guid: Guid) {
        self.0.insert(guid);
    }
}

/// Frames a texture may go unasked before it is dropped from the pool (#1589). Matches the mesh
/// sweep: a second of nothing drawing with it is a decision, not a camera wobble.
const TEXTURE_MAX_AGE: u32 = 60;

impl MaterialPipeline {
    /// Which materials something is drawing with this frame.
    ///
    /// 🔴 Two sources, and both have to be here or a texture is evicted mid-frame: a visible
    /// renderer, an entity's or a submitted one, and a `PostProcess` effect that is on and weighted above zero. The
    /// AssetDatabase is NOT a source — it lists every material file in the project, drawn or not.
    fn drawn_materials(resources: &Resources) -> HashSet<Guid> {
        use kooch_ecs::post_process::PostProcess;
        use kooch_ecs::query::Query;

        let mut asked = HashSet::new();
        crate::meshlet::for_each_drawn(resources, |_, renderer, _| {
            if let (true, Some(material)) = (renderer.visible, renderer.material) {
                asked.insert(material);
            }
        });
        if let Some(submitted) = resources.get::<crate::meshlet::Submitted>() {
            asked.extend(submitted.materials());
        }
        if let Some(ask) = resources
            .get::<crate::meshlet::GpuMeshes>()
            .and_then(crate::meshlet::GpuMeshes::region_ask)
        {
            asked.extend(ask.renderers.iter().filter_map(|r| r.material));
        }
        Query::<&PostProcess>::new(resources).for_each(|post| {
            if !post.enabled {
                return;
            }
            asked.extend(
                post.effects
                    .iter()
                    .filter_map(kooch_ecs::post_process::PostEffect::drawn),
            );
        });
        asked
    }

    /// Every texture GUID the drawn materials name.
    fn asked_textures(snapshots: &[(Guid, Material)], drawn: &HashSet<Guid>) -> HashSet<Guid> {
        let mut asked = HashSet::new();
        for (guid, mat) in snapshots.iter().filter(|(guid, _)| drawn.contains(guid)) {
            let _ = guid;
            let values = mat.values.values().filter_map(|value| match value {
                ParamValue::Texture(guid) => *guid,
                ParamValue::Number(_) => None,
            });
            asked.extend(
                [mat.albedo, mat.normal, mat.metal_roughness]
                    .into_iter()
                    .flatten()
                    .chain(values),
            );
        }
        asked
    }

    /// Loads every not-yet-uploaded texture GUID referenced by `snapshots` through the
    /// [`AssetServer`] and registers the decoded [`Image`]s in the [`MaterialTexturePool`].
    /// Deduplicates against both the current snapshot set and textures already resident.
    pub(super) fn sync_textures(
        &mut self,
        device: &wgpu::Device,
        queue: &wgpu::Queue,
        snapshots: &[(Guid, Material)],
        resources: &mut Resources,
    ) {
        // Here rather than in the render, which only has `&Resources`.
        if let Some(shading) = resources.get::<crate::quality::ShadingSettings>().copied()
            && self.texture_pool.set_anisotropy(device, shading.anisotropy)
        {
            tracing::info!(
                target: "kooch_render::material",
                samples = shading.anisotropy,
                "material sampler anisotropy changed",
            );
        }

        self.texture_pool.advance(device, queue);
        // A re-import is a texture the pool must forget before it can
        // ask whether it has it. Drained rather than read, so one edit
        // costs one re-upload.
        if let Some(reimports) = resources.get_mut::<TextureReimports>() {
            for guid in reimports.0.drain() {
                self.texture_pool.evict(guid);
                *self.reimported.entry(guid).or_default() += 1;
            }
        }
        // 🔴 Demand, not inventory (#1589): only what something draws with, or the next sync would
        // upload again whatever the sweep evicts.
        let drawn = Self::drawn_materials(resources);
        let asked = Self::asked_textures(snapshots, &drawn);
        let evicted = self.texture_pool.sweep(&asked, TEXTURE_MAX_AGE);
        if !evicted.is_empty() {
            self.released = true;
            // The upload is the VRAM half; the decoded `Image` is the RAM one.
            if let Some(mut server) = resources.remove::<AssetServer>() {
                for guid in &evicted {
                    server.unload_by_guid::<Image>(*guid, resources);
                }
                resources.insert(server);
            }
            tracing::debug!(
                target: "kooch_render::material::sync",
                evicted = evicted.len(),
                live = self.texture_pool.len(),
                "evicted textures nothing is drawing with",
            );
        }
        let (arrays, asked): (Vec<Guid>, Vec<Guid>) = asked
            .into_iter()
            .partition(|&guid| is_array(guid, resources));
        for guid in arrays {
            self.sync_array(device, queue, guid, resources);
        }
        let pending: Vec<Guid> = asked
            .iter()
            .copied()
            .filter(|guid| !self.texture_pool.contains(*guid))
            .collect();
        if pending.is_empty() {
            return;
        }

        let Some(mut server) = resources.remove::<AssetServer>() else {
            tracing::warn!(
                target: "kooch_render::material::sync",
                "AssetServer missing; skipping texture sync",
            );
            return;
        };
        let mut handles: Vec<(Guid, kooch_core::assets::Handle<Image>)> =
            Vec::with_capacity(pending.len());
        for guid in &pending {
            match server.load_by_guid::<Image>(*guid, resources) {
                Ok(h) => handles.push((*guid, h)),
                Err(e) => tracing::warn!(
                    target: "kooch_render::material::sync",
                    guid = %guid,
                    error = %e,
                    "failed to load texture image by GUID",
                ),
            }
        }
        resources.insert(server);

        let Some(images) = resources.get::<Assets<Image>>() else {
            tracing::warn!(
                target: "kooch_render::material::sync",
                "Assets<Image> missing after load; aborting texture sync",
            );
            return;
        };
        for (guid, handle) in handles {
            match images.get(handle) {
                Some(img) => self.texture_pool.register(device, queue, guid, img),
                None => tracing::debug!(
                    target: "kooch_render::material::sync",
                    guid = %guid,
                    "texture handle resolved but Assets<Image>.get returned None",
                ),
            }
        }
    }

    /// Builds the array `guid` names unless the pool holds it with these very layers. One layer is
    /// decoded at a time: a palette's worth of images at once is hundreds of MiB.
    fn sync_array(
        &mut self,
        device: &wgpu::Device,
        queue: &wgpu::Queue,
        guid: Guid,
        resources: &mut Resources,
    ) {
        let Some(mut server) = resources.remove::<AssetServer>() else {
            return;
        };
        let handle = server.load_by_guid::<TextureArray>(guid, resources);
        let layers = handle.ok().and_then(|handle| {
            let arrays = resources.get::<Assets<TextureArray>>()?;
            Some(arrays.get(handle)?.layers.clone())
        });
        if let Some(layers) = layers {
            let reloaded = resources.get::<ReloadedAssets>();
            let known = resources.get::<AssetDatabase>();
            let stamps: Vec<LayerStamp> = layers
                .iter()
                .map(|&layer| {
                    // Zero for a file the project does not have, so the array is built again once
                    // it does.
                    let revision = |guid| {
                        known.and_then(|db| db.entry(guid))?;
                        let reimports = self.reimported.get(&guid).copied().unwrap_or(0);
                        Some(1 + reimports + reloaded.map_or(0, |r| r.revision(guid)))
                    };
                    (layer, layer.and_then(revision).unwrap_or(0))
                })
                .collect();
            if !self.texture_pool.holds_array(guid, &stamps) {
                // Dropped first, so the old one and its replacement never share the memory.
                self.released |= self.texture_pool.evict(guid);
                let built = build_array(device, queue, guid, &layers, &mut server, resources);
                self.texture_pool
                    .register_array(device, queue, guid, built, stamps);
            }
        }
        resources.insert(server);
    }
}

fn is_array(guid: Guid, resources: &Resources) -> bool {
    resources
        .get::<AssetDatabase>()
        .and_then(|db| db.entry(guid))
        .is_some_and(|entry| entry.type_name.as_deref() == Some(TEXTURE_ARRAY_TYPE_NAME))
}

/// Uploads each of `layers` at the size and format of the first one that loads; `None` without one.
fn build_array(
    device: &wgpu::Device,
    queue: &wgpu::Queue,
    guid: Guid,
    layers: &[Option<Guid>],
    server: &mut AssetServer,
    resources: &mut Resources,
) -> Option<GpuTexture> {
    let allowed = device.limits().max_texture_array_layers;
    if layers.len() > allowed as usize {
        tracing::error!(
            target: "kooch_render::material::sync",
            array = %guid,
            "a texture array holds {} layers and this device allows {allowed}",
            layers.len(),
        );
        return None;
    }
    let mut array: Option<GpuTexture> = None;
    let mut blank: Vec<u32> = Vec::new();
    for (index, layer) in (0u32..).zip(layers) {
        let pixels = layer.and_then(|layer| {
            let handle = server.load_by_guid::<Image>(layer, resources);
            let pixels = handle.ok().and_then(|handle| {
                let image = resources.get::<Assets<Image>>()?.get(handle)?;
                let array = array.get_or_insert_with(|| {
                    let size = wgpu::Extent3d {
                        width: image.width,
                        height: image.height,
                        depth_or_array_layers: layers.len() as u32,
                    };
                    GpuTexture::array(device, size, image.format.wgpu())
                });
                layer_pixels(image, array.size.width, array.size.height)
            });
            server.unload_by_guid::<Image>(layer, resources);
            if pixels.is_none() {
                tracing::warn!(
                    target: "kooch_render::material::sync",
                    array = %guid,
                    texture = %layer,
                    "layer {index} did not load; it is white",
                );
            }
            pixels
        });
        match (&array, pixels) {
            (Some(array), Some(pixels)) => array.write_layer(queue, index, &pixels),
            _ => blank.push(index),
        }
    }
    let array = array?;
    if !blank.is_empty() {
        let white = vec![255; (array.size.width * array.size.height * 4) as usize];
        for index in blank {
            array.write_layer(queue, index, &white);
        }
    }
    Some(array)
}

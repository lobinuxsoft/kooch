//! The shaders the registered materials name, as the render last accepted them.

use std::collections::HashSet;

use kooch_core::Guid;
use kooch_core::asset_loader::{AssetServer, ReloadedAssets};
use kooch_core::assets::Assets;
use kooch_core::resource::Resources;

use super::MaterialPipeline;
use crate::material::{Material, Shader, ShaderKind, ShaderParam, texture_budget, texture_shapes};
use crate::meshlet::{validate_post, validate_sky, validate_surface};

/// A surface shader's source as the render last saw it.
#[derive(Clone, Debug)]
pub struct SurfaceSource {
    /// [`ReloadedAssets`]' revision the source was copied at.
    pub revision: u64,
    pub source: std::sync::Arc<str>,
    /// The declared parameters, in packing order.
    pub params: std::sync::Arc<[ShaderParam]>,
    /// The WGSL generated from `params`, composed ahead of `source`.
    pub params_wgsl: std::sync::Arc<str>,
    /// Which pass builds it: a post-process never reaches the surface path.
    pub kind: ShaderKind,
    /// Assigns `alpha_clip`: rasterised in the masked bin (#452).
    pub masked: bool,
    /// Masks by uv and textures alone, so the cut can become geometry (#452).
    pub still: bool,
}

impl SurfaceSource {
    fn new(shader: &Shader, revision: u64) -> Self {
        Self {
            revision,
            source: shader.source.as_str().into(),
            params: shader.params.clone().into(),
            params_wgsl: shader.params_wgsl().into(),
            kind: shader.kind,
            masked: shader.masked(),
            still: shader.masks_still(),
        }
    }

    /// Whether a device with `limits` can draw it, or why not.
    fn check(&self, limits: &wgpu::Limits) -> Result<(), String> {
        let declared = texture_shapes(&self.params).count();
        let allowed = texture_budget(limits);
        if declared > allowed as usize {
            return Err(format!(
                "it declares {declared} textures and this device allows {allowed} a surface"
            ));
        }
        match self.kind {
            // Neither the UI's frame nor the terrain's generation is composed here.
            ShaderKind::Ui | ShaderKind::Terrain | ShaderKind::Volume => Ok(()),
            ShaderKind::PostProcess => validate_post(&self.params_wgsl, &self.source),
            ShaderKind::Sky => validate_sky(&self.params_wgsl, &self.source),
            _ => validate_surface(&self.params_wgsl, &self.source),
        }
    }
}

impl MaterialPipeline {
    /// Makes `shader` the surface of every material naming `guid`, without an asset behind it — a
    /// shader generated at runtime, or a test's. Register the materials after it: their parameters
    /// are packed against it.
    pub fn add_shader(&mut self, guid: Guid, shader: &Shader) {
        // A new revision each time, or the pipelines of the shader it replaces would stand.
        let revision = self.surfaces.get(&guid).map_or(0, |s| s.revision + 1);
        self.surfaces
            .insert(guid, SurfaceSource::new(shader, revision));
    }

    /// Loads every shader the materials name and copies a source out whenever its revision moved,
    /// which is what tells the render to rebuild that shader's pipelines.
    pub(super) fn sync_surfaces(
        &mut self,
        device: &wgpu::Device,
        snapshots: &[(Guid, Material)],
        resources: &mut Resources,
    ) {
        let named: HashSet<Guid> = snapshots.iter().filter_map(|(_, m)| m.shader).collect();
        self.surfaces.retain(|guid, _| named.contains(guid));
        if named.is_empty() {
            return;
        }
        let Some(mut server) = resources.remove::<AssetServer>() else {
            return;
        };
        let handles: Vec<_> = named
            .into_iter()
            .filter_map(
                |guid| match server.load_by_guid::<Shader>(guid, resources) {
                    Ok(handle) => Some((guid, handle)),
                    Err(e) => {
                        tracing::warn!(
                            target: "kooch_render::material::sync",
                            guid = %guid,
                            error = %e,
                            "failed to load shader; its materials use the default surface",
                        );
                        None
                    }
                },
            )
            .collect();
        resources.insert(server);

        let (Some(shaders), reloaded) = (
            resources.get::<Assets<Shader>>(),
            resources.get::<ReloadedAssets>(),
        ) else {
            return;
        };
        for (guid, handle) in handles {
            let revision = reloaded.map_or(0, |r| r.revision(guid));
            let known = self.surfaces.get(&guid).map(|s| s.revision);
            if known == Some(revision) || self.refused.get(&guid) == Some(&revision) {
                continue;
            }
            let Some(shader) = shaders.get(handle) else {
                continue;
            };
            let surface = SurfaceSource::new(shader, revision);
            // 🔴 Refused here, before any pass sees it: every pass then draws the same source, and
            // the textures a slot binds are the ones its pipeline was built with.
            if let Err(why) = surface.check(&device.limits()) {
                tracing::error!(
                    target: "kooch_render::material::shader",
                    shader = %guid,
                    "shader refused, keeping the last good one — {why}",
                );
                self.refused.insert(guid, revision);
                continue;
            }
            self.refused.remove(&guid);
            self.surfaces.insert(guid, surface);
        }
    }
}

#[cfg(test)]
mod tests;

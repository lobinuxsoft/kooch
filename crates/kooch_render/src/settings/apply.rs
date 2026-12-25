//! Loading the project's settings asset and publishing what the frame reads.

use super::*;

/// Finds the project's settings asset, loads it, and publishes the values the shading model reads.
pub fn apply_render_settings_system(resources: &mut Resources) {
    let Some(guid) = find_settings_guid(resources) else {
        return;
    };
    let Some(handle) =
        kooch_ecs::reflect::asset_registry::load_handle::<RenderSettings>(resources, guid)
    else {
        return;
    };
    let Some(settings) = resources
        .get::<kooch_core::assets::Assets<RenderSettings>>()
        .and_then(|assets| assets.get(handle))
        .copied()
    else {
        return;
    };

    // Only write when something changed. Inserting unconditionally would
    // be correct and would also mean every frame reports the resource as
    // freshly set, which any future change detection would believe.
    let exposure = Exposure::from_physical(settings.camera());
    let ambient = settings.ambient();
    let shadows = settings.shadows();
    let contact = settings.contact_shadows();
    let shading = settings.shading();
    let temporal = without_missing_dlss(settings.temporal(), resources);
    let meshlet_lod = settings.meshlet_lod();
    let presentation = settings.presentation();
    let window_mode = settings.window_mode();
    let stale = resources.get::<crate::quality::Presentation>() != Some(&presentation)
        || resources.get::<kooch_core::window_mode::WindowMode>() != Some(&window_mode)
        || resources.get::<Exposure>() != Some(&exposure)
        || resources.get::<AmbientLight>() != Some(&ambient)
        || resources.get::<ShadowSettings>() != Some(&shadows)
        || resources.get::<ContactShadowSettings>() != Some(&contact)
        || resources.get::<crate::quality::ShadingSettings>() != Some(&shading)
        || resources.get::<crate::quality::TemporalSettings>() != Some(&temporal)
        || resources.get::<crate::meshlet::MeshletLodSettings>() != Some(&meshlet_lod)
        || resources.get::<TerrainTiles>() != Some(&settings.terrain())
        || resources.get::<crate::gi::GiSettings>() != Some(&settings.gi())
        || resources.get::<crate::ao::AoSettings>() != Some(&settings.ao());
    if stale {
        settings.apply(resources);
        // 🔴 After `apply`, which inserts the technique the FILE asked for. A project authored on a
        // machine with DLSS is opened on one without, and the value it wrote is still the right
        // thing to keep in the asset — what must not survive is the engine then trying to run it.
        resources.insert(temporal);
        tracing::debug!(
            target: "kooch_render::settings",
            ev100 = exposure.ev100,
            "render settings applied",
        );
    }
}

/// Downgrades DLSS to the engine's own resolve when this build, or this adapter, cannot run it
/// (#536).
fn without_missing_dlss(
    mut temporal: crate::quality::TemporalSettings,
    resources: &Resources,
) -> crate::quality::TemporalSettings {
    if temporal.technique != crate::quality::UpscaleTechnique::Dlss {
        return temporal;
    }
    let available = resources
        .get::<kooch_core::gpu::DlssRuntime>()
        .is_some_and(|runtime| runtime.support.super_resolution);
    if available {
        return temporal;
    }
    warn_once_about_missing_dlss();
    temporal.technique = crate::quality::UpscaleTechnique::Taa;
    temporal.render_scale = 100;
    temporal
}

/// Says it once. The condition cannot change within a session — neither
/// the adapter nor the linked SDK does — so a line per frame would be a
/// log nobody reads.
fn warn_once_about_missing_dlss() {
    static ONCE: std::sync::Once = std::sync::Once::new();
    ONCE.call_once(|| {
        tracing::warn!(
            target: "kooch_render::settings",
            "the project asks for DLSS and this build or adapter has none; \
             resolving with the engine's own TAA at full resolution instead",
        );
    });
}

/// The settings asset the frame applies (#2193): one per target (handheld, desktop, …), switched
/// by the editor or by game code. Read from `render_settings` in `project.kooch` at boot.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct ActiveRenderSettings(pub kooch_core::Guid);

/// The manifest's active settings, beside the executable then the cwd, as the window reads it.
pub(crate) fn manifest_settings() -> Option<ActiveRenderSettings> {
    use kooch_core::scene_paths::{PROJECT_MANIFEST_FILE, render_settings_of};
    let exe_dir = std::env::current_exe()
        .ok()
        .and_then(|exe| exe.parent().map(std::path::PathBuf::from));
    let cwd = std::env::current_dir().ok();
    let text = [exe_dir, cwd]
        .into_iter()
        .flatten()
        .find_map(|base| std::fs::read_to_string(base.join(PROJECT_MANIFEST_FILE)).ok())?;
    render_settings_of(&text).map(ActiveRenderSettings)
}

/// The guid of the settings asset to apply: the active one, else the project's only one.
fn find_settings_guid(resources: &Resources) -> Option<kooch_core::Guid> {
    let db = resources.get::<kooch_core::asset_database::AssetDatabase>()?;
    let type_name = std::any::type_name::<RenderSettings>();
    let active = resources.get::<ActiveRenderSettings>().map(|a| a.0);
    if let Some(guid) = active
        && db
            .entry(guid)
            .is_some_and(|e| e.type_name.as_deref() == Some(type_name))
    {
        return Some(guid);
    }
    let mut found = db.entries_of_type(type_name);
    let first = found.next()?;
    if found.next().is_some() {
        warn_once_about_several(active);
    }
    Some(first.0)
}

fn warn_once_about_several(active: Option<kooch_core::Guid>) {
    static ONCE: std::sync::Once = std::sync::Once::new();
    ONCE.call_once(|| {
        tracing::warn!(
            target: "kooch_render::settings",
            ?active,
            "more than one .rendersettings and none of them active; using the first found. \
             Choose one with Set as Active Render Settings, or ActiveRenderSettings in code.",
        );
    });
}

//! Which `.rendersettings` the project applies (#2193): the editor's choice, in `project.kooch`.

use kooch_core::Guid;
use kooch_core::resource::Resources;
use kooch_render::settings::ActiveRenderSettings;

use crate::project_state::ProjectState;

/// Names `guid` as the project's active settings in its manifest, and saves it.
pub(super) fn set_active_settings(resources: &mut Resources, guid: Guid) {
    let Some(project) = resources
        .get_mut::<ProjectState>()
        .and_then(|s| s.active_project.as_mut())
    else {
        tracing::warn!("no project open — nothing to set active render settings on");
        return;
    };
    let text = guid.to_string();
    if project.manifest.render_settings.as_deref() == Some(text.as_str()) {
        return;
    }
    let before = project.manifest.render_settings.replace(text);
    let root = project.root_path.clone();
    match project.manifest.save(&root) {
        Ok(()) => tracing::info!(%guid, "active render settings set"),
        // Rolled back: the tree marks what the manifest in memory says, and a build reads the file.
        Err(e) => {
            project.manifest.render_settings = before;
            tracing::error!("failed to write the manifest: {e}");
        }
    }
}

/// The open project's active settings, as the manifest names them.
pub(crate) fn active_settings(state: Option<&ProjectState>) -> Option<Guid> {
    let named = state?
        .active_project
        .as_ref()?
        .manifest
        .render_settings
        .as_deref()?;
    named.trim().parse().ok()
}

/// What the editor last published, so game code's own choice stands until the manifest moves.
#[derive(Default)]
pub(crate) struct PublishedSettings(Option<Guid>);

/// Publishes the manifest's choice to the renderer when it changes: a project opened or a new pick.
pub(crate) fn sync_active_settings_system(resources: &mut Resources) {
    let named = active_settings(resources.get::<ProjectState>());
    if resources.get::<PublishedSettings>().map(|p| p.0) == Some(named) {
        return;
    }
    resources.insert(PublishedSettings(named));
    match named {
        Some(guid) => {
            resources.insert(ActiveRenderSettings(guid));
        }
        None => {
            resources.remove::<ActiveRenderSettings>();
        }
    }
}

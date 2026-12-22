//! kooch_editor_core — Embedded editor overlay for kooch
//!
//! Provides an egui-based inspector overlay that renders on top of the
//! engine viewport. Includes entity hierarchy, component inspector,
//! and basic spawn/despawn controls.
//!
//! # Usage
//!
//! ```ignore
//! use kooch_editor_core::EditorPlugin;
//!
//! App::new()
//!     .add_plugin(WindowPlugin::default())
//!     .add_plugin(EcsPlugin)
//!     .add_plugin(EditorPlugin)
//!     .run();
//! ```

pub(crate) mod actions;
pub(crate) mod block_edit;
pub mod bootstrap;
pub mod build;
pub(crate) mod cargo_args;
pub(crate) mod clipboard;
pub(crate) mod commands;
pub(crate) mod data_assets;
pub(crate) mod drag_drop;
pub mod editor_camera;
pub mod engine_vendor;
pub(crate) mod gizmos;
pub(crate) mod history;
pub mod icons;
pub mod input_focus;
pub mod launch_screen;
pub(crate) mod layout;
pub(crate) mod menu_bar;
pub(crate) mod numeric;
pub(crate) mod palette;
pub(crate) mod panels;
/// Re-exported for `capture_remote`, which is a client of the same
/// `puffin_http::Client` the panel drives and needs the same guard
/// against a long capture discarding its own scope names.
#[cfg(feature = "profiling")]
pub use panels::profiler::{shader_costs_in, write_capture};
pub mod carry;
pub mod code_reload;
pub mod dlss_sdk;
pub mod install;
pub mod moved_pump;
mod os_windows;
pub mod perf;
mod picking;
pub mod play_state;
pub mod preflight;
pub mod project;
pub mod project_log;
pub mod project_plugin;
mod project_state;
pub(crate) mod queries;
pub(crate) mod remote_input;
pub mod remote_mirror;
pub mod remote_session;
pub mod script_sync;
pub(crate) mod shader_graph;
pub mod shader_sync;

/// 🔴 A profiling build with the per-system scopes compiled out is not a build that fails — it is a
/// build whose captures look exactly like the ones from before the scopes existed.
#[cfg(feature = "profiling")]
const _: () = assert!(
    kooch_core::CPU_SCOPES,
    "`profiling` is on but `kooch_core/cpu-profiler` is not, so systems have no scopes \
     and every stage will report one number with no children"
);

pub(crate) mod image_view;
pub(crate) mod shortcuts;
pub(crate) mod spline_edit;
pub(crate) mod state;
pub(crate) mod style;
pub(crate) mod surface_snap;
pub(crate) mod systems;
mod ui_builder;
mod ui_panel;
mod ui_preview;
pub(crate) mod undo;
pub(crate) mod viewport;
pub(crate) mod viewport_pick;
pub(crate) mod widgets;

use kooch_core::app::App;
use kooch_core::plugin::Plugin;
use kooch_core::stage::Stage;

pub use actions::handlers::field::height_field;
pub use bootstrap::{run_editor, run_editor_with};
pub use editor_camera::{EditorCamera, EditorCameraController, EditorOnly};
pub use perf::EditorPerfStats;
pub use play_state::PlayState;
pub use project::{EditorConfig, ProjectManifest};
pub use project_state::ProjectState;
pub use remote_mirror::{MirrorEntity, RemoteMirror};
pub use remote_session::{ConnectionState, RemoteSession, RemoteState};
pub use state::EditorOverlay;

/// Plugin that adds the embedded egui editor overlay.
pub struct EditorPlugin;

impl Plugin for EditorPlugin {
    fn build(&self, app: &mut App) {
        // Physics is authored here but never simulated here: the editor needs PhysicsBody and
        // Collider reflected so they reach the add-component menu and the Inspector, while the
        // project (local Play, or the remote host) owns the solver.
        app.add_plugin(kooch_physics::PhysicsComponentsPlugin);
        // Components only: the editor authors gravity, the project's
        // process applies it.
        app.add_plugin(kooch_gravity::GravityComponentsPlugin);
        // The whole plugin, not a components-only half: a block's mesh
        // is generated rather than loaded, so the editor that draws it
        // is the one that has to run the generation. Nothing else will.
        app.add_plugin(kooch_blockmesh::BlockPlugin);
        // Whole too, for the same reason: a planet's blocks are generated on the GPU that draws
        // them, and while a game plays remotely that GPU is this process's.
        app.add_plugin(kooch_terrain::PlanetPlugin);
        app.add_plugin(kooch_character::CharacterComponentsPlugin);
        // Same split again: the editor authors camera behaviour and never
        // runs it. A vcam driving a camera here would fight the editor's
        // own, which owns the viewport.
        app.add_plugin(kooch_camera::CameraComponentsPlugin);
        // And input: the editor authors which `.inputmap` a scene plays under, the project's
        // process reads it. Without this the menu offers `InputMapSource` — the name reaches it by
        // another route — and adding it fails with "no default value".
        app.add_plugin(kooch_input::actions::InputComponentsPlugin);
        // And UI: the Inspector reads dropdowns and tooltips from this process's registry, so a
        // `UiDocument` known only to the host showed `mode` as a bare number.
        app.add_plugin(kooch_ui::UiComponentsPlugin);
        app.add_system(Stage::Startup, ui_preview::start_preview_system);
        // Before the render, which draws what it leaves.
        app.add_system(Stage::PreRender, ui_preview::preview_ui_system);
        app.add_system(Stage::PreRender, ui_builder::builder_system);
        app.insert_resource(ui_panel::UiPanels::default());
        app.add_system(Stage::PreRender, ui_panel::ui_panels_system);

        // earn the next one. The baseline is what the accumulator falls back to after the runner
        // reads it, so a frame that asks for nothing is a frame that stops the loop.
        app.insert_resource(kooch_core::frame_pacing::FrameRequest::new(
            kooch_core::frame_pacing::FramePace::Wait,
        ));
        // Selecting a face is a decision that outlives the frame that
        // made it, so it lives beside the entity selection rather than
        // in whatever system happened to notice the click.
        app.insert_resource(block_edit::BlockSelection::default());
        app.insert_resource(PlayState::new());
        // Idle until someone presses Build (#758).
        app.insert_resource(build::BuildState::default());
        app.insert_resource(script_sync::ScriptSync::default());
        app.insert_resource(shader_sync::ShaderSync::default());
        app.insert_resource(code_reload::CodeReload::default());
        app.insert_resource(input_focus::InputFocus::default());
        // Remote mode starts inert: no session means the editor drives
        // its own ECS exactly as before. "Open Remote" fills it in.
        app.insert_resource(remote_session::RemoteState::new());
        app.insert_resource(systems::RemoteSyncState::default());
        app.insert_resource(project_state::ProjectState::new());
        app.insert_resource(undo::UndoStack::new());
        // The remote half of the same history. Two stacks and not one
        // because they describe different worlds — see
        // `actions::remote_undo`.
        app.insert_resource(actions::remote_undo::RemoteHistory::default());
        app.insert_resource(clipboard::EntityClipboard::default());
        // One history per open document — a prefab, an input map, a
        // material. The scene's is above; see `history`.
        app.insert_resource(history::documents::DocumentHistories::default());
        // systems (frame timer, sysinfo poller, GPU timestamp readback, render-side counters).
        // Inserted at zero so the toolbar can read it on the very first frame without any metric
        // system having run yet.
        app.insert_resource(preflight::Report::detect());
        // Looked at lazily, the first time the Settings window draws:
        // three `is_file`s, and nothing at all until somebody opens it.
        app.insert_resource(dlss_sdk::SdkInstall::default());
        app.insert_resource(perf::EditorPerfStats::default());
        app.insert_resource(perf::PerfTimingState::default());
        app.insert_resource(perf::SysMetricsState::default());
        app.insert_resource(editor_camera::EditorCameraController::default());
        app.insert_resource(layout::LayoutPersistence::default());
        // The engine's own frame reporting is for a game, which has no other way to say how fast it
        // runs (#698). The editor has the perf HUD, so a line per second in the Console is noise on
        // top of a number already on screen — and the Console keeps every line it is given.
        app.add_system(
            Stage::Startup,
            |resources: &mut kooch_core::resource::Resources| {
                if let Some(metrics) =
                    resources.get_mut::<kooch_core::frame_metrics::FrameMetrics>()
                {
                    metrics.report = kooch_core::frame_metrics::MetricsReport::Silent;
                }
            },
        );
        app.add_system(Stage::Startup, systems::editor_startup_system);
        // Loads the saved dock layout from disk (if any) and replaces the
        // overlay's default. Must run AFTER editor_startup_system so the
        // overlay exists.
        app.add_system(Stage::Startup, layout::load_layout_system);
        // React to project open / close: rescan the project's assets/ tree into the AssetDatabase +
        // eager-import. PreUpdate runs before the inspector renders, so the picker sees [project]
        // entries the same frame the user opens a project.
        app.add_system(Stage::PreUpdate, systems::scan_project_assets_system);
        app.add_system(Stage::PreUpdate, actions::sync_active_settings_system);
        app.add_system(Stage::PreUpdate, systems::ensure_main_exists_system);
        // Keeps `registrations.rs` level with `src/` without being asked.
        // A system written in an external editor used to reach no
        // registration and no log line — it simply never ran.
        app.add_system(Stage::PreUpdate, script_sync::sync_scripts_system);
        app.add_system(Stage::PreUpdate, shader_sync::sync_shaders_system);
        // 🔴 After it, and that ordering is the point: the source poll
        // says the build fell behind, this says it caught up. Reloading
        // first would clear a notice the same frame that raised it.
        app.add_system(Stage::PreUpdate, code_reload::reload_code_system);
        // Idle until something starts an install. It exists because the first version blocked the
        // frame on `rpm-ostree`, which writes an image and takes minutes — the editor froze with
        // nothing on screen and was reported as doing nothing.
        app.add_system(Stage::PreUpdate, install::poll_install_system);
        // Remote mode: advance the handshake and pull the project's
        // world into the local mirror. PreUpdate so the panels and the
        // viewport see a snapshot that is at most one frame stale.
        app.add_system(Stage::PreUpdate, systems::remote_sync_system);
        // 🔴 Right after the pull and before `Update`, where the systems that would derive a
        // second answer run: a mirrored world shows the project's, never its own (#1482).
        app.add_system(Stage::PreUpdate, mark_mirrored_world);
        // After the pull, so a snapshot describes the frame the editor is
        // about to draw rather than the one it just finished.
        app.add_system(Stage::PreUpdate, remote_input::send_input_to_host);
        // After the pull too: the rumble rides the reply it brought.
        app.add_system(Stage::PreUpdate, remote_input::read_host_signals);
        // Register the EditorOnly marker as ephemeral *before* the camera
        // is spawned, so the entity is filtered from any save that races
        // the spawn (e.g. play-mode snapshot triggered immediately).
        app.add_system(
            Stage::Startup,
            editor_camera::register_ephemeral_markers_system,
        );
        app.add_system(Stage::Startup, editor_camera::spawn_editor_camera_system);
        // Before `Stage::Gpu`, where the planets pick their blocks for these cameras.
        app.add_system(Stage::PostUpdate, editor_camera::planet_viewers_system);
        app.add_system(Stage::PostUpdate, editor_camera::origin_anchor_system);

        // editor render invocations and update FPS instant/avg. Runs in PreRender so the timestamp
        // it captures matches the frame the Render stage is about to start.
        app.add_system(Stage::PreRender, perf::frame_timer_system);
        // #463.3 — refresh CPU% / RAM RSS at most twice per second.
        // PreRender keeps the metric and the FPS timer phase-locked
        // so both update before the toolbar reads them.
        app.add_system(Stage::PreRender, perf::sys_metrics_system);
        // Register built-in visualizers (Transform, ...) into the
        // VisualizerRegistry. Must run BEFORE the first gizmo batch build.
        app.add_system(Stage::Startup, gizmos::register_builtin_visualizers_system);
        // Which gizmo groups draw, restored from disk. After the
        // visualizers are registered so the panel has something to list.
        app.add_system(Stage::Startup, gizmos::load_visibility_system);
        app.add_system(Stage::Startup, perf::persistence::load_overlays_system);
        // Rebuild the gizmo line batch from current selection. Runs after
        // transform propagation (PostUpdate) so GlobalTransform is fresh.
        app.add_system(Stage::PreRender, gizmos::build_gizmo_batch_system);
        app.add_system(Stage::Render, systems::editor_render_system);
        // Persist any dock-layout changes after the frame finishes.
        // Cheap fast-path: re-serializes and compares before any disk I/O,
        // so steady-state frames produce zero writes.
        app.add_system(Stage::Last, layout::save_layout_system);
        // Same cheap fast-path as the layout: re-serialize, compare, and
        // only touch disk when a choice actually changed.
        app.add_system(Stage::Last, gizmos::save_visibility_system);
        app.add_system(Stage::Last, perf::persistence::save_overlays_system);
    }

    fn name(&self) -> &str {
        "EditorPlugin"
    }
}

#[cfg(test)]
mod engine_component_registration_tests;

/// Tells the world whether it is a mirror of a connected project, every frame.
///
/// 🔴 A fact about the world, not about the editor, which is why it lives in `kooch_core` beside
/// `Playing`: `kooch_ecs` has no idea what a remote session is, and the systems that must not
/// simulate a mirrored world live there. Idempotent and one lookup wide.
fn mark_mirrored_world(resources: &mut kooch_core::resource::Resources) {
    let mirrored = resources
        .get::<crate::remote_session::RemoteState>()
        .is_some_and(|state| state.is_connected());
    kooch_core::run_state::Mirrored::set(resources, mirrored);
}

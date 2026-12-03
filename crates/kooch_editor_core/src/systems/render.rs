//! Editor render system — runs egui UI and presents overlay to the surface.

mod edits;
mod focus;
mod frame_display;
mod gather;
mod lifted;
pub(crate) mod play_focus;
mod taken;
mod ui;
mod views;

use kooch_core::event::{AppExit, Events};
use kooch_core::gpu::GpuContext;
use kooch_core::resource::Resources;
use kooch_ecs::archetype_registry::ArchetypeRegistry;
use kooch_gizmos::{GizmoBatch, GizmoRenderer, MeshBatch, MeshGizmoRenderer};
use kooch_render::SkyRenderPass;
use kooch_render::meshlet::{
    MeshletBlit, MeshletDebugCaps, MeshletRenderStage, MeshletRenderStats,
};

use crate::actions::{EditorAction, apply_actions};
use crate::editor_camera::EditorCameraController;
use crate::editor_camera::input::{
    ViewportInputDelta, apply_viewport_input, entity_world_position,
};
use crate::perf::record_cpu_frame_ms;
use crate::play_state::PlayState;
use crate::project_state::{LauncherStatus, ProjectState};
use crate::state::EditorOverlay;
use crate::systems::pacing::{editor_pace, shortest_repaint_delay};
use crate::systems::present::present_editor_frame;
use crate::undo::UndoStack;
use crate::viewport::render::MeshletPathInputs;
use crate::viewport::{GameView, ViewportTarget, render_game_view, render_viewport};

use self::edits::{apply_viewport_edits, drives_camera};
use self::frame_display::{FrameDisplayCache, FrameDisplayData};
use self::gather::{build_panel, poll_play, publish_gpu_stats, toolbar_info};
use self::lifted::Lifted;
use self::taken::Taken;
use self::ui::{ToolbarInfo, ViewportUi, run_editor_ui};
use self::views::ViewRequests;

/// Polls launcher state. Returns `true` when the render system should exit early
/// because the project binary has been launched (triggering AppExit).
fn poll_launcher(resources: &mut Resources) -> bool {
    if let Some(ps) = resources.get_mut::<ProjectState>() {
        ps.poll_launcher();
    }

    let launched = resources
        .get::<ProjectState>()
        .and_then(|ps| ps.launcher_status())
        .is_some_and(|s| *s == LauncherStatus::Launched);

    if launched && let Some(events) = resources.get_mut::<Events<AppExit>>() {
        events.send(AppExit);
    }
    launched
}

fn apply_deferred_actions(
    resources: &mut Resources,
    actions: &[EditorAction],
    undo_stack: &mut UndoStack,
) {
    // Not just "did the user do something": a prefab saved last frame queued work that is drained
    // inside `apply_actions`, and an idle frame returning early is a frame that queue does not
    // drain.
    if actions.is_empty() && !crate::actions::prefab_propagate::anything_queued(resources) {
        return;
    }
    let has_open_scene = actions
        .iter()
        .any(|a| matches!(a, EditorAction::OpenScene { .. }));

    apply_actions(resources, actions, undo_stack);

    if has_open_scene && let Some(overlay) = resources.get_mut::<EditorOverlay>() {
        overlay.selected_entities.clear();
        // Pins name entities from the world that just went away. Entity ids are generational, so a
        // stale one cannot match a new entity — but keeping them would grow the set for the life of
        // the session with ids nothing will ever draw.
        overlay.pinned_gizmos.clear();
        overlay.last_clicked_index = None;
    }

    if let Some(archetypes) = resources.get_mut::<ArchetypeRegistry>() {
        archetypes.gc_empty_archetypes();
    }
}

/// Render system: runs egui UI and renders the overlay to the surface.
pub(crate) fn editor_render_system(resources: &mut Resources) {
    // `cpu_frame_ms` for the perf HUD, recorded at the end; excludes GPU and present.
    let frame_cpu_start = std::time::Instant::now();

    // Cloned out (an `Arc`): a borrow of `Resources` would collide with the poll's mutable one.
    let log_buffer = resources.get::<kooch_core::LogBuffer>().cloned();
    let is_playing = {
        profiling::scope!("editor: poll play");
        poll_play(resources, log_buffer.as_ref())
    };
    // The host's own output: everything a mirrored project says, physics events included.
    forward_remote_output(resources);
    if poll_launcher(resources) {
        return;
    }

    let project_loaded = resources
        .get::<ProjectState>()
        .is_some_and(|ps| ps.is_project_loaded());
    // Read before the gather so the entities the Inspector will show are known while their values
    // are still being decided. The overlay is still in `Resources` here; the render system removes
    // it further down.
    let detail_for: std::collections::HashSet<kooch_ecs::Entity> = resources
        .get::<crate::state::EditorOverlay>()
        .map(|overlay| overlay.selected_entities.iter().copied().collect())
        .unwrap_or_default();

    // Owned for the frame and put back at the end, the way the undo stack is: the UI borrows the
    // snapshot while `Resources` is being taken apart below.
    let mut cache = resources.remove::<FrameDisplayCache>().unwrap_or_default();
    let empty;
    let (display_data, mut gather_stages) = if project_loaded {
        profiling::scope!("editor: gather frame data");
        cache.frame(resources, &detail_for)
    } else {
        empty = FrameDisplayData::empty();
        (&empty, crate::perf::GatherStages::default())
    };
    let window = resources
        .get::<kooch_window::WindowHandle>()
        .expect("WindowHandle not found")
        .window()
        .clone();

    let mut taken = Taken::take(resources);
    let mut undo_stack = resources
        .remove::<UndoStack>()
        .unwrap_or_else(UndoStack::new);
    let mut lifted = Lifted::take(resources);
    // #454; the default is the baseline-safe subset of modes.
    let meshlet_debug_caps = resources
        .get::<MeshletDebugCaps>()
        .copied()
        .unwrap_or_default();
    // Last frame's, from the View camera's render.
    let meshlet_stats = resources
        .get::<MeshletRenderStats>()
        .copied()
        .unwrap_or_default();
    // 🔴 The Game viewport's own: the View camera's stats described a frustum nobody looked through.
    let game_stats = resources
        .get::<crate::viewport::game::GameViewStats>()
        .map(|s| s.0)
        .unwrap_or_default();
    let shader_costs = publish_gpu_stats(
        resources,
        &taken.gpu,
        &meshlet_stats,
        taken.meshlet_stage.as_ref(),
    );

    taken.resize_targets();
    // Out for the frame like the views: the panel edits it and the canvas renders from it.
    let mut ui_builder = resources.remove::<crate::ui_builder::UiBuilder>();
    if let Some(builder) = ui_builder.as_mut() {
        builder.prepare(&taken.gpu, &mut taken.overlay.renderer);
    }
    let mut ui_panels = resources.remove::<crate::ui_panel::UiPanels>();
    if let Some(panels) = ui_panels.as_mut() {
        panels.prepare(&taken.gpu, &mut taken.overlay.renderer);
        panels.handlers = resources.remove::<kooch_core::dynamic::EditorHandlers>();
        panels.sync_data_types(resources.get::<kooch_core::dynamic::DataAssetTypes>());
    }
    let toolbar = toolbar_info(
        resources,
        &taken.overlay,
        &undo_stack,
        is_playing,
        ui_builder.as_ref().map(|builder| builder.path.as_path()),
    );

    if let Some(modes) = resources.get::<kooch_core::window_mode::DisplayModes>() {
        taken.overlay.game_resolution.sizes = crate::panels::game::display_sizes(modes);
    }
    if let Some(extra) = resources.get_mut::<kooch_window::ExtraWindows>() {
        let EditorOverlay {
            dock_state,
            windows,
            ctx,
            ..
        } = &mut taken.overlay;
        crate::os_windows::sync(dock_state, windows, extra, ctx, &taken.gpu);
    }

    let raw_input = {
        let mut state = taken.overlay.winit_state.lock().unwrap();
        state.take_egui_input(&window)
    };

    let mut requests = ViewRequests {
        viewport: None,
        game: None,
        preview: None,
        pick: None,
    };
    let mut input_owner = crate::input_focus::InputOwner::default();
    let mut game_clicked = false;
    let mut viewport_input: Option<ViewportInputDelta> = None;
    let controller_snapshot = resources
        .get::<EditorCameraController>()
        .cloned()
        .unwrap_or_default();

    // Roots for the inspector's typed asset picker; empty without a database.
    let (engine_root_owned, project_root_owned) = match taken.project_state.as_ref() {
        Some(ps) => (
            ps.engine_root.as_ref().map(|p| p.join("assets")),
            ps.active_project
                .as_ref()
                .map(|ap| ap.root_path.join("assets")),
        ),
        None => (None, None),
    };
    // The Asset Browser is rooted at the crate, not `assets/`, so `src/` and `Cargo.toml` show too.
    let project_crate_root = taken
        .project_state
        .as_ref()
        .and_then(|ps| ps.active_project.as_ref().map(|ap| ap.root_path.clone()));
    let assets_start = std::time::Instant::now();
    let asset_catalog = resources
        .get::<kooch_core::asset_database::AssetDatabase>()
        .map(|db| {
            crate::panels::inspector::AssetCatalogEntry::collect_from_database(
                db,
                engine_root_owned.as_deref(),
                project_root_owned.as_deref(),
            )
        })
        .unwrap_or_default();

    let open_input_map = resources.get::<crate::state::OpenInputMap>().cloned();
    let image_focus = resources
        .get_mut::<crate::image_view::OpenImage>()
        .is_some_and(|open| std::mem::take(&mut open.focus_requested));
    let open_image = resources.get::<crate::image_view::OpenImage>().cloned();
    // 🔴 Cloned: `egui-snarl` edits the graph while drawing it; put back after the frame.
    let mut open_shader_graph = resources.get::<crate::state::OpenShaderGraph>().cloned();
    // Resolved before the frame: loading the asset's contents needs mutable `Resources`.
    let asset_detail = taken.overlay.selected_asset.and_then(|guid| {
        crate::systems::asset_detail::gather_asset_detail(guid, resources)
            .map(|detail| crate::panels::inspector::AssetSnapshot { guid, detail })
    });
    gather_stages.assets_ms = crate::perf::ms_since(assets_start);

    let gizmo_groups = crate::gizmos::groups_from_resources(resources);
    let connect_output = resources
        .get::<crate::remote_session::RemoteState>()
        .map(|state| state.connect_output.clone())
        .unwrap_or_default();
    let prefab_overwrite = resources
        .get::<crate::actions::PendingPrefabOverwrite>()
        .cloned();
    let build_panel = build_panel(resources, &asset_catalog, project_loaded);

    // #691: everything above walks the world, so it grows with the scene.
    let mut stages = crate::perf::RenderStages {
        gather_ms: crate::perf::ms_since(frame_cpu_start),
        gather: gather_stages,
        ..Default::default()
    };

    // What the isolated light casts (#743), paid for only while that view is open.
    let single_light_note = lifted
        .isolated_light(&taken.overlay)
        .and_then(|entity| kooch_lighting::shadow_note(resources, entity));

    // Inserted once at startup and never changed.
    let preflight = resources.get::<crate::preflight::Report>().cloned();
    let installing = resources
        .get::<crate::install::Installing>()
        .map(crate::install::Installing::progress);

    let pinned: Vec<kooch_ecs::entity::Entity> =
        taken.overlay.pinned_gizmos.iter().copied().collect();
    let game_rig = rig_view::selected_rig(resources, &taken.overlay.selected_entities, &pinned);
    let ui_start = std::time::Instant::now();
    let (mut full_output, mut actions) = run_editor_ui(
        &mut taken.overlay,
        &mut taken.project_state,
        &mut taken.dlss,
        preflight.as_ref(),
        installing.as_ref(),
        raw_input,
        project_loaded,
        &display_data,
        &toolbar,
        ViewportUi {
            texture_id: taken.viewport.texture_id(),
            request: &mut requests.viewport,
            game_texture_id: taken
                .game_view
                .as_ref()
                .map(|g| g.target.texture_id())
                .unwrap_or_default(),
            game_request: &mut requests.game,
            game_has_camera: taken.game_view.as_ref().is_some_and(|g| g.has_camera),
            game_rig,
            preview_texture_id: taken
                .shader_preview
                .as_ref()
                .map(|preview| preview.texture_id())
                .unwrap_or_default(),
            preview_primitive: taken
                .shader_preview
                .as_ref()
                .map(|preview| preview.primitive())
                .unwrap_or_default(),
            preview_refusal: taken
                .shader_preview
                .as_ref()
                .and_then(|preview| preview.refusal()),
            preview_request: &mut requests.preview,
            input_owner: &mut input_owner,
            game_clicked: &mut game_clicked,
            ui_builder: ui_builder.as_mut(),
            ui_panels: ui_panels.as_mut(),
            open_image: open_image.as_ref().map(|open| (open, image_focus)),
            shader_costs: &shader_costs,
            input: &mut viewport_input,
            controller: &controller_snapshot,
            handle_mode: resources
                .get::<kooch_gizmos_handles::HandleSet>()
                .map(|h| h.mode())
                .unwrap_or_default(),
            // Which of the three the selection accepts (#1469), so the toolbar can grey a button
            // out rather than offer a gizmo that would do nothing.
            handle_offers: resources.get::<kooch_gizmos_handles::HandleSet>().map_or(
                [true; 3],
                |h| {
                    [
                        h.offers(kooch_gizmos_handles::HandleMode::Translate),
                        h.offers(kooch_gizmos_handles::HandleMode::Rotate),
                        h.offers(kooch_gizmos_handles::HandleMode::Scale),
                    ]
                },
            ),
        },
        &asset_catalog,
        asset_detail.as_ref(),
        open_input_map.as_ref(),
        open_shader_graph.as_mut(),
        engine_root_owned.as_deref(),
        project_crate_root.as_deref(),
        &mut lifted,
        meshlet_debug_caps,
        single_light_note,
        meshlet_stats,
        game_stats,
        resources
            .get::<crate::perf::EditorPerfStats>()
            .copied()
            .unwrap_or_default(),
        &gizmo_groups,
        log_buffer.as_ref(),
        &connect_output,
        prefab_overwrite.as_ref(),
        &build_panel,
        crate::editor_camera::editor_camera_rotation(resources),
    );
    stages.ui_ms = crate::perf::ms_since(ui_start);
    let input_start = std::time::Instant::now();

    // #656: read before the presenter consumes `full_output`.
    let ui_repaint_delay = shortest_repaint_delay(&full_output);

    // Back to the resource after filing what it was, so the edit can be undone (#1211).
    if let Some(open) = open_shader_graph {
        record_graph_edit(resources, &open);
        resources.insert(open);
    }
    let light = lifted.isolated_light(&taken.overlay);
    lifted.put_back(resources, light);

    if let Some(size) = requests.viewport {
        taken.viewport.request_size(size);
    }
    if let (Some(size), Some(game)) = (requests.game, taken.game_view.as_mut()) {
        game.target.request_size(size);
    }
    // Read by the remote input sender in PreUpdate next frame.
    if let Some(focus) = resources.get_mut::<crate::input_focus::InputFocus>() {
        focus.set_owner(input_owner);
    }
    // The editor's own window is the one the mouse is on, so the capture is the editor's to apply,
    // whatever process is running the game.
    let game = resources.get_or_default::<crate::input_focus::GameCursor>();
    let request = (game_clicked || game.fresh).then_some(game.wants);
    game.fresh = false;
    let cursor = crate::input_focus::cursor_while_playing(
        resources
            .get::<kooch_input::CursorMode>()
            .copied()
            .unwrap_or_default(),
        // Either a game process of its own or the remote host: the remote one never set `PlayState`.
        resources
            .get::<PlayState>()
            .is_some_and(PlayState::is_playing)
            || resources
                .get::<crate::remote_session::RemoteState>()
                .is_some_and(|state| state.playing),
        input_owner == crate::input_focus::InputOwner::Game,
        resources
            .get::<Box<dyn kooch_input::InputBackend>>()
            .is_some_and(|input| input.just_pressed(kooch_input::ids::KeyCode::Escape)),
        request,
    );
    resources.insert(cursor);

    let driving_camera = drives_camera(viewport_input);
    apply_viewport_edits(resources, &mut taken.overlay, viewport_input, &mut actions);
    stages.input_ms = crate::perf::ms_since(input_start);

    requests.pick = viewport_input.and_then(|input| {
        let size = input.viewport_size;
        let cursor = input.cursor_local?;
        (size.x >= 1.0 && size.y >= 1.0).then(|| cursor / size)
    });
    let viewport_start = std::time::Instant::now();
    {
        profiling::scope!("editor: views");
        taken.render_views(resources, project_loaded, &requests);
    }
    if let Some(mut panels) = ui_panels {
        panels.render(&taken.gpu);
        if let Some(handlers) = panels.handlers.take() {
            resources.insert(handlers);
        }
        resources.insert(panels);
    }
    if let Some(mut builder) = ui_builder {
        builder.render(&taken.gpu);
        let step = builder.take_step();
        let document = crate::history::Document::UiDocument(builder.path.clone());
        resources.insert(builder);
        if let Some(step) = step {
            crate::history::documents::file(
                resources,
                &document,
                &step.label,
                step.merge,
                crate::history::documents::DocumentState::Ui(step.before),
            );
        }
    }
    stages.viewport_ms = crate::perf::ms_since(viewport_start);

    // egui-winit shows the cursor again whenever egui's icon changes; captured, egui has none.
    if cursor == kooch_input::CursorMode::Captured {
        full_output.platform_output.cursor_icon = egui::CursorIcon::None;
    }
    let present_start = std::time::Instant::now();
    // Out and back like `gpu`: the frame's resolve and boundary need `&mut`.
    let mut scopes = resources.remove::<kooch_core::gpu::GpuScopes>();
    let presented = {
        profiling::scope!("editor: present");
        present_editor_frame(
            &taken.gpu,
            &mut taken.overlay,
            &window,
            full_output,
            scopes.as_mut(),
        )
    };
    if let Some(scopes) = scopes {
        resources.insert(scopes);
    }
    stages.present_ms = crate::perf::ms_since(present_start);

    // Read before the overlay goes back, applied after this frame's edits; see `seal_histories`.
    //
    // 🔴 A keyboard command closes a run too. The seal was written for drags — press, move,
    // release — and a key never releases a pointer, so every `A` merged into the `A` before it
    // and one Ctrl+Z took every knot added since the last click (#1464).
    let ended = taken.overlay.ctx.input(|i| i.pointer.any_released())
        || viewport_input.is_some_and(edits::is_discrete);
    taken.restore(resources);

    let actions_start = std::time::Instant::now();
    apply_deferred_actions(resources, &actions, &mut undo_stack);
    if ended {
        seal_histories(resources);
    }
    stages.actions_ms = crate::perf::ms_since(actions_start);
    resources.insert(undo_stack);
    resources.insert(cache);

    // After the actions: one may have opened a project or started Play, and the frame that did must
    // not sleep before the effect shows.
    let pace = if presented {
        editor_pace(
            ui_repaint_delay,
            toolbar.is_playing,
            toolbar.remote,
            driving_camera,
        )
    } else {
        kooch_core::frame_pacing::FramePace::Continuous
    };
    kooch_core::frame_pacing::FrameRequest::raise(resources, pace);

    // Last, so the measurement covers every branch above.
    record_cpu_frame_ms(resources, frame_cpu_start);
    // #691: after the total, so the HUD's residual reads one frame.
    crate::perf::record_render_stages(resources, stages);
}

mod helpers;
mod rig_view;

use helpers::*;

/// The point a vcam follows: the weighted centre of its target group.
fn camera_target_point(
    resources: &Resources,
    vcam: kooch_ecs::entity::Entity,
) -> Option<glam::Vec3> {
    let registry = resources.get::<kooch_ecs::component::ComponentRegistry>()?;
    let group = registry
        .get_cpu::<kooch_camera::VirtualCamera>()?
        .get(vcam)?
        .group;
    let targets = registry.get_cpu::<kooch_camera::target::CameraTarget>()?;
    let globals = registry.get_cpu::<kooch_ecs::hierarchy::GlobalTransform>()?;
    let members: Vec<(glam::Vec3, f32)> = targets
        .iter()
        .filter(|(_, target)| target.group == group)
        .filter_map(|(entity, target)| {
            let at = globals
                .get(*entity)?
                .matrix
                .to_scale_rotation_translation()
                .2;
            Some((at, target.weight))
        })
        .collect();
    kooch_camera::target::weighted_centre(&members)
}

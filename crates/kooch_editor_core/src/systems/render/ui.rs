//! Egui UI pass for the editor — runs the dock area, menu bar, and
//! launch screen depending on whether a project is loaded.

use egui_dock::DockArea;

use kooch_render::meshlet::{MeshletDebugCaps, MeshletRenderStats};

use crate::actions::{EditorAction, PendingPrefabOverwrite};
use crate::editor_camera::EditorCameraController;
use crate::editor_camera::input::ViewportInputDelta;
use crate::icons;
use crate::launch_screen::{self, LaunchAction};
use crate::menu_bar::draw_menu_bar;
use crate::project_state::ProjectState;
use crate::remote_session::ConnectionState;
use crate::state::EditorOverlay;
use crate::systems::tab_viewer::EditorTabViewer;

use super::frame_display::FrameDisplayData;
use super::lifted::Lifted;
use super::play_focus;

/// Toolbar/menu-bar state gathered before the egui pass: what the undo
/// stack can offer, and the two modes the toolbar reports on.
pub(super) struct ToolbarInfo {
    pub(super) can_undo: bool,
    pub(super) can_redo: bool,
    /// Whether Ctrl+V has anything to paste.
    pub(super) clipboard_has_entities: bool,
    /// The document a Ctrl+Z would reach, resolved from the focus the dock reported *last* frame.
    pub(super) document: Option<crate::history::Document>,
    pub(super) undo_desc: Option<String>,
    pub(super) redo_desc: Option<String>,
    pub(super) is_playing: bool,
    /// Why the preflight window's install button is unavailable, or
    /// `None` when it may run. Computed per frame because the answer
    /// includes whether a scene is dirty.
    pub(super) install_blocked: Option<crate::install::Refusal>,
    /// Where the remote session stands, or `None` in local mode.
    pub(super) remote: Option<ConnectionState>,
    /// Why the remote snapshot stopped tracking, when it has.
    pub(super) remote_stale: Option<String>,
    /// `registrations.rs` was rewritten since the project was last
    /// built, so the loaded code is behind its source.
    pub(super) scripts_behind: bool,
}

/// Handles to the viewport resource consumed by the UI.
pub(super) struct ViewportUi<'a> {
    pub(super) texture_id: egui::TextureId,
    pub(super) request: &'a mut Option<(u32, u32)>,
    pub(super) input: &'a mut Option<ViewportInputDelta>,
    pub(super) controller: &'a EditorCameraController,
    pub(super) handle_mode: kooch_gizmos_handles::HandleMode,
    /// Translate, Rotate, Scale: whether the selection accepts each (#1469).
    pub(super) handle_offers: [bool; 3],
    /// The Game panel's texture + size request. A separate view of the
    /// same stage (#592), so it carries its own size — the two panels
    /// are docked independently and rarely agree on one.
    pub(super) game_texture_id: egui::TextureId,
    pub(super) game_request: &'a mut Option<(u32, u32)>,
    pub(super) game_has_camera: bool,
    /// The selected vcam's framing, drawn over the Game view (#1252).
    pub(super) game_rig: Option<crate::panels::game::rig_overlay::RigView>,
    /// The Shader Graph preview (#1159): its texture, the shape it is on, and the shape the panel
    /// asks for next.
    pub(super) preview_texture_id: egui::TextureId,
    pub(super) preview_primitive: usize,
    pub(super) preview_refusal: Option<&'a str>,
    /// Last finished frame's GPU milliseconds per shader scope (#1159).
    pub(super) shader_costs: &'a [(String, f32)],
    pub(super) preview_request: &'a mut Option<crate::viewport::PreviewRequest>,
    pub(super) input_owner: &'a mut crate::input_focus::InputOwner,
    pub(super) game_clicked: &'a mut bool,
    pub(super) ui_builder: Option<&'a mut crate::ui_builder::UiBuilder>,
    pub(super) ui_panels: Option<&'a mut crate::ui_panel::UiPanels>,
    /// The Image view's image, and whether it was just opened (#1792).
    pub(super) open_image: Option<(&'a crate::image_view::OpenImage, bool)>,
}

/// Runs the egui UI for one frame. Produces the tessellation input and the
/// editor actions queued by widgets.
#[allow(clippy::too_many_arguments)]
pub(super) fn run_editor_ui(
    overlay: &mut EditorOverlay,
    project_state: &mut Option<ProjectState>,
    dlss: &mut crate::dlss_sdk::SdkInstall,
    preflight: Option<&crate::preflight::Report>,
    installing: Option<&crate::install::Progress>,
    raw_input: egui::RawInput,
    project_loaded: bool,
    data: &FrameDisplayData,
    toolbar: &ToolbarInfo,
    viewport: ViewportUi<'_>,
    asset_catalog: &[crate::panels::inspector::AssetCatalogEntry],
    asset_detail: Option<&crate::panels::inspector::AssetSnapshot>,
    open_input_map: Option<&crate::state::OpenInputMap>,
    open_shader_graph: Option<&mut crate::state::OpenShaderGraph>,
    engine_assets_root: Option<&std::path::Path>,
    project_assets_root: Option<&std::path::Path>,
    lifted: &mut Lifted,
    meshlet_debug_caps: MeshletDebugCaps,
    single_light_note: Option<&str>,
    meshlet_stats: MeshletRenderStats,
    // The Game viewport's own; see `GameViewStats`.
    game_stats: MeshletRenderStats,
    perf_stats: crate::perf::EditorPerfStats,
    gizmo_groups: &[crate::gizmos::GizmoGroup],
    log_buffer: Option<&kooch_core::LogBuffer>,
    connect_output: &[String],
    prefab_overwrite: Option<&PendingPrefabOverwrite>,
    build: &crate::panels::build::BuildPanel,
    editor_camera_rotation: Option<glam::Quat>,
) -> (egui::FullOutput, Vec<EditorAction>) {
    let Lifted {
        debug_mode: meshlet_debug_mode,
        lod_settings: meshlet_lod_settings,
        lights_hot,
        cluster_settings,
        specular_floor,
        gizmo_visibility,
        physics_debug,
        hud_visibility,
        console,
    } = lifted;
    // 🔴 One frame boundary per editor frame, and it has to be exactly here. puffin builds its
    // flamegraph out of the scopes that closed between two `new_frame` calls.
    #[cfg(feature = "profiling")]
    if puffin::are_scopes_on() {
        puffin::GlobalProfiler::lock().new_frame();
        // After `new_frame`, never before: the request has to land on a
        // frame that will not come out empty, or puffin takes the flag
        // and drops it. See `SNAPSHOT_COUNTDOWN`.
        use std::sync::atomic::Ordering;
        let left = crate::panels::profiler::SNAPSHOT_COUNTDOWN.load(Ordering::Relaxed);
        if left > 0 {
            crate::panels::profiler::SNAPSHOT_COUNTDOWN.store(left - 1, Ordering::Relaxed);
            puffin::GlobalProfiler::lock().emit_scope_snapshot();
        }
    }
    profiling::scope!("editor ui");

    let mut selected = std::mem::take(&mut overlay.selected_entities);
    let mut pinned_gizmos = std::mem::take(&mut overlay.pinned_gizmos);
    let mut selected_asset = overlay.selected_asset;
    // The scene this project opens with (#808), resolved once for the
    // frame: every row of the asset tree compares against it, and the
    // manifest is not something a draw should be re-reading per file.
    let main_scene = crate::actions::main_scene_path(project_state.as_ref());
    let active_settings = crate::actions::active_settings(project_state.as_ref());
    let mut current_folder = overlay.current_folder.take();
    let selected_before = selected.clone();
    let asset_before = selected_asset;
    let mut last_clicked_index = overlay.last_clicked_index.take();
    let mut actions: Vec<EditorAction> = Vec::new();
    let ViewportUi {
        texture_id,
        request,
        input,
        controller,
        handle_mode,
        handle_offers,
        game_texture_id,
        game_request,
        game_has_camera,
        game_rig,
        preview_texture_id,
        preview_primitive,
        preview_refusal,
        preview_request,
        input_owner,
        game_clicked,
        shader_costs,
        ui_builder,
        ui_panels,
        open_image,
    } = viewport;

    // `run_ui` rather than `run`: egui 0.35 hands the closure a root `Ui`
    // instead of the `Context`, and panels are placed inside a `Ui` now
    // rather than onto a context (egui #5659, #7781, #7783).
    // 🔴 Reborrowed rather than moved: the closure runs more than once, and `Option<&mut _>` is
    // not `Copy`.
    let mut open_shader_graph = open_shader_graph;
    let mut ui_builder = ui_builder;
    let mut ui_panels = ui_panels;
    let full_output = overlay.ctx.run_ui(raw_input, |ui| {
        if project_loaded {
            play_focus::chord(ui, toolbar.is_playing, &mut actions);
            // The Builder's document is the focused panel's to save, as the shader graph's is not:
            // Ctrl+S over it writes the `.kxml`.
            match ui_builder.as_deref_mut() {
                Some(builder)
                    if overlay.focused_tab == Some(crate::state::EditorTab::UiBuilder) =>
                {
                    if crate::shortcuts::save_pressed(ui).is_some() && builder.dirty {
                        builder.save();
                    }
                }
                _ => crate::shortcuts::save(ui, &mut actions),
            }
            // Before the dock is drawn, so the panel that follows the edge is this frame's.
            *game_clicked |= play_focus::follow(
                &mut overlay.dock_state,
                &mut overlay.focused_tab,
                &mut overlay.was_playing,
                toolbar.is_playing,
            );
            draw_menu_bar(
                ui,
                &mut overlay.dock_state,
                &mut overlay.windows,
                &mut actions,
                toolbar.is_playing,
                toolbar.remote,
                toolbar.remote_stale.as_deref(),
                toolbar.scripts_behind,
                toolbar.can_undo,
                toolbar.can_redo,
                toolbar.undo_desc.as_deref(),
                toolbar.redo_desc.as_deref(),
                project_state
                    .as_ref()
                    .and_then(|ps| ps.editor_config.ide_command.as_deref()),
                crate::menu_bar::EditMenu {
                    selected: &selected,
                    clipboard_has_entities: toolbar.clipboard_has_entities,
                    document: toolbar.document.as_ref(),
                },
                ui_panels
                    .as_deref()
                    .map_or(&[][..], |panels| panels.offered.as_slice()),
            );

            crate::menu_bar::draw_settings_window(
                ui.ctx(),
                &mut actions,
                project_state
                    .as_ref()
                    .and_then(|ps| ps.editor_config.ide_command.as_deref()),
                project_state
                    .as_ref()
                    .and_then(|ps| ps.active_project.as_ref())
                    .map(|p| p.manifest.engine_version.as_str()),
                // `None` with no project open: a launch line is stored
                // against a project's path, so there is nowhere to put
                // one and the field is not drawn.
                project_state.as_ref().and_then(|ps| {
                    let root = &ps.active_project.as_ref()?.root_path;
                    Some(ps.editor_config.launch_env_for(root))
                }),
                dlss,
            );

            // A build is running and the dock has nothing to show yet.
            // The toolbar chip alone read as "dead" — a static gear, easy
            // to miss, and silent about what it was doing (#672).
            if toolbar.remote == Some(ConnectionState::Connecting) {
                draw_connecting_banner(ui, connect_output);
            }

            let selection_has_transform = data.entities.iter().any(|info| {
                selected.contains(&info.entity)
                    && info.components.iter().any(|c| c.short_name == "Transform")
            });
            // Face mode has something to act on only when exactly one
            // block is selected — the faces it holds are indices into
            // one mesh.
            let editing_a_block = match selected.as_slice() {
                [entity] => data.entities.iter().any(|info| {
                    info.entity == *entity
                        && info.components.iter().any(|c| c.short_name == "Block")
                }),
                _ => false,
            };
            // Same rule as a block, for the same reason: a knot is an index into one curve.
            let editing_a_spline = match selected.as_slice() {
                [entity] => data.entities.iter().any(|info| {
                    info.entity == *entity
                        && info.components.iter().any(|c| c.short_name == "Spline")
                }),
                _ => false,
            };
            super::focus::show_opened(
                ui,
                &mut overlay.dock_state,
                &overlay.windows,
                open_shader_graph.as_deref(),
                open_input_map,
                ui_builder
                    .as_deref_mut()
                    .is_some_and(|builder| std::mem::take(&mut builder.focus_requested)),
                &mut actions,
            );
            if open_image.is_some_and(|(_, focus)| focus) {
                super::focus::show_image_view(ui, &mut overlay.dock_state, &overlay.windows);
            }

            let mut tab_viewer = EditorTabViewer {
                game_resolution: &mut overlay.game_resolution,
                detach: None,
                editor_camera_rotation,
                build,
                build_selection: &mut overlay.build_selection,
                pinned: &mut pinned_gizmos,
                focused_tab: &mut overlay.focused_tab,
                accent: ui.visuals().selection.bg_fill,
                asset_nav: &mut overlay.asset_nav,
                inspector_nav: &mut overlay.inspector_nav,
                entities: &data.entities,
                scenes: &data.scenes,
                systems: &data.systems,
                archetypes: &data.archetypes,
                component_types: &data.component_types,
                selected: &mut selected,
                reflected_types: &data.reflected_types,
                layer_labels: &data.layer_labels,
                actions: &mut actions,
                gizmo_visibility,
                physics_debug,
                hud_visibility,
                log_buffer,
                console,
                gizmo_groups,
                entity_count: data.entity_count,
                archetype_count: data.archetype_count,
                active_archetype_count: data.active_archetype_count,
                last_clicked_index: &mut last_clicked_index,
                viewport_texture_id: texture_id,
                viewport_request: request,
                game_texture_id,
                game_request,
                game_has_camera,
                game_rig: game_rig.clone(),
                preview_texture_id,
                preview_primitive,
                preview_refusal,
                shader_costs,
                preview_request,
                input_owner,
                game_clicked,
                viewport_input: input,
                editor_camera_controller: controller,
                rotation_euler_cache: &mut overlay.rotation_euler_cache,
                rotation_display_mode: &mut overlay.rotation_display_mode,
                snap_settings: &mut overlay.snap_settings,
                handle_mode,
                handle_offers,
                selection_has_transform,
                editing_a_block,
                picked_faces: data.picked_faces,
                editing_a_spline,
                element_mode: &mut overlay.element_mode,
                asset_catalog,
                selected_asset: &mut selected_asset,
                asset_detail,
                open_input_map,
                open_shader_graph: open_shader_graph.as_deref_mut(),
                ui_builder: ui_builder.as_deref_mut(),
                ui_panels: ui_panels.as_deref_mut(),
                open_image: open_image.map(|(open, _)| open),
                current_folder: &mut current_folder,
                clipboard_has_entities: toolbar.clipboard_has_entities,
                engine_assets_root,
                project_assets_root,
                main_scene: main_scene.as_deref(),
                active_settings,
                meshlet_debug_mode,
                meshlet_debug_caps,
                single_light_note,
                meshlet_lod_settings,
                lights_hot,
                cluster_settings,
                specular_floor,
                meshlet_stats,
                game_stats,
                perf_stats,
            };

            // While the project is still building, the world these panels edit has not arrived.
            // `apply_actions` already refuses those edits, but a dock that looks live and silently
            // swallows clicks reads as a broken editor rather than a busy one.
            let editable = toolbar.remote != Some(ConnectionState::Connecting);
            let dock_rect = ui.available_rect_before_wrap();

            DockArea::new(&mut overlay.dock_state)
                .style(egui_dock::Style::from_egui(ui.style().as_ref()))
                .show_inside(ui, &mut tab_viewer);
            crate::os_windows::show(ui.ctx(), &overlay.windows.live, &mut tab_viewer);
            if let Some(tab) = tab_viewer.detach.take() {
                crate::os_windows::detach(&mut overlay.dock_state, &mut overlay.windows, tab);
            }

            if !editable {
                shade_out(ui, dock_rect);
            }

            // After the dock, never before: the chords are gated on which panel has focus, and the
            // dock is what decides that. Read above the dock they answered with last frame's focus,
            // which is how a shortcut ends up working only on the second press.
            crate::shortcuts::gather(
                ui,
                overlay.focused_tab,
                toolbar.document.as_ref(),
                &selected,
                &mut actions,
            );
        } else if let Some(ps) = project_state.as_mut() {
            let launch_actions = launch_screen::draw_launch_screen(ui, ps);
            forward_launch_actions(launch_actions, &mut actions);
        }

        // Outside both branches: the launcher is where a machine first opens the editor, and finding
        // a missing package only once a project builds costs a reboot on an image-based system.
        // Drawn on the context so it floats rather than clipping to a panel.
        if let Some(report) = preflight {
            crate::menu_bar::draw_preflight_window(
                ui.ctx(),
                report,
                toolbar.install_blocked.as_ref(),
                installing,
                &mut actions,
            );
        }

        if let Some(pending) = prefab_overwrite {
            draw_prefab_overwrite_prompt(ui, pending, &mut actions);
        }

        if let Some(status) = project_state
            .as_ref()
            .and_then(|ps| ps.engine_status.as_ref())
            .filter(|s| s.difference.wants_a_decision())
        {
            draw_engine_notice(ui, status, &mut actions);
        }
    });

    // Selection arbitration — the Inspector renders one thing. Picking an asset this frame drops
    // the entity selection; picking an entity drops the asset selection. Keeps entity + asset
    // selection mutually exclusive without threading either into the other's panel.
    if selected_asset != asset_before && selected_asset.is_some() {
        selected.clear();
    }
    if selected != selected_before && !selected.is_empty() {
        selected_asset = None;
    }

    overlay.selected_entities = selected;
    overlay.pinned_gizmos = pinned_gizmos;
    overlay.selected_asset = selected_asset;
    overlay.current_folder = current_folder;
    overlay.last_clicked_index = last_clicked_index;
    (full_output, actions)
}

fn forward_launch_actions(launch_actions: Vec<LaunchAction>, actions: &mut Vec<EditorAction>) {
    for la in launch_actions {
        match la {
            LaunchAction::OpenProject(path) => actions.push(EditorAction::OpenProject(path)),
            LaunchAction::CreateProject { name, parent_path } => {
                actions.push(EditorAction::CreateProject { name, parent_path })
            }
            LaunchAction::RemoveRecent(path) => actions.push(EditorAction::RemoveRecent(path)),
            LaunchAction::MoveProjectToEngine(path) => {
                actions.push(EditorAction::MoveProjectToEngine(path))
            }
            LaunchAction::LaunchProject(path) => actions.push(EditorAction::LaunchProject(path)),
            LaunchAction::CancelLaunch => actions.push(EditorAction::CancelLaunch),
        }
    }
}

/// Says that a project is being built, and what it is building.
fn draw_connecting_banner(ui: &mut egui::Ui, output: &[String]) {
    let frame = egui::Frame::group(ui.style()).fill(egui::Color32::from_rgb(48, 40, 16));
    frame.show(ui, |ui| {
        ui.horizontal(|ui| {
            ui.add(egui::Spinner::new().size(14.0));
            ui.label(
                egui::RichText::new("Building the project")
                    .strong()
                    .color(egui::Color32::from_rgb(230, 205, 130)),
            );

            // Cargo's own words, not a percentage we would have to invent:
            // "Compiling kooch_render" is true, and a bar would not be.
            if let Some(last) = output.iter().rev().find(|line| !line.trim().is_empty()) {
                ui.label(
                    egui::RichText::new(last.trim())
                        .monospace()
                        .size(11.0)
                        .weak(),
                );
            }

            // The output is here rather than only in the Console, because
            // this is the surface a user is already looking at while they
            // wait — and if the build fails, what they need to send on.
            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                if ui
                    .add_enabled(
                        !output.is_empty(),
                        egui::Button::new(format!("{} Copy", crate::icons::COPY)),
                    )
                    .on_hover_text("Copy the build output so far")
                    .clicked()
                {
                    ui.ctx().copy_text(output.join("\n"));
                }
            });
        });
    });
    // Without this the spinner freezes between input events: an idle
    // editor sleeps now (#656), and a spinner that does not move is worse
    // than no spinner at all.
    ui.ctx().request_repaint();
}

/// Covers `rect` with a layer that dims it and swallows the pointer.
fn draw_engine_notice(
    ui: &egui::Ui,
    status: &crate::engine_vendor::EngineStatus,
    actions: &mut Vec<EditorAction>,
) {
    let mut answered = None;
    egui::Window::new(format!("{} Engine", icons::PACKAGE))
        .collapsible(false)
        .resizable(false)
        // Centred, not tucked into a corner. It is a question about whether the next build takes
        // minutes; in the bottom right it read as a notification to ignore, which on a 4K screen is
        // a long way from where anyone is looking.
        .anchor(egui::Align2::CENTER_CENTER, [0.0, 0.0])
        .show(ui.ctx(), |ui| {
            ui.set_max_width(380.0);
            ui.label(status.headline());
            ui.add_space(6.0);

            if let Some(path) = status.installed.as_ref() {
                ui.weak(path.display().to_string());
                ui.add_space(6.0);
            }

            match status.difference {
                // 🔴 The version cannot tell these apart, so the text has to. Same number on both
                // sides and a real difference is the normal state while the engine itself is being
                // worked on.
                crate::engine_vendor::Difference::Rebuilt => ui.weak(
                    "Installing replaces it. The next build of this project is a full \
                     rebuild, and anything already compiled against the old engine is \
                     rebuilt with it.",
                ),
                // This editor cannot install that version — writing its
                // own source under another version's name puts an engine
                // on disk under a name that is not its own (#761).
                _ => ui.weak(
                    "This editor can only install the version it ships. Installing moves \
                     the project onto it, and the next build is a full rebuild.",
                ),
            };
            ui.add_space(12.0);

            ui.horizontal(|ui| {
                if ui
                    .button("Install")
                    .on_hover_text("Replaces the installed engine with this editor's")
                    .clicked()
                {
                    answered = Some(true);
                }
                if ui
                    .button("Keep")
                    .on_hover_text(
                        "Leaves it alone. Holds until something else installs over it — \
                         engines are named by version, so two of the same version have \
                         nowhere separate to live.",
                    )
                    .clicked()
                {
                    answered = Some(false);
                }
            });
        });

    // Both answers are actions: this draws, and the action layer owns the
    // state. Keeping has to be said out loud too, or the notice returns
    // next frame.
    match answered {
        Some(true) => actions.push(EditorAction::UpdateEngine),
        Some(false) => actions.push(EditorAction::KeepEngine),
        None => {}
    }
}

fn draw_prefab_overwrite_prompt(
    ui: &egui::Ui,
    pending: &PendingPrefabOverwrite,
    actions: &mut Vec<EditorAction>,
) {
    let name = pending
        .path
        .file_name()
        .map(|n| n.to_string_lossy().into_owned())
        .unwrap_or_else(|| pending.path.display().to_string());

    let mut answered = None;
    egui::Modal::new(egui::Id::new("prefab_overwrite_prompt")).show(ui.ctx(), |ui| {
        ui.set_width(360.0);
        ui.heading(format!("{} Replace prefab?", icons::PACKAGE));
        ui.add_space(6.0);
        // The file name, not "a prefab": the user is answering about
        // something they can recognise.
        ui.label(format!("{name} already exists."));
        ui.add_space(2.0);
        ui.weak("Its contents are replaced. Anything already referencing it keeps working — the file keeps its id.");
        ui.add_space(12.0);
        ui.horizontal(|ui| {
            if ui.button("Cancel").clicked() {
                answered = Some(false);
            }
            if ui.button("Replace").clicked() {
                answered = Some(true);
            }
        });
    });

    // Both answers are actions: this function draws, and the action layer
    // owns the pending state. Cancelling still has to be said out loud, or
    // the prompt would come back next frame.
    match answered {
        Some(true) => actions.push(EditorAction::SavePrefab {
            entity: pending.entity,
            dest: pending.dest.clone(),
            overwrite: true,
        }),
        Some(false) => actions.push(EditorAction::CancelPrefabOverwrite),
        None => {}
    }
}

fn shade_out(ui: &egui::Ui, rect: egui::Rect) {
    let area = egui::Area::new(ui.id().with("dock_shade"))
        .order(egui::Order::Foreground)
        .fixed_pos(rect.min)
        .interactable(true);

    area.show(ui.ctx(), |ui| {
        // The response is the functional half: allocated over the whole
        // rect so the pointer lands here and not on a panel.
        ui.allocate_response(rect.size(), egui::Sense::click_and_drag());
        ui.painter().rect_filled(
            rect,
            0.0,
            // Dark enough to read as "not now", light enough that the
            // panels stay legible — a user waiting on a build still wants
            // to see the Console scroll past.
            egui::Color32::from_black_alpha(110),
        );
    });
}

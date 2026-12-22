//! egui_dock TabViewer implementation for the editor dock area.

use std::collections::HashMap;

use egui_dock::TabViewer;
use glam::Vec3;

use kooch_ecs::entity::Entity;
use kooch_render::meshlet::{
    MeshletDebugCaps, MeshletDebugMode, MeshletLodSettings, MeshletRenderStats,
};

use kooch_gizmos_handles::{HandleMode, SnapSettings};

use crate::actions::EditorAction;
use crate::editor_camera::EditorCameraController;
use crate::editor_camera::input::ViewportInputDelta;
use crate::panels::archetypes::draw_archetypes_content;
use crate::panels::asset_browser::draw_asset_browser_content;
use crate::panels::components::draw_components_content;
use crate::panels::game::draw_game_content;
use crate::panels::inspector::AssetSnapshot;
use crate::panels::inspector::draw_inspector_content;
use crate::panels::view::draw_view_content;
use crate::panels::world::draw_world_content;
use crate::state::{
    ArchetypeDisplayInfo, ComponentTypeInfo, EditorTab, EntityDisplayInfo, EulerCacheKey,
    ReflectedTypeInfo, RotationDisplayMode,
};

pub(crate) struct EditorTabViewer<'a> {
    /// What the Game panel renders at, and the display's sizes it offers.
    pub(crate) game_resolution: &'a mut crate::panels::game::GameResolution,
    /// A tab the user asked to open in its own window (#1196); the dock lets go of it after drawing.
    pub(crate) detach: Option<EditorTab>,
    /// Which panel the keyboard belongs to, updated here as panels are
    /// drawn. `None` before the user has clicked anything.
    pub(crate) focused_tab: &'a mut Option<EditorTab>,
    /// The colour a focused panel is lit with, read from the theme so it
    /// follows it rather than being a second opinion about it.
    pub(crate) accent: egui::Color32,
    /// The Asset Browser's keyboard cursor and the rows it walks.
    pub(crate) asset_nav: &'a mut crate::panels::asset_browser::AssetNav,
    /// The Inspector's cursor over component sections.
    pub(crate) inspector_nav: &'a mut crate::panels::inspector::InspectorNav,
    pub(crate) entities: &'a [EntityDisplayInfo],
    pub(crate) scenes: &'a [crate::state::SceneDisplayInfo],
    /// What the project schedules, and which of it is running (#982).
    pub(crate) systems: &'a [kooch_remote::protocol::SystemEntry],
    pub(crate) archetypes: &'a [ArchetypeDisplayInfo],
    pub(crate) component_types: &'a [ComponentTypeInfo],
    pub(crate) selected: &'a mut Vec<Entity>,
    /// Entities whose gizmos stay drawn while something else is selected.
    pub(crate) pinned: &'a mut std::collections::HashSet<Entity>,
    pub(crate) reflected_types: &'a [ReflectedTypeInfo],
    /// The project's layer names, for the masks the Inspector draws by name (#1218).
    pub(crate) layer_labels: &'a [String],
    pub(crate) actions: &'a mut Vec<EditorAction>,
    pub(crate) entity_count: usize,
    pub(crate) archetype_count: usize,
    pub(crate) active_archetype_count: usize,
    pub(crate) last_clicked_index: &'a mut Option<usize>,
    pub(crate) viewport_texture_id: egui::TextureId,
    pub(crate) viewport_request: &'a mut Option<(u32, u32)>,
    /// Game panel's offscreen texture — a second view of the same
    /// stage, through the gameplay camera (#592).
    pub(crate) game_texture_id: egui::TextureId,
    pub(crate) game_request: &'a mut Option<(u32, u32)>,
    /// Whether the last frame found a gameplay camera to render.
    pub(crate) game_has_camera: bool,
    /// The selected vcam's framing, drawn over the image while it is authored (#1252).
    pub(crate) game_rig: Option<crate::panels::game::rig_overlay::RigView>,
    /// Whether the game image was clicked this frame — what captures the cursor (#1266).
    pub(crate) game_clicked: &'a mut bool,
    /// Set while drawing when Game is the focused tab. Drives whether the project receives input —
    /// a key pressed with the World panel selected is an editor shortcut, not a jump.
    pub(crate) input_owner: &'a mut crate::input_focus::InputOwner,
    pub(crate) viewport_input: &'a mut Option<ViewportInputDelta>,
    pub(crate) editor_camera_controller: &'a EditorCameraController,
    pub(crate) rotation_euler_cache: &'a mut HashMap<EulerCacheKey, Vec3>,
    pub(crate) rotation_display_mode: &'a mut RotationDisplayMode,
    pub(crate) snap_settings: &'a mut SnapSettings,
    pub(crate) handle_mode: HandleMode,
    /// Translate, Rotate, Scale: whether the selection accepts each.
    pub(crate) handle_offers: [bool; 3],
    /// `true` when at least one currently-selected entity carries a
    /// `Transform` — gates the viewport's Local/World toggle.
    pub(crate) selection_has_transform: bool,
    /// Whether a click selects an entity or a face.
    pub(crate) element_mode: &'a mut crate::block_edit::ElementMode,
    /// Whether the selection is a single block — the only case where
    /// face mode has anything to act on.
    pub(crate) editing_a_block: bool,
    /// The block's painted faces, for the panel that runs them down a curve (#1526).
    pub(crate) picked_faces: Option<(Entity, usize)>,
    pub(crate) editing_a_spline: bool,
    /// Which gizmo groups draw. Threaded through so the Gizmos dropdown
    /// can mutate it from the viewport toolbar.
    pub(crate) gizmo_visibility: &'a mut crate::gizmos::GizmoVisibility,
    pub(crate) physics_debug: &'a mut crate::gizmos::PhysicsSwitches,
    /// Whether anyone is looking at the metrics that cost to take (#703).
    pub(crate) hud_visibility: &'a mut crate::perf::HudVisibility,
    pub(crate) log_buffer: Option<&'a kooch_core::LogBuffer>,
    pub(crate) console: &'a mut crate::panels::console::ConsoleState,
    /// The registered visualizers, grouped by category, for that dropdown.
    pub(crate) gizmo_groups: &'a [crate::gizmos::GizmoGroup],
    /// Per-frame snapshot of the `AssetDatabase` consumed by the
    /// inspector's typed asset picker.
    pub(crate) asset_catalog: &'a [crate::panels::inspector::AssetCatalogEntry],
    /// Asset Browser selection (owned by the overlay). Row clicks mutate
    /// it; the render system reads it to pre-resolve `asset_detail`.
    pub(crate) selected_asset: &'a mut Option<kooch_core::Guid>,
    /// What the Build panel draws: the presets, the running job's status
    /// and cargo's output (#758).
    pub(crate) build: &'a crate::panels::build::BuildPanel,
    /// Which preset the Build panel has selected. Separate from
    /// `selected_asset`: choosing a preset shows it in the Inspector, but
    /// selecting something else there must not change what Build builds.
    pub(crate) build_selection: &'a mut Option<kooch_core::Guid>,
    /// Data snapshot for the selected asset, resolved before the frame.
    /// `None` when nothing is selected or the snapshot is still pending.
    pub(crate) asset_detail: Option<&'a AssetSnapshot>,
    /// The `.inputmap` open in the Input Map panel, if any.
    pub(crate) open_input_map: Option<&'a crate::state::OpenInputMap>,
    /// The open shader graph, edited in place by the node panel (#1159).
    pub(crate) open_shader_graph: Option<&'a mut crate::state::OpenShaderGraph>,
    /// The `.kxml` open in the UI Builder (#280).
    pub(crate) ui_builder: Option<&'a mut crate::ui_builder::UiBuilder>,
    /// Editor panels drawn by `kooch_ui` (#1776).
    pub(crate) ui_panels: Option<&'a mut crate::ui_panel::UiPanels>,
    /// The image open in the Image view (#1792).
    pub(crate) open_image: Option<&'a crate::image_view::OpenImage>,
    /// The Shader Graph preview's texture, the shape it is showing, and why it is not showing one.
    pub(crate) preview_texture_id: egui::TextureId,
    pub(crate) preview_primitive: usize,
    pub(crate) preview_refusal: Option<&'a str>,
    /// GPU milliseconds per shader scope, from the last finished frame (#1159).
    pub(crate) shader_costs: &'a [(String, f32)],
    pub(crate) preview_request: &'a mut Option<crate::viewport::PreviewRequest>,
    /// Asset Browser folder selection — the drag-and-drop import target.
    pub(crate) current_folder: &'a mut Option<std::path::PathBuf>,
    /// Project / engine `assets/` roots, for the Asset Browser tree.
    pub(crate) engine_assets_root: Option<&'a std::path::Path>,
    pub(crate) project_assets_root: Option<&'a std::path::Path>,
    /// Whether Ctrl+V has anything to paste, so the World panel's button
    /// can be greyed rather than silently doing nothing.
    pub(crate) clipboard_has_entities: bool,
    /// The scene the project opens with, for the Asset Browser to mark
    /// (#808). Resolved once per frame from the manifest.
    pub(crate) main_scene: Option<&'a std::path::Path>,
    /// The `.rendersettings` the project applies (#2193).
    pub(crate) active_settings: Option<kooch_core::Guid>,
    /// Selector for the meshlet pipeline's debug visualization
    /// (#451). Mutated by the View toolbar dropdown.
    pub(crate) meshlet_debug_mode: &'a mut MeshletDebugMode,
    /// Capability probe (#454). Decides which debug modes the View /
    /// Performance dropdowns surface based on the device's
    /// `Features::TEXTURE_ATOMIC` exposure.
    pub(crate) meshlet_debug_caps: MeshletDebugCaps,
    /// What the light isolated by `SingleLight` actually casts (#743).
    pub(crate) single_light_note: Option<&'a str>,
    /// Continuous-LOD threshold (#462). Mutated by the View toolbar
    /// slider so artists can sanity-check the chain at editor
    /// distances without rebuilding any pipeline state.
    pub(crate) meshlet_lod_settings: &'a mut MeshletLodSettings,
    /// Top of scale for the lights-per-pixel view (#817).
    pub(crate) lights_hot: &'a mut kooch_lighting::LightsHot,
    /// The froxel grid's reach, tuned beside the view that shows what it
    /// costs (#820).
    pub(crate) cluster_settings: &'a mut kooch_lighting::ClusterSettings,
    /// Where the shading model stops paying for specular (#821).
    pub(crate) specular_floor: &'a mut kooch_lighting::SpecularFloor,
    /// Per-frame meshlet pipeline counters republished as a Resource by
    /// the viewport render. Read-only, surfaced through the View
    /// toolbar's stats overlay.
    pub(crate) meshlet_stats: MeshletRenderStats,
    /// The GAME viewport's own stats. 🔴 Separate from the field above,
    /// which belongs to the View camera: one slot for two cameras is
    /// what made the Game tab's overlay report the Edit view's frustum.
    pub(crate) game_stats: MeshletRenderStats,
    /// Per-frame perf HUD counters (#463). Read-only, surfaced
    /// through the View toolbar's perf overlay (always visible).
    pub(crate) perf_stats: crate::perf::EditorPerfStats,
    /// The editor camera's rotation this frame, for the View panel's
    /// navigation gizmo. `None` before the camera spawns.
    pub(crate) editor_camera_rotation: Option<glam::Quat>,
}

impl<'a> TabViewer for EditorTabViewer<'a> {
    type Tab = EditorTab;

    /// egui_dock 0.20's default; kept so the dock's stored per-tab state keeps its ids.
    fn id(&mut self, tab: &mut Self::Tab) -> egui::Id {
        match tab {
            // By file, not by title: a renamed panel keeps its place.
            EditorTab::Project(guid) => egui::Id::new(("project_panel", *guid)),
            _ => egui::Id::new(self.title(tab).text()),
        }
    }

    fn title(&mut self, tab: &mut Self::Tab) -> egui::WidgetText {
        let name = match tab {
            EditorTab::Project(guid) => self
                .ui_panels
                .as_deref()
                .and_then(|panels| panels.name_of(*guid)),
            _ => None,
        };
        match name {
            Some(name) => format!("{} {name}", crate::icons::SLIDERS).into(),
            None => tab.to_string().into(),
        }
    }

    /// Lights the focused panel's own border, rather than drawing a line inside its contents.
    fn tab_style_override(
        &self,
        tab: &Self::Tab,
        global: &egui_dock::TabStyle,
    ) -> Option<egui_dock::TabStyle> {
        if *self.focused_tab != Some(*tab) {
            return None;
        }
        let mut style = global.clone();
        style.tab_body.stroke.color = self.accent;
        // Hairlines disappear at a bright colour as readily as at a dim
        // one; a focused border has to survive being looked at.
        style.tab_body.stroke.width = style.tab_body.stroke.width.max(1.0);
        for interaction in [
            &mut style.active,
            &mut style.focused,
            &mut style.active_with_kb_focus,
            &mut style.focused_with_kb_focus,
        ] {
            interaction.outline_color = self.accent;
        }
        Some(style)
    }

    fn ui(&mut self, ui: &mut egui::Ui, tab: &mut Self::Tab) {
        // One place decides focus for every panel, including View.
        let body = ui.available_rect_before_wrap();
        let pressed_here = ui.input(|i| {
            i.pointer.any_pressed()
                && i.pointer
                    .interact_pos()
                    .is_some_and(|pos| body.contains(pos))
        });
        if pressed_here {
            *self.focused_tab = Some(*tab);
        }
        let focused = *self.focused_tab == Some(*tab);
        // Resolved here because this is where panel focus is known, and resolved once: consumers
        // ask `belongs_to`, they do not rebuild the rule.
        *self.input_owner =
            crate::input_focus::resolve(*self.focused_tab, ui.ctx().text_edit_focused());

        // A cursor left lit on a panel that no longer owns the keyboard is a highlight that means
        // nothing: it says "the arrows go here" when they do not. Clearing it on focus loss is the
        // whole fix.
        if !focused {
            match tab {
                EditorTab::AssetBrowser => self.asset_nav.cursor = None,
                EditorTab::Inspector => self.inspector_nav.cursor = None,
                EditorTab::Console => self.console.clear_cursor(),
                _ => {}
            }
        }

        match tab {
            EditorTab::World => draw_world_content(
                ui,
                focused,
                self.entities,
                self.selected,
                self.pinned,
                self.reflected_types,
                self.actions,
                self.entity_count,
                self.archetype_count,
                self.active_archetype_count,
                self.last_clicked_index,
                self.scenes,
                self.clipboard_has_entities,
            ),
            EditorTab::Game => {
                let viewport = ui.available_rect_before_wrap();
                crate::shortcuts::debug_view(
                    ui,
                    viewport,
                    *self.input_owner == crate::input_focus::InputOwner::Game,
                    self.meshlet_debug_mode,
                    self.meshlet_debug_caps,
                );
                *self.game_clicked |= draw_game_content(
                    ui,
                    self.game_texture_id,
                    self.game_request,
                    self.game_resolution,
                    self.game_has_camera,
                    self.game_rig.clone(),
                    self.perf_stats,
                    self.game_stats,
                    self.meshlet_debug_mode,
                    self.meshlet_debug_caps,
                    self.single_light_note,
                    self.meshlet_lod_settings,
                    self.lights_hot,
                    self.cluster_settings,
                    self.specular_floor,
                    self.hud_visibility,
                )
            }
            EditorTab::View => {
                let viewport = ui.available_rect_before_wrap();
                crate::shortcuts::debug_view(
                    ui,
                    viewport,
                    *self.input_owner == crate::input_focus::InputOwner::ViewCamera,
                    self.meshlet_debug_mode,
                    self.meshlet_debug_caps,
                );
                draw_view_content(
                    ui,
                    *self.input_owner == crate::input_focus::InputOwner::ViewCamera,
                    self.viewport_texture_id,
                    self.viewport_request,
                    self.viewport_input,
                    self.editor_camera_controller,
                    self.handle_mode,
                    self.handle_offers,
                    self.rotation_display_mode,
                    self.snap_settings,
                    self.selection_has_transform,
                    self.gizmo_visibility,
                    self.gizmo_groups,
                    self.physics_debug,
                    self.actions,
                    self.editor_camera_rotation,
                    self.element_mode,
                    self.editing_a_block,
                    self.editing_a_spline,
                );
                crate::panels::view::debug_picker::draw(
                    ui,
                    viewport,
                    self.meshlet_debug_mode,
                    self.meshlet_debug_caps,
                );
            }
            EditorTab::Console => {
                crate::panels::console::draw_console(ui, focused, self.log_buffer, self.console)
            }
            EditorTab::Inspector => draw_inspector_content(
                ui,
                focused,
                self.inspector_nav,
                self.entities,
                self.selected,
                self.reflected_types,
                self.actions,
                self.rotation_euler_cache,
                self.rotation_display_mode,
                self.asset_catalog,
                *self.selected_asset,
                self.asset_detail,
                self.layer_labels,
                self.picked_faces,
            ),
            EditorTab::ShaderGraph => {
                let path = self
                    .open_shader_graph
                    .as_ref()
                    .map(|open| open.path.clone());
                let dirty = self
                    .open_shader_graph
                    .as_ref()
                    .is_some_and(|open| open.dirty);
                let before = self.open_shader_graph.as_ref().map(|open| {
                    (
                        crate::shader_graph::snapshot(&open.graph),
                        open.annotations.clone(),
                    )
                });
                let cost_ms = path.as_deref().and_then(|path| self.shader_cost(path));
                let (graph, annotations) = match self.open_shader_graph.as_deref_mut() {
                    Some(open) => (Some(&mut open.graph), Some(&mut open.annotations)),
                    None => (None, None),
                };
                let requested = crate::panels::shader_graph::draw_shader_graph_content(
                    ui,
                    crate::panels::shader_graph::ShaderGraphView {
                        graph,
                        annotations,
                        path: path.as_deref(),
                        dirty,
                        preview: crate::panels::shader_graph::PreviewView {
                            texture: self.preview_texture_id,
                            primitive: self.preview_primitive,
                            refusal: self.preview_refusal,
                            request: self.preview_request,
                        },
                        catalog: self.asset_catalog,
                        cost_ms,
                    },
                );
                // Anything the panel changed makes the file behind it stale.
                if let Some(open) = self.open_shader_graph.as_mut()
                    && before.is_some_and(|(graph, annotations)| {
                        graph != crate::shader_graph::snapshot(&open.graph)
                            || annotations != open.annotations
                    })
                {
                    open.dirty = true;
                }
                for request in requested {
                    self.actions.push(match request {
                        crate::panels::shader_graph::ShaderGraphAction::Save => {
                            EditorAction::SaveShaderGraph
                        }
                    });
                }
            }
            EditorTab::Archetypes => draw_archetypes_content(ui, self.archetypes),
            // The map and the live values are not plumbed through yet —
            // the panel already says what to do with no map open, which
            // is the honest state until the asset handle reaches here.
            EditorTab::InputMap => {
                let requested = crate::panels::input_map::draw_input_map_content(
                    ui,
                    crate::panels::input_map::InputMapView {
                        map: self.open_input_map.map(|open| &open.map),
                        // Live values arrive over the protocol from the
                        // host, which is the only process that simulates.
                        live: &[],
                        awaiting: None,
                        dirty: self.open_input_map.is_some_and(|open| open.dirty),
                        selected: self.open_input_map.and_then(|open| open.selected),
                        single_action: self.open_input_map.is_some_and(|open| {
                            open.kind == crate::state::OpenInputKind::SingleAction
                        }),
                    },
                );
                for request in requested {
                    self.actions.push(match request {
                        crate::panels::input_map::InputMapAction::Save => {
                            crate::actions::EditorAction::SaveInputMap
                        }
                        edit => crate::actions::EditorAction::EditInputMap(edit),
                    });
                }
            }
            EditorTab::Components => draw_components_content(ui, self.component_types),
            EditorTab::UiBuilder => crate::panels::ui_builder::draw_ui_builder(
                ui,
                self.ui_builder.as_deref_mut(),
                self.asset_catalog,
            ),
            EditorTab::ImageView => {
                crate::panels::image_view::draw(ui, self.open_image, self.actions)
            }
            EditorTab::Systems => {
                crate::panels::systems::draw_systems_content(ui, self.systems, self.actions)
            }
            EditorTab::Project(guid) => {
                let (panel, handlers) = self
                    .ui_panels
                    .as_deref_mut()
                    .map_or((None, None), |panels| panels.project_shown(*guid));
                crate::panels::project_panel::draw(
                    ui,
                    panel,
                    handlers,
                    self.entities,
                    self.selected,
                    self.actions,
                )
            }
            EditorTab::Profiler => crate::panels::profiler::draw_profiler_content(
                ui,
                self.asset_catalog,
                self.shader_costs,
            ),
            EditorTab::Performance => crate::panels::performance::draw_performance_panel(
                ui,
                self.perf_stats,
                self.meshlet_stats,
                self.meshlet_debug_mode,
                self.meshlet_debug_caps,
                self.meshlet_lod_settings,
                self.lights_hot,
                self.cluster_settings,
                self.specular_floor,
                *self.game_request,
                self.hud_visibility,
                self.single_light_note,
            ),
            EditorTab::Build => crate::panels::build::draw_build_content(
                ui,
                self.build,
                self.build_selection,
                self.selected_asset,
                self.actions,
            ),
            EditorTab::AssetBrowser => {
                let (panel, data_types) = match self.ui_panels.as_deref_mut() {
                    Some(panels) => (Some(&mut panels.asset_browser), &panels.data_types[..]),
                    None => (None, &[][..]),
                };
                draw_asset_browser_content(
                    ui,
                    focused,
                    self.asset_nav,
                    self.asset_catalog,
                    self.selected_asset,
                    self.current_folder,
                    self.engine_assets_root,
                    self.project_assets_root,
                    self.main_scene,
                    self.active_settings,
                    panel,
                    data_types,
                    self.actions,
                )
            }
        }
    }

    fn context_menu(&mut self, ui: &mut egui::Ui, tab: &mut Self::Tab, _path: egui_dock::NodePath) {
        if ui
            .button(format!("{} Open in window", crate::icons::ARROW_SQUARE_OUT))
            .on_hover_text("Move this panel to a window of its own; closing it docks it back")
            .clicked()
        {
            self.detach = Some(*tab);
            ui.close();
        }
    }

    fn closeable(&mut self, _tab: &mut Self::Tab) -> bool {
        true
    }

    fn on_close(&mut self, tab: &mut Self::Tab) -> egui_dock::tab_viewer::OnCloseResponse {
        if *tab == EditorTab::Profiler {
            crate::panels::profiler::close();
        }
        egui_dock::tab_viewer::OnCloseResponse::Close
    }
}

impl EditorTabViewer<'_> {
    fn shader_cost(&self, path: &std::path::Path) -> Option<f32> {
        crate::panels::profiler::shader_cost(self.asset_catalog, self.shader_costs, path)
    }
}

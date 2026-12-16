//! View panel — viewport image + handle-mode toolbar overlay.

mod commands_overlay;
pub(crate) mod debug_picker;

use crate::editor_camera::EditorCameraController;
use crate::editor_camera::input::{HandleModeRequest, ViewportInputDelta, collect_viewport_input};
use crate::icons;
use crate::state::RotationDisplayMode;
use kooch_gizmos_handles::{HandleMode, SnapSettings};

const TOOLBAR_BUTTON_SIZE: f32 = 28.0;
const TOOLBAR_PADDING: f32 = 6.0;
const TOOLBAR_OFFSET: egui::Vec2 = egui::vec2(8.0, 8.0);

/// Draws the viewport image + the mode + Local/World toolbar.
#[allow(clippy::too_many_arguments)]
pub(crate) fn draw_view_content(
    ui: &mut egui::Ui,
    focused: bool,
    texture_id: egui::TextureId,
    request: &mut Option<(u32, u32)>,
    input: &mut Option<ViewportInputDelta>,
    controller: &EditorCameraController,
    current_mode: HandleMode,
    offered: [bool; 3],
    rotation_mode: &mut RotationDisplayMode,
    snap_settings: &mut SnapSettings,
    selection_has_transform: bool,
    gizmo_visibility: &mut crate::gizmos::GizmoVisibility,
    gizmo_groups: &[crate::gizmos::GizmoGroup],
    physics_debug: &mut crate::gizmos::PhysicsSwitches,
    actions: &mut Vec<crate::actions::EditorAction>,
    camera_rotation: Option<glam::Quat>,
    element_mode: &mut crate::block_edit::ElementMode,
    editing_a_block: bool,
    editing_a_spline: bool,
) {
    let available = ui.available_size();
    let pixels_per_point = ui.ctx().pixels_per_point();

    let physical = (
        ((available.x * pixels_per_point).round() as i32).max(1) as u32,
        ((available.y * pixels_per_point).round() as i32).max(1) as u32,
    );
    *request = Some(physical);

    if available.x < 1.0 || available.y < 1.0 {
        return;
    }

    let panel_origin = ui.cursor().min;

    // Allocate the interactive viewport image first (it captures camera input). The toolbar is
    // drawn on top using a child UI placed at the top-left corner of the panel rect so its clicks
    // do not fall through to the viewport drag layer.
    let response =
        ui.add(egui::Image::new((texture_id, available)).sense(egui::Sense::click_and_drag()));
    let mut delta = collect_viewport_input(&response, ui, controller, focused);

    // A prefab dropped here lands under the cursor. What is passed on is the cursor, not a world
    // position: unprojecting needs the camera's orientation, which lives on the camera entity and
    // not in anything this panel is handed. See `viewport_pick`.
    if response
        .dnd_hover_payload::<crate::drag_drop::DraggedAsset>()
        .is_some_and(|a| crate::drag_drop::spawns(&a.type_name))
    {
        ui.painter().rect_stroke(
            response.rect,
            0.0,
            egui::Stroke::new(2.0, egui::Color32::from_rgb(60, 200, 100)),
            egui::StrokeKind::Inside,
        );
        if let Some(prefab) = response.dnd_release_payload::<crate::drag_drop::DraggedAsset>() {
            // `cursor_local` is `None` once the pointer leaves the image, so
            // a release recorded outside it has no place to name and falls
            // back to the authored position rather than to a guess.
            let at = match delta.cursor_local {
                Some(cursor) => crate::viewport_pick::DropPoint::Viewport {
                    cursor,
                    viewport_size: delta.viewport_size,
                },
                None => crate::viewport_pick::DropPoint::Authored,
            };
            actions.push(crate::actions::EditorAction::InstantiatePrefab {
                prefab: prefab.guid,
                at,
            });
        }
    }

    // Spawning where the author is looking, with the entries the World panel already offers.
    //
    // 🔴 The cursor is remembered when the button goes down, not read when an entry is picked:
    // the menu outlives the frame that opened it, and by then the pointer is on the entry rather
    // than on the place that was meant (#1459).
    //
    // Right-mouse is also fly mode. egui opens this on a CLICK, and a fly is a drag — so holding
    // right to look around ends without a menu, and only a tap on the spot asks for one.
    let spawn_at = ui.id().with("spawn_at");
    // 🔴 The PRESS, not the click. A click is reported after the button comes back up, by which
    // point egui may already have opened the menu — and a capture that depends on the click
    // firing is a capture that silently records nothing. The press always precedes the menu.
    let pressed = ui.input(|i| i.pointer.button_pressed(egui::PointerButton::Secondary));
    if pressed && response.hovered() {
        let at = match delta.cursor_local {
            Some(cursor) => crate::viewport_pick::DropPoint::Viewport {
                cursor,
                viewport_size: delta.viewport_size,
            },
            None => crate::viewport_pick::DropPoint::Authored,
        };
        ui.ctx().data_mut(|data| data.insert_temp(spawn_at, at));
    }
    response.context_menu(|ui| {
        let at = ui
            .ctx()
            .data(|data| data.get_temp(spawn_at))
            .unwrap_or(crate::viewport_pick::DropPoint::Authored);
        crate::panels::world::spawn_menu::spawn_entries(
            ui,
            actions,
            crate::actions::SpawnTarget::Active,
            at,
        );
    });

    // Horizontal toolbar at the top edge of the viewport. Hosts only gizmo controls (mode + basis +
    // snap), shown when a Transform is actually selected.
    if selection_has_transform {
        let toolbar_rect = egui::Rect::from_min_size(
            panel_origin + TOOLBAR_OFFSET,
            egui::vec2(560.0, TOOLBAR_BUTTON_SIZE + TOOLBAR_PADDING * 2.0),
        );
        let mut toolbar_ui = ui.new_child(
            egui::UiBuilder::new()
                .max_rect(toolbar_rect)
                .layout(egui::Layout::left_to_right(egui::Align::Center)),
        );

        egui::Frame::new()
            .fill(egui::Color32::from_rgba_unmultiplied(20, 20, 24, 200))
            .corner_radius(egui::CornerRadius::same(6))
            .inner_margin(egui::Margin::same(TOOLBAR_PADDING as i8))
            .show(&mut toolbar_ui, |ui| {
                ui.spacing_mut().item_spacing.x = TOOLBAR_PADDING * 0.5;
                if mode_button(
                    ui,
                    icons::ARROWS_OUT_CARDINAL,
                    "Move (W)",
                    current_mode == HandleMode::Translate,
                    offered[0],
                ) {
                    delta.mode_request = Some(HandleModeRequest::Translate);
                }
                if mode_button(
                    ui,
                    icons::ARROWS_CLOCKWISE,
                    "Rotate (E)",
                    current_mode == HandleMode::Rotate,
                    offered[1],
                ) {
                    delta.mode_request = Some(HandleModeRequest::Rotate);
                }
                if mode_button(
                    ui,
                    icons::ARROWS_OUT_SIMPLE,
                    "Scale (R)",
                    current_mode == HandleMode::Scale,
                    offered[2],
                ) {
                    delta.mode_request = Some(HandleModeRequest::Scale);
                }

                ui.separator();

                if mode_button(
                    ui,
                    icons::MAP_PIN_SIMPLE_AREA,
                    "Local — handles follow entity rotation",
                    *rotation_mode == RotationDisplayMode::Local,
                    true,
                ) {
                    *rotation_mode = RotationDisplayMode::Local;
                }
                if mode_button(
                    ui,
                    icons::GLOBE_SIMPLE,
                    "World — handles aligned to world axes",
                    *rotation_mode == RotationDisplayMode::World,
                    true,
                ) {
                    *rotation_mode = RotationDisplayMode::World;
                }

                ui.separator();

                // Snap step values. Reuse the move / rotate glyphs as prefixes so users associate
                // each spinner with the matching gizmo mode without spending toolbar width on text
                // labels.
                ui.add(
                    crate::numeric::drag(&mut snap_settings.translate)
                        .speed(0.01)
                        .range(0.001..=10.0)
                        .max_decimals(3)
                        .prefix(format!("{} ", icons::ARROWS_OUT_CARDINAL)),
                )
                .on_hover_text("Translate snap step (world units, hold Ctrl while dragging)");

                ui.add(
                    crate::numeric::drag(&mut snap_settings.rotate_deg)
                        .speed(0.1)
                        .range(0.1..=180.0)
                        .suffix("°")
                        .max_decimals(1)
                        .prefix(format!("{} ", icons::ARROWS_CLOCKWISE)),
                )
                .on_hover_text("Rotate snap step (degrees, hold Ctrl while dragging)");

                ui.separator();

                // 🔴 Only where it can do something.
                if editing_a_block {
                    // Icons, not labels: four words is a sentence you re-read on every switch, and
                    // this is the row an author touches most. The name stays in the tooltip, which
                    // is where a glyph nobody recognises yet gets explained.
                    for mode in crate::block_edit::ElementMode::ALL {
                        if ui
                            .selectable_label(*element_mode == mode, mode.icon())
                            .on_hover_text(mode.label())
                            .clicked()
                        {
                            *element_mode = mode;
                        }
                    }
                    ui.separator();
                }

                // Gizmo visibility. Marked when something is hidden, so a missing outline is
                // traceable to a choice rather than looking like a broken gizmo — which is the
                // failure this menu exists to prevent.
                let filtered = gizmo_visibility.has_exceptions();
                let label = if filtered {
                    format!("{} Gizmos*", icons::EYE)
                } else {
                    format!("{} Gizmos", icons::EYE)
                };
                ui.menu_button(label, |ui| {
                    ui.set_min_width(200.0);
                    crate::gizmos::draw_gizmo_menu(ui, gizmo_visibility, gizmo_groups);
                })
                .response
                .on_hover_text(if filtered {
                    "Some gizmos are hidden"
                } else {
                    "Choose which gizmos draw"
                });

                // The solver's own account of itself, separate from the Gizmos menu on purpose:
                // those draw components, this draws what the physics world actually holds, and the
                // whole value is in being able to compare the two.
                let active = physics_debug.any();
                let label = if active {
                    format!("{} Physics*", icons::SLIDERS)
                } else {
                    format!("{} Physics", icons::SLIDERS)
                };
                ui.menu_button(label, |ui| {
                    ui.set_min_width(240.0);
                    draw_physics_debug_menu(ui, physics_debug);
                })
                .response
                .on_hover_text(if active {
                    "The physics overlay is on — it costs frame time"
                } else {
                    "Draw what the solver holds: contacts, joints, mass"
                });
            });
    }

    // The navigation gizmo — Godot's "compass". Clicking an axis ball
    // snaps the camera to that view, keeping focus point and distance.
    if let Some(rotation) = camera_rotation {
        axis_gizmo(ui, panel_origin, available, rotation, &mut delta);
    }

    // What the viewport responds to right now. Last, so it draws over the image and under
    // nothing — and after `delta`, which is what the list is describing.
    if gizmo_visibility.commands {
        commands_overlay::draw(
            ui,
            response.rect,
            selection_has_transform,
            editing_a_block,
            editing_a_spline,
        );
    }

    // The perf sidebar used to live here. It moved to the Game panel:
    // the numbers describe what it costs to draw the game, and reading
    // them beside the game is the point (#592).
    *input = Some(delta);
}

/// The orientation gizmo in the viewport's top-right: six balls on the world axes, projected
/// through the camera's rotation, back ones drawn first.
fn axis_gizmo(
    ui: &mut egui::Ui,
    origin: egui::Pos2,
    available: egui::Vec2,
    rotation: glam::Quat,
    delta: &mut ViewportInputDelta,
) {
    const RADIUS: f32 = 34.0;
    const BALL: f32 = 8.0;
    const MARGIN: f32 = 14.0;
    let centre = origin + egui::vec2(available.x - RADIUS - BALL - MARGIN, RADIUS + BALL + MARGIN);
    let footprint =
        egui::Rect::from_center_size(centre, egui::Vec2::splat((RADIUS + BALL + 6.0) * 2.0));

    // A faint disc under the pointer, the way Godot announces the
    // widget is live.
    if ui.rect_contains_pointer(footprint) {
        ui.painter().circle_filled(
            centre,
            RADIUS + BALL + 4.0,
            egui::Color32::from_rgba_unmultiplied(255, 255, 255, 14),
        );
    }

    let inverse = rotation.conjugate();
    let colors = [
        egui::Color32::from_rgb(226, 84, 84),
        egui::Color32::from_rgb(122, 199, 68),
        egui::Color32::from_rgb(80, 132, 240),
    ];
    let names = ["X", "Y", "Z"];
    let axes = [glam::Vec3::X, glam::Vec3::Y, glam::Vec3::Z];

    // Project all six, then paint far-to-near so overlaps read as depth.
    let mut balls: Vec<(egui::Pos2, f32, usize, f32)> = Vec::with_capacity(6);
    for (index, axis) in axes.iter().enumerate() {
        for sign in [1.0f32, -1.0] {
            let view = inverse * (*axis * sign);
            let at = centre + egui::vec2(view.x, -view.y) * RADIUS;
            balls.push((at, view.z, index, sign));
        }
    }
    balls.sort_by(|a, b| a.1.total_cmp(&b.1));

    for (at, depth, index, sign) in balls {
        let toward_viewer = depth >= 0.0;
        let base = colors[index];
        let fill = if toward_viewer {
            base
        } else {
            base.gamma_multiply(0.45)
        };
        // Sticks join the CENTRE to the positive balls, under them.
        if sign > 0.0 {
            ui.painter()
                .line_segment([centre, at], egui::Stroke::new(1.5, fill));
        }
        let rect = egui::Rect::from_center_size(at, egui::Vec2::splat(BALL * 2.0));
        let id = ui.id().with(("axis_gizmo", index, sign as i8));
        let response = ui.interact(rect, id, egui::Sense::click());
        let radius = if response.hovered() { BALL + 1.5 } else { BALL };
        if sign > 0.0 {
            ui.painter().circle_filled(at, radius, fill);
            ui.painter().text(
                at,
                egui::Align2::CENTER_CENTER,
                names[index],
                egui::FontId::proportional(10.0),
                egui::Color32::from_rgb(20, 20, 24),
            );
        } else {
            ui.painter()
                .circle_filled(at, radius, fill.gamma_multiply(0.6));
            ui.painter()
                .circle_stroke(at, radius, egui::Stroke::new(1.0, fill));
        }
        if response.clicked() {
            delta.snap_orientation = Some(snap_view(axes[index], sign));
        }
        response.on_hover_text(format!(
            "Look from {}{}",
            if sign > 0.0 { "+" } else { "-" },
            names[index]
        ));
    }
}

/// The orientation that looks FROM `axis * sign` toward the focus point. Up stays world +Y except
/// on the Y axis itself, where the horizon is gone and -Z stands in — the same convention Godot's
/// top and bottom views use, so muscle memory transfers.
fn snap_view(axis: glam::Vec3, sign: f32) -> glam::Quat {
    let back = axis * sign;
    let up = if axis.y.abs() > 0.5 {
        glam::Vec3::NEG_Z
    } else {
        glam::Vec3::Y
    };
    let right = up.cross(back).normalize();
    let true_up = back.cross(right);
    glam::Quat::from_mat3(&glam::Mat3::from_cols(right, true_up, back))
}

/// Width of the perf sidebar overlay anchored to the right edge of the viewport. 260 px fits the
/// widest "n/a (TIMESTAMP_QUERY unavailable)" GPU-frame-time row without wrapping while leaving
/// room to read the actual viewport.

/// Renders one toolbar button. Highlights when `active`. Returns
/// `true` the frame the button is clicked.
/// One toolbar button. `offered` false greys it out and swallows the click: a control that is
/// visibly there and does nothing reads as a broken gizmo (#1469).
fn mode_button(ui: &mut egui::Ui, icon: &str, tooltip: &str, active: bool, offered: bool) -> bool {
    let visuals = ui.style().visuals.clone();
    let fill = if active {
        visuals.selection.bg_fill
    } else {
        visuals.widgets.inactive.bg_fill
    };
    let stroke = if active {
        visuals.selection.stroke
    } else {
        visuals.widgets.inactive.bg_stroke
    };
    let button = egui::Button::new(egui::RichText::new(icon).size(18.0))
        .min_size(egui::vec2(TOOLBAR_BUTTON_SIZE, TOOLBAR_BUTTON_SIZE))
        .fill(fill)
        .stroke(stroke);
    let tooltip = match offered {
        true => tooltip.to_owned(),
        false => format!("{tooltip} — not for this selection"),
    };
    ui.add_enabled(offered, button)
        .on_hover_text(tooltip)
        .clicked()
}

/// The physics overlay's per-category switches.
fn draw_physics_debug_menu(ui: &mut egui::Ui, switches: &mut crate::gizmos::PhysicsSwitches) {
    let categories = &mut switches.solver;
    ui.checkbox(&mut categories.contacts, "Contacts")
        .on_hover_text("Where bodies are actually touching. Start here.");
    ui.checkbox(&mut categories.body_axes, "Centre of mass and axes")
        .on_hover_text(
            "Each body's axes, drawn at its centre of mass — not at its origin. \
             A compound body's centre of mass is rarely where you assume.",
        );
    ui.checkbox(&mut categories.joints, "Joint anchors")
        .on_hover_text(
            "A joint anchored to the wrong point looks exactly like one that is broken.",
        );
    ui.checkbox(&mut categories.collider_aabbs, "Broad-phase bounds")
        .on_hover_text("For when nothing collides at all and the question is whether the broad phase can see it.");

    ui.separator();
    ui.checkbox(&mut categories.collider_shapes, "Solver collider shapes")
        .on_hover_text(
            "The shapes the SOLVER holds, not the ones the components describe. The green \
             collider gizmo already draws the latter — switch this on to compare them, because \
             where they disagree is the bug. The expensive category.",
        );

    ui.separator();
    ui.checkbox(&mut switches.ground, "Planet ground colliders")
        .on_hover_text(
            "The blocks of ground the solver holds around moving bodies, in Play: green \
             triangles are built, yellow boxes are being generated, grey boxes are empty. \
             Triangles stay on the GPU, so this one is cheap.",
        );

    ui.separator();
    if ui.button("Turn everything off").clicked() {
        *switches = Default::default();
    }
}

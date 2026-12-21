//! Editable widget dispatcher: the giant match over `ReflectValue`.

use kooch_ecs::reflect::{FieldChoice, ReflectValue};

use super::asset::{AssetCatalogEntry, asset_filter_for};
use super::asset_picker::draw_asset_picker;
use super::choices::{draw_bitmask, draw_choice_dropdown};
use super::entity_picker::draw_entity_picker;
use crate::state::EntityDisplayInfo;

/// Everything a widget needs about the field it is drawing, other than the value itself.
pub(in crate::panels::inspector) struct FieldContext<'a> {
    /// Field name. Also the colour-field and asset-path heuristic's input.
    pub name: &'a str,
    /// Renders an integer field as a dropdown when non-empty.
    pub choices: &'static [FieldChoice],
    /// Renders an integer field as named checkboxes when non-empty. A
    /// field is one of a set or a combination of them, never both, so
    /// `choices` wins if somehow given both.
    pub bits: &'static [FieldChoice],
    /// The field is a mask over the project's layer names (#1218), which `layer_labels` holds.
    pub layers: bool,
    /// The field is ONE of the project's layers (#1302): a dropdown of names, not a number.
    pub layer: bool,
    /// The project's layer names, gathered once a frame.
    pub layer_labels: &'a [String],
    /// Per-frame snapshot of `AssetDatabase`, filtered by the `AssetRef`
    /// widget when it populates its dropdown.
    pub assets: &'a [AssetCatalogEntry],
    /// The entities the reference picker offers.
    pub entities: &'a [EntityDisplayInfo],
    /// `FieldMeta::requires`: a component the reference's target must
    /// carry, or `""` for no constraint.
    pub requires: &'a str,
    /// Bounds and granularity for a numeric field. `Some` draws a SLIDER over the interval instead
    /// of an unbounded drag — see [`kooch_ecs::reflect::FieldMeta::range`] for why the bound
    /// matters more than the widget.
    pub range: Option<&'static kooch_ecs::reflect::FieldRange>,
    /// For a list of structs, the element's fields, so each nested value draws with its own range
    /// and doc (#1209). `&[]` otherwise.
    pub fields: &'static [kooch_ecs::reflect::FieldMeta],
}

/// Draws an editable widget for a single reflected value.
/// Returns `Some(new_value)` if the user modified it.
pub(in crate::panels::inspector) fn draw_value_widget(
    ui: &mut egui::Ui,
    value: &ReflectValue,
    field: &FieldContext<'_>,
) -> Option<ReflectValue> {
    let FieldContext {
        name: field_name,
        choices,
        bits,
        layers,
        layer,
        layer_labels,
        assets: asset_catalog,
        range,
        ..
    } = *field;
    if !choices.is_empty() {
        // Returns `None` while the popup is merely open, so the dropdown
        // cannot fall through to the numeric widget behind it.
        return draw_choice_dropdown(ui, value, choices, field_name);
    }
    if layers && !layer_labels.is_empty() {
        return super::choices::draw_layer_mask(ui, value, layer_labels, field_name);
    }
    if layer && !layer_labels.is_empty() {
        return super::choices::draw_layer_pick(ui, value, layer_labels, field_name);
    }
    if !bits.is_empty() {
        return draw_bitmask(ui, value, bits, field_name);
    }
    // A declared interval wins over the free drag for every numeric
    // kind: the bound is what stops a settings file holding a value the
    // engine cannot honour.
    //
    // 🔴 Drawn is not changed. Falling through on "no change" drew the slider AND the free drag for
    // the same field, every frame nobody touched it — two widgets and two numbers in one cell.
    if let Some(range) = range
        && let Some(drawn) = draw_ranged(ui, value, range)
    {
        return drawn;
    }
    match value {
        ReflectValue::F32(v) => {
            let mut val = *v;
            let resp = ui.add(crate::numeric::drag(&mut val).speed(0.1));
            resp.changed().then_some(ReflectValue::F32(val))
        }
        ReflectValue::F64(v) => {
            let mut val = *v as f32;
            let resp = ui.add(crate::numeric::drag(&mut val).speed(0.1));
            resp.changed().then_some(ReflectValue::F64(val as f64))
        }
        ReflectValue::U8(v) => {
            let mut val = *v as i64;
            let resp = ui.add(crate::numeric::drag(&mut val).range(0..=u8::MAX as i64));
            resp.changed().then_some(ReflectValue::U8(val as u8))
        }
        ReflectValue::U16(v) => {
            let mut val = *v as i64;
            let resp = ui.add(crate::numeric::drag(&mut val).range(0..=u16::MAX as i64));
            resp.changed().then_some(ReflectValue::U16(val as u16))
        }
        ReflectValue::U32(v) => {
            let mut val = *v as i64;
            let resp = ui.add(crate::numeric::drag(&mut val).range(0..=u32::MAX as i64));
            resp.changed().then_some(ReflectValue::U32(val as u32))
        }
        ReflectValue::U64(v) => {
            let mut val = *v as i64;
            let resp = ui.add(crate::numeric::drag(&mut val));
            resp.changed()
                .then_some(ReflectValue::U64(val.max(0) as u64))
        }
        ReflectValue::I8(v) => {
            let mut val = *v as i64;
            let resp =
                ui.add(crate::numeric::drag(&mut val).range(i8::MIN as i64..=i8::MAX as i64));
            resp.changed().then_some(ReflectValue::I8(val as i8))
        }
        ReflectValue::I16(v) => {
            let mut val = *v as i64;
            let resp =
                ui.add(crate::numeric::drag(&mut val).range(i16::MIN as i64..=i16::MAX as i64));
            resp.changed().then_some(ReflectValue::I16(val as i16))
        }
        ReflectValue::I32(v) => {
            let mut val = *v;
            let resp = ui.add(crate::numeric::drag(&mut val));
            resp.changed().then_some(ReflectValue::I32(val))
        }
        ReflectValue::I64(v) => {
            let mut val = *v;
            let resp = ui.add(crate::numeric::drag(&mut val));
            resp.changed().then_some(ReflectValue::I64(val))
        }
        ReflectValue::Bool(v) => {
            let mut val = *v;
            // 🔴 An unticked box has to read as a box. On the editor's dark panel the default frame
            // is the same value as the background, so "off" and "this field has nothing in it" were
            // the same pixels — and a toggle you cannot see the state of is not a toggle.
            let visuals = ui.visuals_mut();
            let frame = egui::Stroke::new(1.0, egui::Color32::from_gray(120));
            visuals.widgets.inactive.bg_stroke = frame;
            visuals.widgets.hovered.bg_stroke =
                egui::Stroke::new(1.0, egui::Color32::from_gray(160));
            visuals.widgets.inactive.bg_fill = egui::Color32::from_gray(38);
            let resp = ui.checkbox(&mut val, "");
            resp.changed().then_some(ReflectValue::Bool(val))
        }
        ReflectValue::String(v) => {
            let mut val = v.clone();
            let mut changed = false;
            if let Some((label, exts)) = asset_filter_for(field_name) {
                // Asset path field: file picker is the ONLY way to set the value (no manual editing
                // — too error-prone). The path itself is shown as a truncating label with the full
                // path on hover.
                ui.horizontal(|ui| {
                    if ui
                        .button("\u{1f4c1}")
                        .on_hover_text(format!("Pick {label} file"))
                        .clicked()
                    {
                        let mut dialog = rfd::FileDialog::new().set_title(format!("Pick {label}"));
                        if !exts.is_empty() {
                            // Include the extension list in the filter label so the native dialog's
                            // "file type" dropdown is self-documenting — the GTK/KDE dropdown only
                            // shows the label, not the underlying ext list.
                            let exts_display = exts
                                .iter()
                                .map(|e| format!("*.{e}"))
                                .collect::<Vec<_>>()
                                .join(", ");
                            let label_with_exts = format!("{label} ({exts_display})");
                            dialog = dialog.add_filter(label_with_exts, exts);
                        }
                        if !val.is_empty()
                            && let Some(parent) = std::path::Path::new(&val).parent()
                            && parent.exists()
                        {
                            dialog = dialog.set_directory(parent);
                        }
                        if let Some(picked) = dialog.pick_file() {
                            val = picked.to_string_lossy().into_owned();
                            changed = true;
                        }
                    }
                    if !val.is_empty()
                        && ui
                            .small_button("\u{2715}")
                            .on_hover_text("Clear path")
                            .clicked()
                    {
                        val.clear();
                        changed = true;
                    }
                    if val.is_empty() {
                        ui.weak("(empty)");
                    } else {
                        ui.add(egui::Label::new(&val).truncate())
                            .on_hover_text(&val);
                    }
                });
            } else {
                changed |= ui.text_edit_singleline(&mut val).changed();
            }
            changed.then_some(ReflectValue::String(val))
        }
        ReflectValue::Vec2(v) => {
            let mut x = v.x;
            let mut y = v.y;
            let mut changed = false;
            ui.horizontal(|ui| {
                ui.label("x");
                changed |= ui.add(crate::numeric::drag(&mut x).speed(0.1)).changed();
                ui.label("y");
                changed |= ui.add(crate::numeric::drag(&mut y).speed(0.1)).changed();
            });
            changed.then_some(ReflectValue::Vec2(glam::Vec2::new(x, y)))
        }
        ReflectValue::Vec3(v) => {
            if field_name.contains("color") {
                let mut rgb = [v.x, v.y, v.z];
                let resp = ui.color_edit_button_rgb(&mut rgb);
                resp.changed()
                    .then_some(ReflectValue::Vec3(glam::Vec3::new(rgb[0], rgb[1], rgb[2])))
            } else {
                let mut x = v.x;
                let mut y = v.y;
                let mut z = v.z;
                let mut changed = false;
                ui.horizontal(|ui| {
                    ui.label("x");
                    changed |= ui.add(crate::numeric::drag(&mut x).speed(0.1)).changed();
                    ui.label("y");
                    changed |= ui.add(crate::numeric::drag(&mut y).speed(0.1)).changed();
                    ui.label("z");
                    changed |= ui.add(crate::numeric::drag(&mut z).speed(0.1)).changed();
                });
                changed.then_some(ReflectValue::Vec3(glam::Vec3::new(x, y, z)))
            }
        }
        // f64 end to end: an f32 drag would round a planet-radius position to half a metre (#1972).
        ReflectValue::DVec3(v) => {
            let (mut x, mut y, mut z) = (v.x, v.y, v.z);
            let mut changed = false;
            ui.horizontal(|ui| {
                ui.label("x");
                changed |= ui.add(crate::numeric::drag(&mut x).speed(0.1)).changed();
                ui.label("y");
                changed |= ui.add(crate::numeric::drag(&mut y).speed(0.1)).changed();
                ui.label("z");
                changed |= ui.add(crate::numeric::drag(&mut z).speed(0.1)).changed();
            });
            changed.then_some(ReflectValue::DVec3(glam::DVec3::new(x, y, z)))
        }
        ReflectValue::Vec4(v) => {
            let is_color = field_name.contains("color");
            if is_color {
                let mut rgba = [v.x, v.y, v.z, v.w];
                let resp = ui.color_edit_button_rgba_unmultiplied(&mut rgba);
                resp.changed().then_some(ReflectValue::Vec4(glam::Vec4::new(
                    rgba[0], rgba[1], rgba[2], rgba[3],
                )))
            } else {
                let mut vals = [v.x, v.y, v.z, v.w];
                let labels = ["x", "y", "z", "w"];
                let mut changed = false;
                ui.horizontal(|ui| {
                    for (i, label) in labels.iter().enumerate() {
                        ui.label(*label);
                        changed |= ui
                            .add(crate::numeric::drag(&mut vals[i]).speed(0.1))
                            .changed();
                    }
                });
                changed.then_some(ReflectValue::Vec4(glam::Vec4::new(
                    vals[0], vals[1], vals[2], vals[3],
                )))
            }
        }
        ReflectValue::Quat(v) => {
            // Display as Euler angles (degrees) for intuitive editing.
            let e = crate::panels::inspector::rotation::euler_of(*v);
            let mut dx = e.x.to_degrees() + 0.0; // eliminate -0.0
            let mut dy = e.y.to_degrees() + 0.0;
            let mut dz = e.z.to_degrees() + 0.0;
            let mut changed = false;
            ui.horizontal(|ui| {
                ui.label("x");
                changed |= ui
                    .add(crate::numeric::drag(&mut dx).speed(0.5).suffix("\u{00b0}"))
                    .changed();
                ui.label("y");
                changed |= ui
                    .add(crate::numeric::drag(&mut dy).speed(0.5).suffix("\u{00b0}"))
                    .changed();
                ui.label("z");
                changed |= ui
                    .add(crate::numeric::drag(&mut dz).speed(0.5).suffix("\u{00b0}"))
                    .changed();
            });
            changed.then_some(ReflectValue::Quat(
                crate::panels::inspector::rotation::quat_of(glam::Vec3::new(
                    dx.to_radians(),
                    dy.to_radians(),
                    dz.to_radians(),
                )),
            ))
        }
        ReflectValue::AssetRef { guid, asset_type } => {
            draw_asset_picker(ui, *guid, asset_type, asset_catalog)
        }
        ReflectValue::EntityRef(reference) => {
            draw_entity_picker(ui, *reference, field.entities, field.requires, field_name)
        }
        ReflectValue::List { items, element } => super::list::draw_list(ui, items, element, field),
        ReflectValue::Struct(members) => super::nested::draw_struct(ui, members, field),
        ReflectValue::Mat4(m) => {
            let (scale, rotation, translation) = m.to_scale_rotation_translation();
            let glam::Vec3 {
                x: ex,
                y: ey,
                z: ez,
            } = crate::panels::inspector::rotation::euler_of(rotation);
            // Reuse GlobalTransform's shear detector so the inspector
            // flags the same configurations the engine considers risky
            // for TRS round-trip. See #214 for the full discussion.
            let gt = kooch_ecs::hierarchy::GlobalTransform { matrix: *m };
            let shear = gt.has_shear(1e-4);
            ui.vertical(|ui| {
                ui.label(format!(
                    "translation ({:.3}, {:.3}, {:.3})",
                    translation.x, translation.y, translation.z
                ));
                ui.label(format!(
                    "rotation    ({:.2}\u{00b0}, {:.2}\u{00b0}, {:.2}\u{00b0})",
                    ex.to_degrees(),
                    ey.to_degrees(),
                    ez.to_degrees()
                ));
                ui.horizontal(|ui| {
                    ui.label(format!(
                        "lossy_scale ({:.3}, {:.3}, {:.3})",
                        scale.x, scale.y, scale.z
                    ));
                    if shear {
                        ui.colored_label(egui::Color32::from_rgb(240, 180, 40), "\u{26a0}")
                            .on_hover_text(
                                "Shear detected in this matrix. Non-uniform \
                             parent scale composed with a rotated child \
                             produces shear that `Transform { scale }` \
                             cannot represent. The values above are a \
                             best-fit decomposition and will NOT round-trip \
                             through TRS. See issue #214.",
                            );
                    }
                });
            });
            None
        }
    }
}

/// A slider over a declared interval, for whichever numeric kind the field holds. `None` for a kind
/// with no slider — the outer `Some` is "this drew the field", the inner one is "it changed".
fn draw_ranged(
    ui: &mut egui::Ui,
    value: &ReflectValue,
    range: &kooch_ecs::reflect::FieldRange,
) -> Option<Option<ReflectValue>> {
    let (min, max) = (range.min, range.max);
    // The Inspector's value column is narrow, and a slider given no room collapses into a stub
    // beside its number. Leave the value its width and give the track the rest.
    ui.spacing_mut().slider_width = (ui.available_width() - 72.0).clamp(48.0, 160.0);
    // 🔴 egui paints the rail with `widgets.inactive.bg_fill`, which on this panel is the panel:
    // the handle was floating in a gap, and a handle with no track to slide along does not read as
    // a slider at all. The trailing fill is the other half — where the value sits is readable
    // without hunting for a small rectangle.
    let visuals = ui.visuals_mut();
    visuals.widgets.inactive.bg_fill = egui::Color32::from_gray(64);
    visuals.widgets.hovered.bg_fill = egui::Color32::from_gray(78);
    visuals.widgets.active.bg_fill = egui::Color32::from_gray(92);
    visuals.slider_trailing_fill = true;
    match value {
        ReflectValue::F32(v) => {
            let mut val = *v as f64;
            let mut slider = crate::numeric::slider(&mut val, min..=max);
            if range.step > 0.0 {
                slider = slider.step_by(range.step);
            }
            // Compared in f32: snapping 0.2f32 to a 0.01 step in f64 reads as a change on every
            // draw, and selecting an entity dirtied its scene. And only when touched: egui snaps an
            // off-step value (0.51 on a 0.05 step) just by drawing it.
            let moved = touched(&ui.add(slider));
            let changed = moved && val as f32 != *v;
            Some(changed.then(|| ReflectValue::F32(val as f32)))
        }
        ReflectValue::U32(v) => {
            let mut val = *v as f64;
            let mut slider = crate::numeric::slider(&mut val, min..=max);
            if range.step > 0.0 {
                slider = slider.step_by(range.step);
            }
            let moved = touched(&ui.add(slider));
            let snapped = val.round().max(0.0) as u32;
            let changed = moved && snapped != *v;
            Some(changed.then_some(ReflectValue::U32(snapped)))
        }
        _ => None,
    }
}

/// A change the author made: egui also reports one when drawing snaps the value to the step.
fn touched(response: &egui::Response) -> bool {
    response.changed()
        && (response.dragged()
            || response.drag_stopped()
            || response.clicked()
            || response.has_focus()
            || response.lost_focus())
}

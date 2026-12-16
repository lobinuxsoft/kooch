//! The debug view picker in the Edit View (#2165): the same mode the Game View's overlay sets.

use kooch_render::meshlet::{MeshletDebugCaps, MeshletDebugMode};

const MARGIN: f32 = 8.0;

/// Draws the picker in the viewport's bottom-right corner; lit while a view other than Off is on,
/// so a debug colour is never mistaken for the scene's.
pub(crate) fn draw(
    ui: &mut egui::Ui,
    viewport: egui::Rect,
    mode: &mut MeshletDebugMode,
    caps: MeshletDebugCaps,
) {
    let anchor = viewport.shrink(MARGIN);
    let mut corner = ui.new_child(
        egui::UiBuilder::new()
            .max_rect(anchor)
            .layout(egui::Layout::bottom_up(egui::Align::Max)),
    );
    let fill = if *mode == MeshletDebugMode::Off {
        egui::Color32::from_rgba_unmultiplied(20, 20, 24, 200)
    } else {
        egui::Color32::from_rgba_unmultiplied(120, 60, 10, 220)
    };
    egui::Frame::new()
        .fill(fill)
        .corner_radius(egui::CornerRadius::same(6))
        .inner_margin(egui::Margin::same(4))
        .show(&mut corner, |ui| {
            egui::ComboBox::from_id_salt("view_debug_mode_combo")
                .selected_text(format!("Debug: {}", mode.label()))
                .show_ui(ui, |ui| {
                    for offered in MeshletDebugMode::all_available_with_caps(&caps) {
                        let text = match crate::shortcuts::debug_key(offered) {
                            Some(key) => format!("{}  ({key})", offered.label()),
                            None => offered.label().to_owned(),
                        };
                        ui.selectable_value(mode, offered, text);
                    }
                })
                .response
                .on_hover_text(
                    "What the viewports draw. F1 Off, F2–F10 the common views, F12 the next one \
                     — over either viewport, never while typing in a field.",
                );
        });
}

//! The debug controls section: view modes, LOD, lights and the switches behind them.

use super::*;

pub(super) fn debug_controls(
    ui: &mut egui::Ui,
    meshlet_debug_mode: &mut MeshletDebugMode,
    meshlet_debug_caps: MeshletDebugCaps,
    meshlet_lod_settings: &mut MeshletLodSettings,
    lights_hot: &mut LightsHot,
    cluster_settings: &mut ClusterSettings,
    specular_floor: &mut SpecularFloor,
    cluster_occupancy: Option<(u32, f32)>,
    viewport: egui::Vec2,
    single_light_note: Option<&str>,
) {
    ui.horizontal(|ui| {
        ui.label("Debug:");
        egui::ComboBox::from_id_salt("perf_debug_mode_combo")
            .selected_text(meshlet_debug_mode.label())
            .show_ui(ui, |ui| {
                for mode in MeshletDebugMode::all_available_with_caps(&meshlet_debug_caps) {
                    ui.selectable_value(meshlet_debug_mode, mode, mode.label());
                }
            })
            .response
            .on_hover_text("Meshlet pipeline visualization mode. Off = production shading.");
    });
    // What the isolated light actually casts (#743). A point light with no shadow renders exactly
    // like one whose shadow broke, and the view has nothing to draw that would tell them apart — so
    // the limitation is written down instead of left to be inferred.
    if *meshlet_debug_mode == MeshletDebugMode::SingleLight {
        match single_light_note {
            Some(note) => {
                ui.label(egui::RichText::new(note).small().weak())
                    .on_hover_text(
                        "Only directional lights have a shadow map today. Contact shadows are \
                         per light and off by default on point and spot.",
                    );
            }
            None => {
                ui.label(
                    egui::RichText::new("Select a light in the World panel")
                        .small()
                        .weak(),
                );
            }
        }
    }
    // 🔴 The same problem the note above solves, for the two views that shipped painting the whole
    // screen one colour: a code the reader has to remember is a code the reader does not have.
    // Orange means "pick a lamp", and saying so is one line.
    let lamp_view = matches!(
        *meshlet_debug_mode,
        MeshletDebugMode::LocalPageFaces | MeshletDebugMode::LocalPageDepth
    );
    if lamp_view {
        match single_light_note {
            Some(note) => {
                ui.label(egui::RichText::new(note).small().weak());
                let legend = if *meshlet_debug_mode == MeshletDebugMode::LocalPageFaces {
                    "6 hues = cube face · brightness = chain level · white = no page"
                } else {
                    "red = occluded · green = lit · blue = no page"
                };
                ui.label(egui::RichText::new(legend).small().weak())
                    .on_hover_text(
                        "One lamp at a time, because a hundred averaged together is the                          signal this view exists to show. Faces answers which page was                          READ; occlusion answers what that page CONTAINED — a wrong                          shadow is one or the other and no single view separates them.                          Black is outside the lamp's range; magenta is the paged shadow                          path switched off.",
                    );
            }
            None => {
                ui.label(
                    egui::RichText::new(
                        "Orange everywhere = select a point or spot light in the World panel",
                    )
                    .small()
                    .weak(),
                );
            }
        }
    }
    if *meshlet_debug_mode == MeshletDebugMode::Surfels {
        ui.label(
            egui::RichText::new(
                "disc = a surfel's light · dark = between surfels · magenta = uncovered · top bar = ledger",
            )
            .small()
            .weak(),
        )
        .on_hover_text(
            "Each GI surfel as a disc of the light it holds, half its spawn gap wide, so every \
             surfel should look the same size near or far. Magenta is surface no surfel covers yet; it should fill within a few frames. The top bar is \
             the pool's fill: green while alive + free equals the capacity, red when a slot was \
             lost or handed out twice. Orange past the fill means a tile's list overflowed.",
        );
    }
    if *meshlet_debug_mode == MeshletDebugMode::GiIrradiance {
        ui.label(
            egui::RichText::new("the ambient's diffuse light · magenta = falls back to the sky")
                .small()
                .weak(),
        )
        .on_hover_text(
            "What the GI surfels hand the shading as the ambient on a white surface, through \
             the exposure. A wall next to a red object should turn red. Magenta is surface no \
             surfel with rays yet covers, where the flat sky still lights it. Shown \
             before the screen filter, so it is grainier than what the shading gets. Needs \
             gi_enabled for the shading to use it; the view shows it either way.",
        );
    }
    if *meshlet_debug_mode == MeshletDebugMode::GiIndirect {
        ui.label(
            egui::RichText::new("the indirect diffuse the frame gets · grey, white surface")
                .small()
                .weak(),
        )
        .on_hover_text(
            "The ambient's diffuse half exactly as the shading uses it: the light of whichever \
             gi_method is on where it has any, the flat sky where it has none, exposed like the frame. \
             No albedo and no direct light, so only the GI is judged.",
        );
    }
    if *meshlet_debug_mode == MeshletDebugMode::GiSurfelAge {
        ui.label(
            egui::RichText::new("red = newborn surfel · green = settled · magenta = uncovered")
                .small()
                .weak(),
        )
        .on_hover_text(
            "Each surface by how far the GI surfels covering it are through their 64-frame \
             fade-in. Where the light darkens and brightens under a still sun, red here means the \
             change comes from surfels being born.",
        );
    }
    if *meshlet_debug_mode == MeshletDebugMode::GiCascades {
        ui.label(
            egui::RichText::new(
                "green = near light (c0) · blue = far light and sky (c1) · magenta = no c1 probe \
                 in reach · white dot = c1 probe",
            )
            .small()
            .weak(),
        )
        .on_hover_text(
            "Each surfel as a disc by which cascade its light comes from. A magenta surfel takes \
             the open sky for its far light, so indoors or in a cave it leaks. Needs gi_cascades \
             in the active render settings; flat grey while it is off, or past the surfels' reach.",
        );
    }
    if *meshlet_debug_mode == MeshletDebugMode::GiProbes {
        ui.label(
            egui::RichText::new(
                "hue = level · shade = probe · magenta = no probe · top bars = how full each \
                 cascade is",
            )
            .small()
            .weak(),
        )
        .on_hover_text(
            "The split cascades' probes, which light the frame when gi_method picks them. A cell \
             keeps its shade while it keeps its probe, also on a planet that turns or moves. A bar turns \
             orange when its cascade runs out of probes and red when one is lost.",
        );
    }
    if *meshlet_debug_mode == MeshletDebugMode::GiProbeCells {
        ui.label(
            egui::RichText::new(
                "hue = level · thin edges = finest cells · thicker, whiter = coarser ones · \
                 magenta = no probe",
            )
            .small()
            .weak(),
        )
        .on_hover_text(
            "The split cascades' cells where they cut the surfaces, nested 2×2×2 like an octree. \
             They double in size with every level away from the camera, and exist only where \
             something is visible. On a planet they turn with it.",
        );
    }
    if *meshlet_debug_mode == MeshletDebugMode::GiProbeLight {
        ui.label(
            egui::RichText::new("what the split cascades give a white surface · magenta = no light yet")
                .small()
                .weak(),
        )
        .on_hover_text(
            "The sun off what the probes' rays hit, and the sky, merged and through the exposure, \
             whichever gi_method lights the frame. Lamps, glowing materials and second bounces are not in it yet, so a \
             closed room reads black. Look for light where there should be none.",
        );
    }
    if *meshlet_debug_mode == MeshletDebugMode::GiProbeAge {
        ui.label(
            egui::RichText::new("red = newborn probe · green = 32 frames old · magenta = none")
                .small()
                .weak(),
        )
        .on_hover_text(
            "Red under a still camera, or across a whole planet that turns, means probes are \
             being lost and their light would start over.",
        );
    }
    if *meshlet_debug_mode == MeshletDebugMode::AmbientOcclusion {
        ui.label(
            egui::RichText::new("short-range occlusion · white open, black hidden")
                .small()
                .weak(),
        )
        .on_hover_text(
            "What the screen-space occlusion takes from the indirect light: creases, the foot of \
             a slope, a body's contact with the ground. Never the sun, which the shadows already \
             occlude. Needs ao_enabled; white everywhere while it is off.",
        );
    }
    if *meshlet_debug_mode == MeshletDebugMode::GiRays {
        ui.label(
            egui::RichText::new(
                "blue = TLAS · orange = sunlit terrain · dark red = terrain in shadow · \
                 magenta = terrain at the start · grey = sky · cyan/yellow = field below/above \
                 the drawn surface",
            )
            .small()
            .weak(),
        )
        .on_hover_text(
            "Eight fixed rays from each pixel, mixed by where they end. Blue needs the Hardware \
             ray provider on a GPU with ray queries. Ground that should be in the TLAS and reads \
             grey is missing from it. Magenta is a ray hitting the ground it left, within two \
             field texels: open ground under a clear sky should read mostly grey and orange. Cyan or \
             yellow paints the pixel itself: the terrain field there is more than two texels \
             from the drawn surface. Expected on meshes above the ground, a bug on the ground.",
        );
    }
    // The scale is a control, not a caption. A heatmap's top of scale is the one number that
    // decides whether the picture says anything: at 16 a hundred-light stress scene is flat red and
    // at 40 the same frame separates into froxels.
    if *meshlet_debug_mode == MeshletDebugMode::LightsPerPixel {
        // 🔴 The measurement, rather than a colour to squint at.
        match cluster_occupancy {
            Some((peak, mean)) => {
                ui.label(
                    egui::RichText::new(format!("busiest froxel {peak} lights · mean {mean:.1}"))
                        .small(),
                )
                .on_hover_text(
                    "Counted on the GPU over every cell of the grid, a frame or two ago. \
                     The mean is over cells that hold at least one light, not over the \
                     empty half of the grid. Set the scale below to the peak and the \
                     picture uses its whole range.",
                );
            }
            None => {
                ui.label(
                    egui::RichText::new("froxel counts: not clustering this frame")
                        .small()
                        .weak(),
                )
                .on_hover_text(
                    "No camera matrices, clustering switched off, or the first readback \
                     has not landed yet (1-2 frames).",
                );
            }
        }
        ui.horizontal(|ui| {
            ui.label(egui::RichText::new("red at ≥").small());
            ui.add(
                egui::DragValue::new(&mut lights_hot.0)
                    .speed(1.0)
                    .range(1..=256)
                    .suffix(" lights"),
            )
            .on_hover_text(
                "Top of the colour scale. Raise it until the picture stops being flat: \
                 that value is roughly how many lights the busiest froxel carries.",
            );
        });
        ui.label(
            egui::RichText::new(format!(
                "black 0 · blue few · green {} · red {}+",
                lights_hot.0 / 2,
                lights_hot.0
            ))
            .small()
            .weak(),
        )
        .on_hover_text(
            "Lights evaluated per pixel, directional included. A froxel's own count, read \
             where the shading loop pays it. Whole screen at full red with the scale raised \
             means the frame is shading without the cluster grid — every light for every pixel.",
        );
    }
    // The grid's reach, beside the view that shows what it costs (#820).
    if *meshlet_debug_mode == MeshletDebugMode::LightsPerPixel {
        // 🔴 Both ends, because the window is what matters and the near one is the stronger lever:
        // 24 slices spread over [5, 200] put a 5.1 m froxel at 30 m, and over [20, 60] put a 1.4 m
        // one there.
        ui.horizontal(|ui| {
            ui.label(egui::RichText::new("grid from").small());
            ui.add(
                egui::DragValue::new(&mut cluster_settings.first_slice)
                    .speed(0.5)
                    .range(0.1..=(cluster_settings.far - 1.0).max(1.0))
                    .suffix(" m"),
            )
            .on_hover_text(
                "Where the first slice starts. Everything NEARER piles into slice 0 \
                 together, so raise it to the distance of your closest lit surface and \
                 no further.",
            );
        });
        ui.horizontal(|ui| {
            ui.label(egui::RichText::new("grid reaches").small());
            ui.add(
                egui::DragValue::new(&mut cluster_settings.far)
                    .speed(1.0)
                    .range((cluster_settings.first_slice + 1.0)..=1000.0)
                    .suffix(" m"),
            )
            .on_hover_text(
                "How far the froxel grid reaches. The same slices cover it however far \
                 it is, so a nearer far plane makes every one of them thinner. A light \
                 beyond it lands in the last slice with everything behind it — nothing \
                 renders wrong, but that slice over-lists.",
            );
        });
        // What the number means, which the number itself does not say.
        let grid = ClusterGrid::new(cluster_settings, glam::Vec2::new(viewport.x, viewport.y));
        let far = cluster_settings.far;
        ui.label(
            egui::RichText::new(format!(
                "{}×{}×{} cells (this Game view) · froxel {} / {} / {} deep at 10 / 25 / {:.0} m",
                grid.dimensions.x,
                grid.dimensions.y,
                grid.dimensions.z,
                depth_label(grid.slice_depth(10.0)),
                depth_label(grid.slice_depth(25.0)),
                depth_label(grid.slice_depth(far * 0.9)),
                far * 0.9,
            ))
            .small()
            .weak(),
        )
        .on_hover_text(
            "Compare those depths against the range of your lights: a froxel deeper than \
             the light it holds makes a pixel pay for lights that never reach it. \
             🔴 Anything FURTHER than the grid reaches lands in the last slice together, \
             so a far plane nearer than your geometry over-lists instead of helping — set \
             it by the distance from the camera to the furthest lit surface, not by the \
             size of the scene. The cell count is this Game view's; the View panel has a \
             different aspect and therefore a different grid.",
        );
    }
    // a light contributing a fraction of the frame's exposure spends all of it on a highlight
    // nobody can see. Zero is off, and off is what every frame did before this existed.
    ui.horizontal(|ui| {
        ui.label(egui::RichText::new("diffuse-only under").small());
        ui.add(
            egui::DragValue::new(&mut specular_floor.0)
                .speed(0.5)
                .range(0.0..=10_000.0)
                .suffix(" lx"),
        )
        .on_hover_text(
            "Irradiance below which a light skips its specular layer — GGX, Smith, \
             Fresnel, multiscatter and the representative point. 0 keeps every light on \
             the full model. Raise it while watching the picture: the frame time falls \
             immediately, and the value to keep is the last one before highlights start \
             disappearing where anybody looks.",
        );
    });
    // 🔴 A READOUT now, for the same reason as the shadow-page section below.
    ui.horizontal(|ui| {
        ui.label(egui::RichText::new("LOD ≤").small());
        ui.label(
            egui::RichText::new(format!(
                "{:.2} px",
                meshlet_lod_settings.target_error_pixels
            ))
            .small()
            .strong(),
        );
        ui.label(egui::RichText::new("· render settings").small().weak())
            .on_hover_text(
                "Pixel-error threshold for the continuous-LOD selector, from the \
                 project's render settings (`meshlet_lod_error`, group Geometry). \
                 Lower keeps more meshlets at any given distance; raising it walks \
                 every object down its chain at once. Edited there rather than here \
                 so a game gets the value the project chose — as a panel knob it \
                 reached the editor and nothing else.",
            );
    });
}

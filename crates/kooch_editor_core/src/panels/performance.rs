//! Performance + debug-controls sidebar (#463).

use kooch_lighting::{ClusterGrid, ClusterSettings, LightsHot, SpecularFloor};
use kooch_render::meshlet::{
    MeshletDebugCaps, MeshletDebugMode, MeshletLodSettings, MeshletRenderStats,
};

use crate::perf::EditorPerfStats;

#[allow(clippy::too_many_arguments)]
pub(crate) fn draw_performance_content(
    ui: &mut egui::Ui,
    perf_stats: EditorPerfStats,
    meshlet_stats: MeshletRenderStats,
    meshlet_debug_mode: &mut MeshletDebugMode,
    meshlet_debug_caps: MeshletDebugCaps,
    meshlet_lod_settings: &mut MeshletLodSettings,
    lights_hot: &mut LightsHot,
    cluster_settings: &mut ClusterSettings,
    specular_floor: &mut SpecularFloor,
    viewport: egui::Vec2,
    hud_visibility: &mut crate::perf::HudVisibility,
    single_light_note: Option<&str>,
    surface: PerfSurface,
) {
    // The panel scrolls; the overlay stack does not — a scroll area
    // inside the viewport-anchored column reserved space its cards did
    // not use, which read as panels "longer than their content".
    let scroll = |ui: &mut egui::Ui, body: Box<dyn FnOnce(&mut egui::Ui) + '_>| {
        if surface == PerfSurface::Panel {
            egui::ScrollArea::vertical()
                .id_salt("performance_body")
                .auto_shrink([true, true])
                .show(ui, body);
        } else {
            body(ui);
        }
    };
    scroll(
        ui,
        Box::new(|ui| {
            let mut pin_debug = hud_visibility.pinned.debug;
            section(ui, &mut pin_debug, surface, "Debug", true, |ui| {
                debug_controls(
                    ui,
                    meshlet_debug_mode,
                    meshlet_debug_caps,
                    meshlet_lod_settings,
                    lights_hot,
                    cluster_settings,
                    specular_floor,
                    meshlet_stats.cluster_occupancy,
                    viewport,
                    single_light_note,
                );
            });

            hud_visibility.pinned.debug = pin_debug;

            // The shadow-pages readout, a section like any other: in the tab it collapses, on the
            // viewport it is one more card in the stack. The floating window it once was is retired
            // — the stack IS the way overlays live now.
            let mut pin_pages = hud_visibility.shadow_pages_window;
            section(ui, &mut pin_pages, surface, "Shadow pages", true, |ui| {
                steady(ui, "shadow_pages_steady", |ui| {
                    shadow_page_readout(
                        ui,
                        meshlet_stats.page_marking,
                        meshlet_stats.page_raster,
                        meshlet_stats.moved_casters,
                    );
                });
            });
            hud_visibility.shadow_pages_window = pin_pages;

            section(
                ui,
                &mut hud_visibility.pinned.frame,
                surface,
                "Frame",
                true,
                |ui| {
                    grid(ui, "perf_grid_frame", |ui| {
                        metric(
                            ui,
                            "FPS (instant)",
                            &format!("{:.0}", perf_stats.fps_instant),
                        );
                        metric(
                            ui,
                            "FPS (60-frame avg)",
                            &format!("{:.0}", perf_stats.fps_avg),
                        );
                        metric(
                            ui,
                            "CPU frame time",
                            &format!("{:.2} ms", perf_stats.cpu_frame_ms),
                        );
                        let gpu_text = perf_stats
                            .gpu_frame_ms
                            .map(|ms| format!("{:.2} ms", ms))
                            .unwrap_or_else(|| "n/a".to_string());
                        metric(ui, "GPU frame time", &gpu_text);
                        // path-specific: R64 emits `["Cull", "Raster", "Overlay"]`; the Hi-Z 2-pass
                        // orchestrator emits `["Pass A", "Hi-Z", "Pass B"]`. Sum equals `GPU frame
                        // time` above.
                        if let Some(stages) = meshlet_stats.stage_timings {
                            for (label, ms) in stages.iter() {
                                metric(ui, &format!("  · {label}"), &format!("{ms:.3} ms"));
                            }
                        }
                        if let Some(gi) = meshlet_stats.gi_budget {
                            gi_budget_rows(ui, gi);
                        }
                    });
                },
            );

            // editor's own frame because that is the comparison being made: everything else on this
            // panel describes the editor, which is not what a person pressing Play is asking about.
            if let Some(host) = perf_stats.host {
                section(
                    ui,
                    &mut hud_visibility.pinned.project,
                    surface,
                    "Project",
                    true,
                    |ui| {
                        grid(ui, "perf_grid_host", |ui| {
                            metric_with_tooltip(
                                ui,
                                "Ticks (instant)",
                                &format!("{:.0} /s", host.ticks_instant),
                                "How many times a second the project's own process runs \
                             its update, from the last tick alone. Not frames per \
                             second: the host has no window and no renderer — the \
                             editor draws its world. This is the number that says \
                             whether the gameplay and the solver keep up.",
                            );
                            metric_with_tooltip(
                                ui,
                                "Ticks (60-tick avg)",
                                &format!("{:.0} /s", host.ticks_per_second),
                                "The same rate over the host's last sixty ticks. Lags \
                             the instant reading after Play or Stop, which is what \
                             an average is for — and why both are here instead of \
                             one number that is sometimes each.",
                            );
                            metric_with_tooltip(
                                ui,
                                "Tick time",
                                &format!("{:.2} ms", host.frame_ms),
                                "Wall-clock between the project's ticks, waiting \
                             included. A paused project still ticks.",
                            );
                            metric_with_tooltip(
                                ui,
                                "  · work",
                                &format!("{:.2} ms", host.cpu_frame_ms),
                                "The part of the tick that was work rather than waiting. \
                             This is what grows when the scene gets heavier, and the \
                             one to watch while a project is playing.",
                            );
                        });
                    },
                );
            }

            // The only reader of the sysinfo poll, which costs 2.08 ms
            // every time it runs (#703). Recorded so `sys_metrics_system`
            // can skip the frames nobody is reading.
            let mut pin_system = hud_visibility.pinned.system;
            let system_shown = section(ui, &mut pin_system, surface, "System", true, |ui| {
                grid(ui, "perf_grid_system", |ui| {
                    // {:.2} so sub-1 % (typical for an idle editor
                    // at 60 FPS waiting on vsync) is visible
                    // instead of rounding to 0.0 %.
                    metric(
                        ui,
                        "CPU usage (process)",
                        &format!("{:.2} %", perf_stats.cpu_percent),
                    );
                    metric(
                        ui,
                        "RAM (resident set)",
                        &format!("{} MB", perf_stats.ram_rss_mb()),
                    );
                });
            });

            hud_visibility.pinned.system = pin_system;
            // Only the PANEL surface votes on the section's openness: the overlay writes the same
            // flag through `pinned.system`, and letting it overwrite here would turn the poll off
            // while the tab still shows the numbers.
            if surface == PerfSurface::Panel {
                hud_visibility.system_section = system_shown;
            }
            section(
                ui,
                &mut hud_visibility.pinned.render,
                surface,
                "Render",
                true,
                |ui| {
                    grid(ui, "perf_grid_render", |ui| {
                        metric(
                            ui,
                            "VRAM (engine-tracked)",
                            &format!("{} MB", perf_stats.vram_tracked_mb()),
                        );
                        metric_with_tooltip(
                            ui,
                            "Draws / frame",
                            &perf_stats.draw_calls.to_string(),
                            "Draws this process recorded last frame, counted where each is \
                             recorded (#2174). An indirect draw counts once: the GPU sizes it. \
                             egui's own paint is not counted.",
                        );
                        metric_with_tooltip(
                            ui,
                            "Dispatches / frame",
                            &perf_stats.dispatches.to_string(),
                            "Compute dispatches this process recorded last frame. In a \
                             GPU-driven frame most of the work is here, not in draws.",
                        );
                    });
                },
            );

            if let Some(stats) = perf_stats.planets {
                section(
                    ui,
                    &mut hud_visibility.pinned.planets,
                    surface,
                    "Planets",
                    true,
                    |ui| planet_readout(ui, stats),
                );
            }

            section(
                ui,
                &mut hud_visibility.pinned.meshlet,
                surface,
                "Meshlet pipeline",
                true,
                |ui| {
                    grid(ui, "perf_grid_meshlet", |ui| {
                        metric(
                            ui,
                            "Instances uploaded",
                            &meshlet_stats.instances_uploaded.to_string(),
                        );
                        metric(
                            ui,
                            "Cull dispatch threads",
                            &meshlet_stats.cull_threads.to_string(),
                        );
                        metric(
                            ui,
                            "Pool meshlets (total)",
                            &meshlet_stats.pool_meshlets_total.to_string(),
                        );
                        metric(
                            ui,
                            "Pool meshlets (roots)",
                            &meshlet_stats.pool_meshlets_roots.to_string(),
                        );
                        // populated when a debug-active mode is selected (any reject-overlay
                        // variant); the readback ring is skipped on production frames so the field
                        // stays None and the rows hide.
                        if let Some([after_frustum, after_backface, after_hi_z, total_visible]) =
                            meshlet_stats.cull_stage_counts
                        {
                            metric(ui, "After frustum", &after_frustum.to_string());
                            metric(ui, "After backface", &after_backface.to_string());
                            metric(ui, "After Hi-Z", &after_hi_z.to_string());
                            metric(ui, "Total visible", &total_visible.to_string());
                        }
                    });
                },
            );

            section(
                ui,
                &mut hud_visibility.pinned.cpu_frame,
                surface,
                "CPU frame",
                false,
                |ui| {
                    let breakdown = perf_stats.breakdown;
                    let render = breakdown.render;
                    grid(ui, "perf_grid_breakdown", |ui| {
                        metric_with_tooltip(
                            ui,
                            "Gather",
                            &format!("{:.2} ms", render.gather_ms),
                            "Building the frame's view of the world for the UI: hierarchy, \
                         inspector data, asset catalog. Walks every entity, so it grows \
                         with the scene.",
                        );
                        let gather = render.gather;
                        metric_with_tooltip(
                            ui,
                            "  · reused",
                            match gather.reused {
                                true => "yes",
                                false => "no",
                            },
                            "Whether this frame reused the previous snapshot instead of walking \
                         the world again. It is rebuilt when something spawns, is reparented, \
                         renamed or reordered — not when a body moves (#1561).",
                        );
                        metric_with_tooltip(
                            ui,
                            "  · entities",
                            &format!("{:.2} ms", gather.entities_ms),
                            "Every entity with its components and their reflected field \
                         values. On a reused frame this is only the selection being \
                         re-read, which is what the Inspector needs live.",
                        );
                        metric_with_tooltip(
                            ui,
                            "  · types",
                            &format!("{:.2} ms", gather.types_ms),
                            "The registered-type lists behind Add Component. Scales with \
                         the number of component types, not with the scene.",
                        );
                        metric_with_tooltip(
                            ui,
                            "  · archetypes",
                            &format!("{:.2} ms", gather.archetypes_ms),
                            "The archetype list for the Components panel.",
                        );
                        metric_with_tooltip(
                            ui,
                            "  · intern",
                            &format!("{:.2} ms", gather.intern_ms),
                            "Resolving every registered component name to a stable id, \
                         before the gathers above can use one.",
                        );
                        metric_with_tooltip(
                            ui,
                            "  · assets",
                            &format!("{:.2} ms", gather.assets_ms),
                            "The asset catalog for the Inspector's pickers, plus the \
                         contents of whatever the Asset Browser has selected.",
                        );
                        metric_with_tooltip(
                            ui,
                            "  · rest",
                            &format!("{:.2} ms", (render.gather_ms - gather.total_ms()).max(0.0)),
                            "The open scenes and the resource shuffling around the gathers \
                         — what gather spends outside the rows above.",
                        );
                        metric_with_tooltip(
                            ui,
                            "UI pass",
                            &format!("{:.2} ms", render.ui_ms),
                            "Laying out and painting every panel. egui is immediate mode: a \
                         list of 600 rows costs 600 rows every frame, whether or not one \
                         of them changed. Collapsing the panels is the quickest way to \
                         confirm this number.",
                        );
                        metric_with_tooltip(
                            ui,
                            "Input",
                            &format!("{:.2} ms", render.input_ms),
                            "Gizmo handles, viewport picking, camera. Near zero unless the \
                         pointer is doing something — which is exactly when it matters.",
                        );
                        metric_with_tooltip(
                            ui,
                            "Viewport",
                            &format!("{:.2} ms", render.viewport_ms),
                            "Recording the viewport's GPU commands — sky, meshlets, gizmos, \
                         blit. CPU-side encoding only; what the GPU then spends is the \
                         GPU frame row above.",
                        );
                        metric_with_tooltip(
                            ui,
                            "Present",
                            &format!("{:.2} ms", render.present_ms),
                            "Handing the frame to the surface, including egui's tessellation \
                         and texture uploads. With vsync on this also absorbs the wait \
                         for the vblank.",
                        );
                        metric_with_tooltip(
                            ui,
                            "Actions",
                            &format!("{:.2} ms", render.actions_ms),
                            "Applying what the UI queued: spawns, despawns, edits, saves. \
                         Zero on a frame where the user did nothing.",
                        );
                        metric_with_tooltip(
                            ui,
                            "Unaccounted",
                            &format!("{:.2} ms", breakdown.residual_ms(perf_stats.cpu_frame_ms)),
                            "CPU frame time minus the rows above. Near zero means the split \
                         describes the frame and the biggest row is the thing to fix. \
                         Large means the split is in the wrong place — the next stage \
                         boundary belongs inside whatever these rows are missing.",
                        );
                        metric_with_tooltip(
                            ui,
                            "Gizmo batch",
                            &format!("{:.2} ms", breakdown.gizmo_batch_ms),
                            "Rebuilding the gizmo line and mesh batches, before the render \
                         system runs. NOT part of CPU frame time and deliberately not \
                         deducted above — it is listed here because it is per-frame cost \
                         that scales with the scene and was otherwise invisible.",
                        );
                    });
                },
            );

            // #645 — only with a session; local mode has no pull, and a
            // section of zeroes would read as "measured, costs nothing".
            if let Some(remote) = perf_stats.remote {
                section(
                    ui,
                    &mut hud_visibility.pinned.remote,
                    surface,
                    "Remote",
                    true,
                    |ui| {
                        grid(ui, "perf_grid_remote", |ui| {
                            metric_with_tooltip(
                                ui,
                                "Snapshot pull",
                                &format!("{:.2} ms", remote.refresh_ms),
                                "Main-thread stall for one snapshot pull, paid out of this \
                             frame's budget. Every frame while playing, one frame in \
                             thirty while paused. Holds the last pull's value on the \
                             frames in between.",
                            );
                            metric_with_tooltip(
                                ui,
                                "  · transport",
                                &format!("{:.2} ms", remote.transport_ms),
                                "Socket open, request, and the block until the project \
                             answers. The project serves requests from a Stage::First \
                             system, so this is mostly the wait for its next frame \
                             boundary — not bandwidth. If this dominates, the fix is to \
                             stop doing it on the main thread.",
                            );
                            metric_with_tooltip(
                                ui,
                                "  · decode",
                                &format!("{:.2} ms", remote.decode_ms),
                                "Parsing the response. If this dominates, the payload is \
                             the problem and the fix is to send less of it — diff \
                             server-side rather than resend the whole scene.",
                            );
                            metric_with_tooltip(
                                ui,
                                "Mirror apply",
                                &format!("{:.2} ms", remote.mirror_ms),
                                "Rebuilding the snapshot into the editor's own ECS, on the \
                             same frames as the pull. Reads 0.00 when the project \
                             reported nothing new — the mirror already matches the \
                             world, so there is nothing to walk.",
                            );
                            metric(ui, "Entities mirrored", &remote.entities.to_string());
                            metric(
                                ui,
                                "Snapshot size",
                                &format!("{:.1} KB", remote.snapshot_bytes as f32 / 1024.0),
                            );
                        });
                    },
                );
            }
        }),
    );
}

/// Default-open collapsing header — section toggles with the chevron next to the title. Persists
/// across frames via egui's `Id`-keyed state so the artist's preferences survive editor reloads.
/// One collapsible section. Returns whether its body was drawn.
#[allow(clippy::too_many_arguments)]
pub(crate) fn draw_performance_panel(
    ui: &mut egui::Ui,
    perf_stats: EditorPerfStats,
    meshlet_stats: MeshletRenderStats,
    meshlet_debug_mode: &mut MeshletDebugMode,
    meshlet_debug_caps: MeshletDebugCaps,
    meshlet_lod_settings: &mut MeshletLodSettings,
    lights_hot: &mut LightsHot,
    cluster_settings: &mut ClusterSettings,
    specular_floor: &mut SpecularFloor,
    game_viewport: Option<(u32, u32)>,
    hud_visibility: &mut crate::perf::HudVisibility,
    single_light_note: Option<&str>,
) {
    hud_visibility.panel_visible = true;
    // The cluster grid's shape needs the GAME viewport, which this tab does not render — the Game
    // tab's last size request stands in. The fallback only matters with the Game tab closed, where
    // the grid is informational anyway.
    let viewport = game_viewport
        .map(|(w, h)| egui::vec2(w as f32, h as f32))
        .unwrap_or(egui::vec2(1920.0, 1080.0));
    draw_performance_content(
        ui,
        perf_stats,
        meshlet_stats,
        meshlet_debug_mode,
        meshlet_debug_caps,
        meshlet_lod_settings,
        lights_hot,
        cluster_settings,
        specular_floor,
        viewport,
        hud_visibility,
        single_light_note,
        PerfSurface::Panel,
    );
}

/// Which surface is rendering the sections: the Performance dock tab,
/// or the semi-transparent card stack on the game viewport.
#[derive(Clone, Copy, PartialEq)]
pub(crate) enum PerfSurface {
    Panel,
    Overlay,
}

mod debug;
mod planets;
mod shadow_pages;
mod widgets;

use debug::*;
use planets::planet_readout;
use shadow_pages::*;
pub(crate) use widgets::stack_card;
use widgets::*;

/// Each GI layer's smoothed GPU time against its target, and the work the target left it (#2177).
fn gi_budget_rows(ui: &mut egui::Ui, gi: kooch_render::gi::GiBudgetStats) {
    let target = |ms: f32| {
        if ms > 0.0 {
            format!("{ms:.2}")
        } else {
            "—".to_string()
        }
    };
    metric_with_tooltip(
        ui,
        "  · gi rays",
        &format!("{:.3} / {} ms", gi.measured[0], target(gi.target[0])),
        &format!(
            "Measured / target (gi_rays_ms). {:.0} % of gi_ray_budget granted.",
            gi.rays * 100.0
        ),
    );
    metric_with_tooltip(
        ui,
        "  · gi far",
        &format!("{:.3} / {} ms", gi.measured[1], target(gi.target[1])),
        &format!(
            "Measured / target (gi_far_ms). {:.2} far levels lit a frame.",
            gi.far
        ),
    );
    metric_with_tooltip(
        ui,
        "  · gi scene",
        &format!("{:.3} ms", gi.measured[2]),
        "The hardware rays' BLAS and TLAS builds: outside both targets, measured only.",
    );
}

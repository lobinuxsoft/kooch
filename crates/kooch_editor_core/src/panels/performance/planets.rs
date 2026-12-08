//! What the planets' voxel terrain costs (#313): its atlas, its mesh buffers, the GPU batches.

use kooch_terrain::PlanetStats;

use super::widgets::{grid, metric, metric_with_tooltip};

pub(super) fn planet_readout(ui: &mut egui::Ui, stats: PlanetStats) {
    grid(ui, "perf_grid_planets", |ui| {
        let mib = |n: u64| n as f64 / 1_048_576.0;
        let (used, reserved) = (u64::from(stats.resident), u64::from(stats.capacity));
        // The held bytes are the atlas plus the region's; the field alone misses the material.
        let atlas = stats.memory[0].saturating_sub(stats.region[1]);
        let block = atlas / reserved.max(1);
        // Two rows, not one: both figures on a line overflow the 264 px section.
        metric_with_tooltip(
            ui,
            "Blocks",
            &format!("{used} / {reserved}"),
            "Voxel blocks every planet holds out of the atlas they share. A far planet gives up \
             blocks to a near one.",
        );
        metric_with_tooltip(
            ui,
            "Atlas",
            &format!(
                "{:.1} / {:.1} MiB",
                mib(used * block),
                mib(reserved * block)
            ),
            "Memory the blocks take against what the atlas reserves.",
        );
        metric_with_tooltip(
            ui,
            "Region",
            &format!(
                "{:.1} / {:.1} MiB",
                mib(stats.region[0]),
                mib(stats.region[1])
            ),
            "Mesh memory the terrain's blocks take, against what its own buffers reserve.",
        );
        let limited = match stats.lod_scale > 0.0 && stats.lod_scale < 1.0 {
            true => format!(" · LOD ×{:.2}", stats.lod_scale),
            false => String::new(),
        };
        metric_with_tooltip(
            ui,
            "Budget",
            &format!(
                "{:.0} / {:.0} MiB{limited}",
                mib(stats.memory[0]),
                mib(stats.memory[1])
            ),
            "Memory the terrain holds (atlas and meshes) against the most it may: half of what the \
             rest of the device leaves, at most 2 GiB, so textures and effects keep room. At the \
             limit the far ground gets coarser and reuses its blocks instead of taking more.",
        );
        metric_with_tooltip(
            ui,
            "Worst error",
            &format!("{:.2}×", stats.worst),
            "How many times closer than its level's ring the block the pool stopped at sits. \
             Up to 1 every block has the level its distance asks for; over 1 the pool ran out \
             first and the ground near the camera is coarser than the Terrain's LOD distance.",
        );
        metric_with_tooltip(
            ui,
            "Listed · jobs",
            &format!("{} · {}", stats.waiting, stats.in_flight),
            "Blocks the last GPU plan changed, and the meshes its generation counts and writes.",
        );
        metric(ui, "Meshed (total)", &stats.meshed.to_string());
        metric_with_tooltip(
            ui,
            "Dropped (total)",
            &stats.dropped.to_string(),
            "Meshes that found no room or failed their write. The old mesh stays drawn and the \
             block is meshed again; it should stay at 0.",
        );
        metric_with_tooltip(
            ui,
            "Held (total)",
            &stats.held.to_string(),
            "Splits and collapses kept back because one of their new blocks got no mesh. What was \
             drawn stays drawn and the change is tried again; it climbing every frame means the \
             pool is full.",
        );
        if stats.triangles > 0 {
            metric(ui, "Triangles", &stats.triangles.to_string());
        }
        if stats.meshlets > 0 {
            let fill = stats.triangles as f64 / stats.meshlets as f64;
            metric_with_tooltip(
                ui,
                "Triangles / meshlet",
                &format!("{fill:.1} of 124"),
                "Mean over the meshlets on screen: how full the mesher packs them",
            );
        }
    });
}

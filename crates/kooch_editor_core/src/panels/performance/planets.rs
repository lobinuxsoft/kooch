//! What the planets' voxel terrain costs (#313): the shared pool, the GPU batches and their time.

use kooch_terrain::PlanetStats;

use super::widgets::{grid, metric, metric_with_tooltip};

pub(super) fn planet_readout(ui: &mut egui::Ui, stats: PlanetStats) {
    grid(ui, "perf_grid_planets", |ui| {
        let mib = |n: u64| n as f64 / 1_048_576.0;
        let block = kooch_terrain::BLOCK_BYTES as u64;
        let (used, reserved) = (u64::from(stats.resident), u64::from(stats.capacity));
        metric_with_tooltip(
            ui,
            "Blocks",
            &format!(
                "{used} / {reserved} · {:.1} / {:.1} MiB",
                mib(used * block),
                mib(reserved * block)
            ),
            "Voxel blocks every planet holds out of the atlas they share, and the memory they \
             take against what the atlas reserves. A far planet gives up blocks to a near one.",
        );
        metric_with_tooltip(
            ui,
            "Region",
            &format!(
                "{:.1} / {:.1} MiB",
                mib(stats.region[0]),
                mib(stats.region[1])
            ),
            "Mesh memory the terrain's blocks take in the meshlet pool, against what its region \
             there reserves.",
        );
        let limited = match stats.budget < stats.capacity {
            true => " · limited by mesh memory",
            false => "",
        };
        metric_with_tooltip(
            ui,
            "Budget",
            &format!("{}{limited}", stats.budget),
            "Blocks the shared mesh pool can hold at what a block costs right now. Dense relief \
             costs more per block, so near this limit the ground gets coarser instead of the \
             render failing.",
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

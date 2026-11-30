//! Once a second while the levels change, where the time goes: the CPU selection, the queue, the
//! GPU passes (#2073). Read from the log, so a smoke run answers without the editor's panel.

use std::time::{Duration, Instant};

use super::PlanetStats;

#[derive(Default)]
pub(super) struct Pace {
    since: Option<Instant>,
    frames: u32,
    /// The slowest selection in the window.
    choose: Duration,
    meshed: u64,
}

impl Pace {
    pub fn chose(&mut self, took: Duration) {
        self.choose = self.choose.max(took);
    }

    pub fn frame(&mut self, stats: &PlanetStats, changing: bool) {
        let now = Instant::now();
        let since = *self.since.get_or_insert(now);
        self.frames += 1;
        if now.duration_since(since) < Duration::from_secs(1) {
            return;
        }
        if changing {
            let gpu = stats.gpu.map(|g| g.mean).unwrap_or_default();
            tracing::info!(
                target: "kooch_terrain",
                frames = self.frames,
                choose_ms = self.choose.as_secs_f32() * 1000.0,
                waiting = stats.waiting,
                in_flight = stats.in_flight,
                meshed = stats.meshed.saturating_sub(self.meshed),
                resident = stats.resident,
                capacity = stats.capacity,
                budget = stats.budget,
                worst = stats.worst,
                generate_ms = gpu.generate_ms,
                count_ms = gpu.mesh_ms,
                write_ms = gpu.write_ms,
                used = ?stats.pool.map(|p| p.used),
                room = ?stats.pool.map(|p| p.room),
                "terrain pace"
            );
        }
        *self = Self {
            since: Some(now),
            meshed: stats.meshed,
            ..Self::default()
        };
    }
}

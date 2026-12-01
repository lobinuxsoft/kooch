//! Once a second while the levels change, where the time goes: the CPU selection, the queue, the
//! GPU passes (#2073). Read from the log, so a smoke run answers without the editor's panel.

use std::time::{Duration, Instant};

use super::PlanetStats;
use crate::BlockKey;

/// What the selection holds, logged with the pace.
pub(super) struct Held<'a> {
    /// Surface answers kept.
    pub known: usize,
    pub wanted: &'a [BlockKey],
}

/// The terrain's CPU phases in a frame: generate and count, swap, write, submit (#2082).
const PHASES: usize = 4;

/// Times the phases of one frame, a lap each.
pub(super) struct Clock {
    last: Instant,
    laps: [Duration; PHASES],
    at: usize,
}

impl Clock {
    pub fn start() -> Self {
        Self {
            last: Instant::now(),
            laps: [Duration::ZERO; PHASES],
            at: 0,
        }
    }

    pub fn lap(&mut self) {
        let now = Instant::now();
        if let Some(lap) = self.laps.get_mut(self.at) {
            *lap = now.duration_since(self.last);
        }
        self.last = now;
        self.at += 1;
    }
}

#[derive(Default)]
pub(super) struct Pace {
    since: Option<Instant>,
    frames: u32,
    /// The slowest selection in the window, how many ran and what they took together.
    choose: Duration,
    chosen: u32,
    choosing: Duration,
    meshed: u64,
    /// Per phase, summed over the window.
    spent: [Duration; PHASES],
    /// The slowest frame, all phases together.
    worst: Duration,
    /// The whole frame, wall clock and CPU work, summed; the slowest CPU work.
    wall: f32,
    work: f32,
    heaviest: f32,
}

impl Pace {
    pub fn chose(&mut self, took: Duration) {
        self.choose = self.choose.max(took);
        self.chosen += 1;
        self.choosing += took;
    }

    /// The last frame's wall clock and CPU work, from the engine's frame metrics.
    pub fn whole(&mut self, wall_ms: f32, work_ms: f32) {
        self.wall += wall_ms;
        self.work += work_ms;
        self.heaviest = self.heaviest.max(work_ms);
    }

    pub fn spent(&mut self, clock: Clock) {
        for (sum, lap) in self.spent.iter_mut().zip(clock.laps) {
            *sum += lap;
        }
        self.worst = self.worst.max(clock.laps.iter().sum());
    }

    pub fn frame(&mut self, stats: &PlanetStats, held: Held, changing: bool) {
        let now = Instant::now();
        let since = *self.since.get_or_insert(now);
        self.frames += 1;
        if now.duration_since(since) < Duration::from_secs(1) {
            return;
        }
        if changing {
            let gpu = stats.gpu.map(|g| g.mean).unwrap_or_default();
            // Blocks per level, finest first: where the selection spends the pool.
            let mut levels = [0u32; 32];
            for key in held.wanted {
                if let Some(n) = levels.get_mut(usize::from(key.level)) {
                    *n += 1;
                }
            }
            let top = levels.iter().rposition(|&n| n > 0).map_or(0, |i| i + 1);
            // Mean ms a frame, to the hundredth: generate and count, swap, write, submit.
            let per_frame = |ms: f32| (ms * 100.0 / self.frames as f32).round() / 100.0;
            let cpu = self.spent.map(|d| per_frame(d.as_secs_f32() * 1000.0));
            tracing::info!(
                target: "kooch_terrain",
                frames = self.frames,
                choose_ms = self.choose.as_secs_f32() * 1000.0,
                chosen = self.chosen,
                choosing_ms = per_frame(self.choosing.as_secs_f32() * 1000.0),
                frame_ms = per_frame(self.wall),
                work_ms = per_frame(self.work),
                work_worst_ms = self.heaviest,
                cpu_ms = ?cpu,
                cpu_worst_ms = self.worst.as_secs_f32() * 1000.0,
                waiting = stats.waiting,
                in_flight = stats.in_flight,
                meshed = stats.meshed.saturating_sub(self.meshed),
                resident = stats.resident,
                capacity = stats.capacity,
                budget = stats.budget,
                worst = stats.worst,
                known = held.known,
                levels = ?&levels[..top],
                jobs = gpu.blocks,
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

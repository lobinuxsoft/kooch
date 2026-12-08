//! Once a second while the levels change, where the time goes: the CPU selection, the queue, the
//! GPU passes (#2073). At trace (`RUST_LOG=kooch_terrain=trace`), so it stays out of the Console.

use std::time::{Duration, Instant};

use kooch_core::gpu::GpuScopes;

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
    meshed: u64,
    dropped: u64,
    refused: [u32; 5],
    /// Per phase, summed over the window.
    spent: [Duration; PHASES],
    /// The slowest frame, all phases together.
    worst: Duration,
    /// The whole frame, wall clock and CPU work, summed; the slowest of each.
    wall: f32,
    work: f32,
    heaviest: f32,
    slowest: f32,
    /// The whole frame's GPU and each scope's, summed over the frames that measured it (#2082):
    /// with `wall` and `work`, what splits a CPU-bound frame from a GPU-bound one, and which pass.
    gpu: f32,
    gpu_frames: u32,
    scopes: Vec<(String, f32)>,
}

/// Whether the pace line prints, so nothing is gathered for it otherwise.
pub(super) fn wanted() -> bool {
    tracing::enabled!(target: "kooch_terrain", tracing::Level::TRACE)
}

/// Scopes the line names, the most expensive first.
const SCOPES: usize = 6;

impl Pace {
    /// The last frame's wall clock and CPU work, from the engine's frame metrics.
    pub fn whole(&mut self, wall_ms: f32, work_ms: f32) {
        self.wall += wall_ms;
        self.work += work_ms;
        self.heaviest = self.heaviest.max(work_ms);
        self.slowest = self.slowest.max(wall_ms);
    }

    /// The last finished frame's GPU, whole and per scope label.
    pub fn gpu(&mut self, scopes: &GpuScopes) {
        let Some(ms) = scopes.frame_ms() else {
            return;
        };
        self.gpu += ms;
        self.gpu_frames += 1;
        for (label, ms) in scopes.totals() {
            match self.scopes.iter_mut().find(|(l, _)| l == label) {
                Some((_, sum)) => *sum += ms,
                None => self.scopes.push((label.to_owned(), ms)),
            }
        }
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
        if changing && wanted() {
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
            let per_gpu = |ms: f32| (ms * 100.0 / self.gpu_frames.max(1) as f32).round() / 100.0;
            self.scopes.sort_by(|a, b| b.1.total_cmp(&a.1));
            let scopes: Vec<(&str, f32)> = self
                .scopes
                .iter()
                .take(SCOPES)
                .map(|(label, ms)| (label.as_str(), per_gpu(*ms)))
                .collect();
            let mut refused = stats.refused;
            for (now, then) in refused.iter_mut().zip(self.refused) {
                *now = now.saturating_sub(then);
            }
            let [room, tiles, unknown, blocked, broods] = refused;
            tracing::trace!(
                target: "kooch_terrain",
                frames = self.frames,
                pid = std::process::id(),
                frame_ms = per_frame(self.wall),
                frame_worst_ms = self.slowest,
                work_ms = per_frame(self.work),
                work_worst_ms = self.heaviest,
                gpu_ms = ?(self.gpu_frames > 0).then(|| per_gpu(self.gpu)),
                scopes = ?scopes,
                cpu_ms = ?cpu,
                cpu_worst_ms = self.worst.as_secs_f32() * 1000.0,
                waiting = stats.waiting,
                in_flight = stats.in_flight,
                meshed = stats.meshed.saturating_sub(self.meshed),
                dropped = stats.dropped.saturating_sub(self.dropped),
                resident = stats.resident,
                capacity = stats.capacity,
                budget = stats.budget,
                held_mib = stats.memory[0] >> 20,
                cap_mib = stats.memory[1] >> 20,
                lod_scale = stats.lod_scale,
                worst = stats.worst,
                refused_room = room,
                refused_tiles = tiles,
                refused_unknown = unknown,
                refused_blocked = blocked,
                refused_broods = broods,
                sigma = stats.sigma,
                known = held.known,
                levels = ?&levels[..top],
                "terrain pace"
            );
        }
        *self = Self {
            since: Some(now),
            meshed: stats.meshed,
            dropped: stats.dropped,
            refused: stats.refused,
            ..Self::default()
        };
    }
}

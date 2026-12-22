//! Each GI layer steered toward its own GPU time target (#2177), as dynamic resolution steers a
//! frame. The reading is a few frames old, so it is smoothed and every step is bounded: a burst
//! nudges the work, it never halves it at once.

// `!(x > 0.0)` on purpose: a NaN target or reading is no target, where `x <= 0.0` lets it through.
#![allow(clippy::neg_cmp_op_on_partial_ord)]

use super::far::FAR_LEVELS;
use crate::meshlet::MeshletGpuTimers;

/// Timer stage of the surfels' rays.
pub const RAYS: u32 = 0;
/// Timer stage of the far layer's light.
pub const FAR: u32 = 1;
/// Timer stage of the hardware rays' BLAS and TLAS builds: measured, not steered yet.
pub const SCENE: u32 = 2;
/// Every stage written: the resolve reads only a whole frame.
const WHOLE: u8 = 0b111;
/// Weight of each new reading in the smoothed time: about ten readings to settle.
const SMOOTHING: f32 = 0.1;
/// Most a layer's work moves per reading, as a ratio.
const STEP: f32 = 1.05;
/// Least of the ray budget kept: a multiplicative step stuck at zero never grows back.
const RAYS_FLOOR: f32 = 1.0 / 64.0;
/// Least far levels lit a frame: a moving sun still reaches every level within 32 frames.
const FAR_FLOOR: f32 = 1.0 / 8.0;

/// What the overlay shows, `[rays, far, scene]`; only the first two have targets.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct GiBudgetStats {
    /// Smoothed GPU milliseconds.
    pub measured: [f32; 3],
    /// Target milliseconds; 0 is no target.
    pub target: [f32; 2],
    /// Fraction of `gi_ray_budget` granted.
    pub rays: f32,
    /// Far levels lit a frame, on average.
    pub far: f32,
}

/// One camera's GI timer and the work it grants each layer.
pub struct GiBudget {
    timers: MeshletGpuTimers,
    slot: Option<usize>,
    /// Stages written this frame, a bit each: the resolve reads only a frame that wrote all.
    written: u8,
    smoothed: [f32; 3],
    target: [f32; 2],
    rays: f32,
    far: f32,
    credit: f32,
}

impl GiBudget {
    pub fn new(device: &wgpu::Device, queue: &wgpu::Queue) -> Self {
        Self {
            timers: MeshletGpuTimers::new_on_device(device, queue, 3),
            slot: None,
            written: 0,
            smoothed: [0.0; 3],
            target: [0.0; 2],
            rays: 1.0,
            far: 1.0,
            credit: 0.0,
        }
    }

    /// Reads what landed, steers both layers, and opens this frame's slot.
    pub fn begin(&mut self, target: [f32; 2]) {
        self.target = target;
        if self.timers.drain_ready()
            && let Some(read) = self.timers.last_frame_stage_timings()
        {
            for (smoothed, ms) in self.smoothed.iter_mut().zip(read) {
                *smoothed += (ms - *smoothed) * SMOOTHING;
            }
            self.rays = steer(self.rays, self.smoothed[0], target[0], RAYS_FLOOR, 1.0);
            self.far = steer(
                self.far,
                self.smoothed[1],
                target[1],
                FAR_FLOOR,
                FAR_LEVELS as f32,
            );
        }
        // No target is today's fixed work: the whole budget, one level a frame.
        if !(target[0] > 0.0) {
            self.rays = 1.0;
        }
        if !(target[1] > 0.0) {
            self.far = 1.0;
        }
        self.slot = self.timers.acquire_slot();
        self.written = 0;
    }

    /// The ray budget granted out of the settings' `ceiling`.
    pub fn ray_budget(&self, ceiling: u32) -> u32 {
        (ceiling as f32 * self.rays) as u32
    }

    /// Far levels to light this frame; a fractional rate carries over to the next.
    pub fn far_levels(&mut self) -> usize {
        self.credit += self.far;
        let whole = self.credit.floor();
        self.credit -= whole;
        (whole as usize).min(FAR_LEVELS)
    }

    pub fn start(&self, encoder: &mut wgpu::CommandEncoder, stage: u32) {
        if self.slot.is_some() {
            self.timers.write_stage_start(encoder, stage);
        }
    }

    pub fn end(&mut self, encoder: &mut wgpu::CommandEncoder, stage: u32) {
        if self.slot.is_some() {
            self.timers.write_stage_end(encoder, stage);
            self.written |= 1 << stage;
        }
    }

    /// Copies the frame's timestamps out, in the frame's last encoder.
    pub fn resolve(&self, encoder: &mut wgpu::CommandEncoder) {
        if let Some(slot) = self.slot.filter(|_| self.written == WHOLE) {
            self.timers.resolve_and_copy(encoder, slot);
        }
    }

    /// Maps the copy, after the submit that carries [`Self::resolve`].
    pub fn submit(&mut self) {
        if let Some(slot) = self.slot.take().filter(|_| self.written == WHOLE) {
            self.timers.submit_readback(slot);
        }
    }

    pub fn stats(&self) -> GiBudgetStats {
        GiBudgetStats {
            measured: self.smoothed,
            target: self.target,
            rays: self.rays,
            far: self.far,
        }
    }
}

/// One bounded step of `work` toward `target` ms; without a target or a reading, `work` stays.
fn steer(work: f32, measured: f32, target: f32, least: f32, most: f32) -> f32 {
    if !(target > 0.0) || !(measured > 0.0) {
        return work;
    }
    (work * (target / measured).clamp(1.0 / STEP, STEP)).clamp(least, most)
}

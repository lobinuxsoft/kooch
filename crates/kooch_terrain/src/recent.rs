//! The mean GPU cost of the last batches (#1935), steadier than one batch, and how much of the next
//! one fits the frame (#2082).

use crate::GpuTimes;
use crate::mesh::PARTS;

/// Batches the mean in [`GpuTimes`] spans.
pub const RECENT: usize = 32;

/// GPU milliseconds a batch may spend generating, counting and writing (#2082). A batch goes out
/// at most once a frame, so this bounds what meshing adds to one.
pub const MESH_BUDGET_MS: f32 = 3.0;

#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct BatchMean {
    pub generate_ms: f32,
    pub mesh_ms: f32,
    pub write_ms: f32,
    pub blocks: f32,
    /// How many batches it spans, up to [`RECENT`].
    pub batches: u32,
}

/// The last [`RECENT`] batches, oldest overwritten.
#[derive(Default)]
pub(crate) struct Recent {
    batches: Vec<GpuTimes>,
    next: usize,
}

impl Recent {
    pub fn push(&mut self, times: GpuTimes) -> BatchMean {
        if self.batches.len() < RECENT {
            self.batches.push(times);
        } else if let Some(old) = self.batches.get_mut(self.next) {
            *old = times;
        }
        self.next = (self.next + 1) % RECENT;
        let n = self.batches.len() as f32;
        let sum = |f: fn(&GpuTimes) -> f32| self.batches.iter().map(f).sum::<f32>() / n;
        BatchMean {
            generate_ms: sum(|t| t.generate_ms),
            mesh_ms: sum(|t| t.mesh_ms),
            write_ms: sum(|t| t.write_ms),
            blocks: sum(|t| t.blocks as f32),
            batches: self.batches.len() as u32,
        }
    }

    /// What the next batch may take of `most` within [`MESH_BUDGET_MS`]: all of it until a batch
    /// was timed. A pass not timed yet counts as free.
    pub fn fit(&self, most: usize) -> Fit {
        let per_job = |ms: fn(&GpuTimes) -> f32, jobs: fn(&GpuTimes) -> u32| {
            let jobs: u32 = self.batches.iter().map(jobs).sum();
            let ms: f32 = self.batches.iter().map(ms).sum();
            if jobs == 0 { 0.0 } else { ms / jobs as f32 }
        };
        // Every count job is written once its pool range is granted.
        let seam = per_job(|t| t.mesh_ms, |t| t.blocks) + per_job(|t| t.write_ms, |t| t.written);
        let block = per_job(|t| t.generate_ms, |t| t.generated) + PARTS as f32 * seam;
        Fit { most, block, seam }
    }
}

/// What one generated block and one seam cost a batch, per job, from the last batches.
pub(crate) struct Fit {
    most: usize,
    block: f32,
    seam: f32,
}

impl Fit {
    /// Generated blocks a batch takes: at least one, so a batch always moves.
    pub fn blocks(&self) -> usize {
        if !(self.block > 0.0) {
            return self.most;
        }
        ((MESH_BUDGET_MS / self.block) as usize).clamp(1, self.most)
    }

    /// Seams that fit once `taken` blocks were: at least one when no block was.
    pub fn seams(&self, taken: usize) -> usize {
        if !(self.seam > 0.0) {
            return self.most;
        }
        let left = MESH_BUDGET_MS - taken as f32 * self.block;
        let fits = (left.max(0.0) / self.seam) as usize;
        match taken {
            0 => fits.clamp(1, self.most),
            _ => fits.min(self.most),
        }
    }
}

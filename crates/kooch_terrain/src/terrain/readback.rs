//! The batch's readback: each block's counts and cuts, then the pass timestamps.

use super::{BatchMean, COUNT_WORDS, Cuts, GpuTimes};

/// Where the timestamps start: after every block's counts and the dropped writes' word, padded.
pub(super) fn stamps_at(batch: u32) -> u64 {
    crate::mesh::counts_bytes(batch) + 8
}

const SURFACE_WORDS: usize = 19;

/// Which blocks under a counted one may hold surface, from its own samples (#2076). Word 0: its
/// children and itself (bit 8); 1-2: its grandchildren; 3-18: its great-grandchildren. A
/// descendant's bit is its octants from the coarsest, `child · 8 + grandchild` and so on.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Surface(pub [u32; SURFACE_WORDS]);

impl Surface {
    /// Whether the block itself may hold surface.
    pub fn whole(&self) -> bool {
        self.0[0] & 0x100 != 0
    }

    /// Whether the descendant `depth` levels down (1 to 3) at `index` may hold surface; `None`
    /// past what one tile answers.
    pub fn below(&self, depth: u8, index: u32) -> Option<bool> {
        let first = match depth {
            1 if index < 8 => 0,
            2 if index < 64 => 1,
            3 if index < 512 => 3,
            _ => return None,
        };
        let word = self.0.get(first + index as usize / 32)?;
        Some(word >> (index % 32) & 1 != 0)
    }
}

/// The jobs each timed pass of a batch ran.
#[derive(Clone, Copy, Default)]
pub(super) struct Ran {
    pub generated: u32,
    pub counted: u32,
    /// The last write since the batch before, the only one its timestamps hold.
    pub written: u32,
}

pub(super) struct Readback<'a> {
    pub bytes: &'a [u8],
    /// Where the dropped writes' word sits, after every block's counts.
    pub counted: u64,
    /// Where the timestamps start, after every block's counts.
    pub stamps: u64,
}

impl Readback<'_> {
    fn word(&self, at: u64) -> Option<u32> {
        let at = usize::try_from(at).ok()?;
        let raw = self.bytes.get(at..at + 4)?;
        Some(u32::from_le_bytes([raw[0], raw[1], raw[2], raw[3]]))
    }

    /// Block `b`'s counts: vertices, meshlets, meshlet vertices, triangle bytes.
    pub fn counts(&self, b: usize) -> Option<[u32; 4]> {
        let entry = b as u64 * COUNT_WORDS * 4;
        Some([
            self.word(entry)?,
            self.word(entry + 4)?,
            self.word(entry + 8)?,
            self.word(entry + 12)?,
        ])
    }

    /// Writes the GPU dropped since the batch before.
    pub fn dropped(&self) -> u32 {
        self.word(self.counted).unwrap_or(0)
    }

    /// Which of block `b` and its descendants may hold surface (#2073).
    pub fn surface(&self, b: usize) -> Option<Surface> {
        let entry = b as u64 * COUNT_WORDS * 4 + 80;
        let mut words = [0; SURFACE_WORDS];
        for (k, word) in words.iter_mut().enumerate() {
            *word = self.word(entry + k as u64 * 4)?;
        }
        Some(Surface(words))
    }

    pub fn cuts(&self, b: usize) -> Option<Cuts> {
        let entry = b as u64 * COUNT_WORDS * 4 + 16;
        let mut cuts = [0; 16];
        for (k, cut) in cuts.iter_mut().enumerate() {
            *cut = self.word(entry + k as u64 * 4)?;
        }
        Some(cuts)
    }

    /// A pass that ran no job left its timestamps from the pass before: it took nothing (#2082).
    pub fn times(&self, period_ns: f32, ran: Ran) -> GpuTimes {
        let stamp = |k: u64| {
            let lo = self.word(self.stamps + k * 8).unwrap_or(0);
            let hi = self.word(self.stamps + k * 8 + 4).unwrap_or(0);
            u64::from(lo) | (u64::from(hi) << 32)
        };
        let ms = |first: u64, jobs: u32| match jobs {
            0 => 0.0,
            _ => stamp(first + 1).saturating_sub(stamp(first)) as f32 * period_ns / 1e6,
        };
        GpuTimes {
            generate_ms: ms(0, ran.generated),
            mesh_ms: ms(2, ran.counted),
            write_ms: ms(4, ran.written),
            blocks: ran.counted,
            generated: ran.generated,
            written: ran.written,
            mean: BatchMean::default(),
        }
    }
}

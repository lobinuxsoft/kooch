//! Split Radiance Cascades (#2202): sparse probes in one hash table a cascade, after three.js PR
//! 35349 (MIT). This is the table alone, seen through its debug views; no light reads it yet.

mod bodies;
mod pass;
mod pool;

pub use pass::{SplitPaint, SplitPass, SplitView};
pub use pool::SplitPool;

/// Cascades, each with cells and slots of its own.
const CASCADES: usize = 4;
/// Finest probes the pool is clamped to: past it a reset would not fit one dispatch.
const PROBES_RANGE: (u32, u32) = (1_024, 1 << 17);
/// Cells from the eye to the end of a level. A key holds 7 bits an axis, so 48 a side leaves the
/// kept probes 14 cells of motion before their wrapped cell could name another.
const DENSITY_RANGE: (f32, f32) = (8.0, 48.0);

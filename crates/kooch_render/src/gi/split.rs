//! Split Radiance Cascades (#2202): sparse probes in one hash table a cascade, after three.js PR
//! 35349 (MIT). The probes gather light from
//! their own rays, and are merged and read into the irradiance the shading's ambient takes.

mod bindings;
mod bodies;
mod lamps;
mod module;
mod normals;
mod pass;
mod pool;

pub use normals::SplitGeometry;
pub use pass::{SplitPaint, SplitPass, SplitView};
pub use pool::SplitPool;

/// Cascades, each with cells and slots of its own.
const CASCADES: usize = 4;
/// Directions from pole to pole of the finest cascade, twice as many around; each coarser cascade
/// doubles both.
const DIRECTIONS: u32 = 4;
/// Point and spot lights a ray's hit may read, those nearest the eye.
const LAMPS: usize = 64;
/// Texels each way of a finest probe's octahedral map, `MAP_BLOCK`, and maps a row, `MAP_COLUMNS`.
const MAP: (u32, u32) = (8, 256);
/// Finest probes the pool is clamped to: past it a reset would not fit one dispatch.
const PROBES_RANGE: (u32, u32) = (1_024, 1 << 17);
/// Most extra rays a frame for new probes, as a share of the tiles' own.
const EXTRA_MOST: f32 = 2.0;
/// Cells from the eye to the end of a level. A key holds 7 bits an axis, so 48 a side leaves the
/// kept probes 14 cells of motion before their wrapped cell could name another.
const DENSITY_RANGE: (f32, f32) = (8.0, 48.0);

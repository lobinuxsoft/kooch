//! Painting (#1951, #2067): a generator's layers laid on the meshes a generation wrote, on every
//! vertex and, on a distant mesh, in a tile a face.

use glam::UVec3;

use crate::generate::compose;
use crate::runtime::passes::{Pass, compile};

const PAINT_WGSL: &str = include_str!("../shaders/paint.wgsl");

/// `generator`'s paint module: the generate shader, whose distance it measures the ground with,
/// then its own.
pub(crate) fn source(generator: &str, tiles: UVec3) -> String {
    format!("{}\n{PAINT_WGSL}", compose(generator, tiles))
}

/// What paints with `generator`: the vertices, then the tiles.
pub(crate) fn passes(
    device: &wgpu::Device,
    cache: Option<&wgpu::PipelineCache>,
    generator: &str,
    tiles: UVec3,
) -> Result<[Pass; 2], String> {
    let source = source(generator, tiles);
    let entries = &["paint_main", "tile_main"];
    compile(device, cache, "terrain_paint", &source, entries, &[])?
        .try_into()
        .map_err(|_| "the paint passes compiled short".to_owned())
}

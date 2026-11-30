//! Where a block sits against its planet: the ground's extent, the levels, and what the core hides.

use super::*;

/// Whether the whole box is farther from `viewer` than any ground under `top` it can see past a
/// solid core: the tangent to the core, out to `top`. Exact where the bounding sphere test is not:
/// a 16 km block 40 km away never fits behind the core, yet nothing in it shows (#2076).
pub(super) fn beyond_horizon(
    viewer: DVec3,
    min: DVec3,
    max: DVec3,
    (core, top): (f64, f64),
    lead: f64,
) -> bool {
    let rise = viewer.length_squared() - core * core;
    if !(core > 0.0) || !(rise > 0.0) {
        return false;
    }
    let horizon = rise.sqrt() + (top * top - core * core).max(0.0).sqrt();
    (viewer.clamp(min, max) - viewer).length() > horizon * lead
}

/// Whether the segment from `viewer` to `point` passes within `reach` of the centre between its
/// ends: then any point within `core − reach` of `point` is cut off by a core of radius `core`.
pub(super) fn behind_core(viewer: DVec3, point: DVec3, reach: f64) -> bool {
    let along = point - viewer;
    let length = along.length_squared();
    if !(length > 0.0) {
        return false;
    }
    let t = -viewer.dot(along) / length;
    t > 0.0 && t < 1.0 && (viewer + along * t).length() < reach
}

/// How far from the centre the ground can reach, on any axis.
pub(crate) fn outer(shape: &Shape) -> f64 {
    match shape.base {
        Base::Sphere => (shape.radius + shape.relief).max(shape.reach),
        Base::Plane => shape
            .extent
            .max(shape.relief)
            .max(shape.depth)
            .max(shape.reach),
    }
}

/// The radius of a sphere around the centre that holds all the ground.
pub(crate) fn bounding(shape: &Shape) -> f64 {
    match shape.base {
        Base::Sphere => (shape.radius + shape.relief).max(shape.reach),
        Base::Plane => DVec3::new(shape.extent, shape.relief.max(shape.depth), shape.extent)
            .length()
            .max(shape.reach),
    }
}

/// The coarsest level: the first whose block reaches past the ground from the centre.
pub(crate) fn root_level(shape: &Shape) -> u8 {
    let outer = outer(shape);
    let mut level = 0;
    while level < 62 && block_side(shape, level) < outer {
        level += 1;
    }
    level
}

/// The finest level whose block is twice as tall as the band between the deepest cave and the
/// highest relief: a deep answer wastes at most half a block a column there. Finer, its margin
/// admits the empty blocks above and below the ground: 7.5k level-0 blocks for 2.7k (#2076).
pub(crate) fn deep_level(shape: &Shape) -> u8 {
    let band = shape.relief + shape.depth;
    let mut level = 0;
    while level < 62 && block_side(shape, level) < 2.0 * band {
        level += 1;
    }
    level
}

/// Whether a block holds any of the band between the deepest cave and the highest relief; a block
/// wholly in the core or wholly in the sky is uniform and needs no slot.
pub(super) fn touches_shell(shape: &Shape, min: DVec3, max: DVec3) -> bool {
    match shape.base {
        Base::Sphere => {
            let (near, far) = radial(min, max);
            near <= shape.radius + shape.relief && far >= shape.radius - shape.depth
        }
        Base::Plane => {
            let inside = |lo: f64, hi: f64| lo <= shape.extent && hi >= -shape.extent;
            min.y <= shape.relief
                && max.y >= -shape.depth
                && inside(min.x, max.x)
                && inside(min.z, max.z)
        }
    }
}

/// The nearest and farthest a box gets from the planet's centre.
pub(crate) fn radial(min: DVec3, max: DVec3) -> (f64, f64) {
    let near = DVec3::ZERO.clamp(min, max).length();
    (near, min.abs().max(max.abs()).length())
}

/// The distance from the box to the nearest of `viewers`; infinite with none.
pub(crate) fn nearest(viewers: &[DVec3], min: DVec3, max: DVec3) -> f64 {
    viewers
        .iter()
        .map(|viewer| (viewer.clamp(min, max) - *viewer).length())
        .fold(f64::INFINITY, f64::min)
}

pub(crate) fn bounds(shape: &Shape, key: BlockKey) -> (DVec3, DVec3) {
    let side = block_side(shape, key.level);
    let min = key.cell.as_dvec3() * side;
    (min, min + DVec3::splat(side))
}

pub(super) fn block_side(shape: &Shape, level: u8) -> f64 {
    voxel_size(shape, level) * BLOCK_SAMPLES as f64
}

pub(crate) fn voxel_size(shape: &Shape, level: u8) -> f64 {
    shape.voxel * (1u64 << level) as f64
}

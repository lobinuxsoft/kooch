//! Keeps the GI far layer (#2153) over the planet whose ground is nearest the first viewer: made at
//! the reach the GI settings name, remade when that changes, filled from the committed tree.

use std::sync::Arc;

use glam::DVec3;
use kooch_core::resource::Resources;
use kooch_render::gi::{GiFar, GiSettings};

use super::Found;
use crate::lod::{Base, Shape};
use crate::runtime::{FarFill, FarPlanet, Runtime};

/// Fills the layer around render-space `eye`; off with the GI, with `far_from` at 0, or with no
/// planet, and then the surfels keep their own reach.
#[allow(clippy::too_many_arguments)]
pub(super) fn fill(
    resources: &mut Resources,
    device: &wgpu::Device,
    queue: &wgpu::Queue,
    runtime: &Runtime,
    fill: &mut Option<FarFill>,
    placed: &[Option<usize>],
    found: &[Found],
    sources: &[Option<Arc<str>>],
    eye: DVec3,
) {
    let settings = resources.get::<GiSettings>().copied();
    let planet = nearest(placed, found, sources, eye);
    let (Some(settings), Some(planet)) = (settings.filter(|s| s.surfels_light()), planet) else {
        *fill = None;
        resources.remove::<GiFar>();
        return;
    };
    if !(settings.far_from > 0.0) {
        *fill = None;
        resources.remove::<GiFar>();
        return;
    }
    let reach = f64::from(settings.far_reach.clamp(1_024.0, 32_768.0));
    if fill.is_none() || resources.get::<GiFar>().is_none_or(|f| f.reach() != reach) {
        // A new layer holds nothing: the fill starts every window over.
        match FarFill::new(device) {
            Ok(made) => *fill = Some(made),
            Err(why) => {
                tracing::error!(target: "kooch_terrain", "gi far layer unavailable:\n{why}");
                *fill = None;
                resources.remove::<GiFar>();
                return;
            }
        }
        resources.insert(GiFar::new(device, reach));
    }
    if let (Some(filler), Some(far)) = (fill.as_mut(), resources.get::<GiFar>()) {
        filler.run(device, queue, runtime, far, &planet, eye, settings.far_from);
    }
}

/// The placed planet whose ground is nearest `eye`.
fn nearest(
    placed: &[Option<usize>],
    found: &[Found],
    sources: &[Option<Arc<str>>],
    eye: DVec3,
) -> Option<FarPlanet> {
    let mut best: Option<(f64, FarPlanet)> = None;
    for (index, at) in placed.iter().enumerate() {
        let Some(planet) = at.and_then(|at| found.get(at)) else {
            continue;
        };
        let world = planet.world.as_dmat4();
        let to_local = world.inverse();
        if !to_local.is_finite() {
            continue;
        }
        let base = sources
            .get(index)
            .and_then(Option::as_deref)
            .map_or(Base::Sphere, Base::of);
        let shape = Shape::new(&planet.planet, base);
        let flat = base == Base::Plane;
        let local = to_local.transform_point3(eye);
        let altitude = if flat {
            local.y
        } else {
            local.length() - shape.radius
        };
        // Stamps rise past the relief: the trace starts above the highest of them.
        let stamped = if flat {
            shape.reach
        } else {
            shape.reach - shape.radius
        };
        let candidate = FarPlanet {
            index: index as u32,
            world,
            radius: shape.radius,
            flat,
            top: shape.relief.max(stamped) + 1.0,
            bottom: -shape.depth,
        };
        if best.as_ref().is_none_or(|(a, _)| altitude.abs() < *a) {
            best = Some((altitude.abs(), candidate));
        }
    }
    best.map(|(_, p)| p)
}

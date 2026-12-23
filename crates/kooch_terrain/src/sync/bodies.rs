//! The planets' solid cores, for the sun's occlusion in the shading (#2027).

use kooch_core::resource::Resources;
use kooch_lighting::Bodies;

use super::{Found, PlanetTerrain};
use crate::Base;

/// Every planet's core under its lowest relief, where the lighting reads it. Kept by cell and
/// position, so the shading measures it from whatever origin it renders with.
pub(super) fn publish(resources: &mut Resources, found: &[Found], state: &PlanetTerrain) {
    let mut bodies = resources.remove::<Bodies>().unwrap_or_default();
    bodies.clear();
    // A plane has no core; one whose generator has not loaded draws the bare sphere, so it has one.
    let rounds = found
        .iter()
        .filter(|planet| state.base(planet.entity) != Some(Base::Plane));
    for planet in rounds {
        let world = planet.world;
        // The narrowest axis: a stretched planet's core must stay under all of its ground.
        let scale = [world.x_axis, world.y_axis, world.z_axis]
            .map(|axis| axis.truncate().length())
            .into_iter()
            .fold(f32::INFINITY, f32::min);
        let core = (planet.planet.radius - planet.planet.depth) * scale;
        if core > 0.0 {
            let id = u64::from(planet.entity.generation()) << 32 | u64::from(planet.entity.index());
            let (_, turn, _) = world.to_scale_rotation_translation();
            bodies.push(id, planet.cell.cell(), planet.at, turn, f64::from(core));
        }
    }
    resources.insert(bodies);
}

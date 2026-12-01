//! The planets' solid cores, for the sun's occlusion in the shading (#2027).

use kooch_core::resource::Resources;
use kooch_lighting::Bodies;

use super::Found;

/// Every planet's core under its lowest relief, where the lighting reads it. Kept by cell and
/// position, so the shading measures it from whatever origin it renders with.
pub(super) fn publish(resources: &mut Resources, found: &[Found]) {
    let mut bodies = resources.remove::<Bodies>().unwrap_or_default();
    bodies.clear();
    for planet in found {
        let world = planet.world;
        // The narrowest axis: a stretched planet's core must stay under all of its ground.
        let scale = [world.x_axis, world.y_axis, world.z_axis]
            .map(|axis| axis.truncate().length())
            .into_iter()
            .fold(f32::INFINITY, f32::min);
        let core = (planet.planet.radius - planet.planet.depth) * scale;
        if core > 0.0 {
            bodies.push(planet.cell.cell(), planet.at, f64::from(core));
        }
    }
    resources.insert(bodies);
}

//! The point and spot lights a ray's hit reads (#2202): the ones whose reach comes nearest the eye.

use glam::Vec3;
use kooch_lighting::{GpuLight, LIGHT_KIND_SPOT};

use super::LAMPS;

/// Mirrors `Lamp` in `gi_split_rays.wgsl`.
#[repr(C)]
#[derive(Clone, Copy, Default, bytemuck::Pod, bytemuck::Zeroable)]
pub(super) struct Lamp {
    place: [f32; 4],
    color: [f32; 4],
    axis: [f32; 4],
}

impl Lamp {
    fn of(light: &GpuLight) -> Self {
        let [x, y, z] = light.position;
        // Lumens to candela, as the shading's `inti_sample_light`.
        let c = Vec3::from(light.color) * (light.intensity / (4.0 * std::f32::consts::PI));
        let (axis, offset) = if light.kind == LIGHT_KIND_SPOT {
            (
                Vec3::from(light.direction) * light.spot_scale,
                light.spot_offset,
            )
        } else {
            (Vec3::ZERO, 1.0)
        };
        Self {
            place: [x, y, z, light.range],
            color: [c.x, c.y, c.z, offset],
            axis: axis.extend(light.radius).to_array(),
        }
    }
}

/// The lamps for one frame and how many there are. `lights` holds no directional one.
pub(super) fn nearest(lights: &[GpuLight], eye: Vec3) -> ([Lamp; LAMPS], u32) {
    let gap = |l: &GpuLight| Vec3::from(l.position).distance(eye) - l.range;
    let mut lit: Vec<&GpuLight> = lights.iter().filter(|l| l.intensity > 0.0).collect();
    if lit.len() > LAMPS {
        lit.select_nth_unstable_by(LAMPS, |a, b| gap(a).total_cmp(&gap(b)));
        lit.truncate(LAMPS);
    }
    let mut lamps = [Lamp::default(); LAMPS];
    for (lamp, light) in lamps.iter_mut().zip(&lit) {
        *lamp = Lamp::of(light);
    }
    (lamps, lit.len() as u32)
}

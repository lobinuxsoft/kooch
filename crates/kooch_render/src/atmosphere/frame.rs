//! The frame's primary atmosphere, gathered from the world: the `AtmosphereVolume` around the
//! camera (or the nearest) and the active directional lights.

use glam::{DMat4, DVec3, Mat4, Vec3};
use kooch_core::resource::Resources;
use kooch_ecs::query::Query;
use kooch_ecs::{AtmosphereVolume, DirectionalLight, Entity, EntityAllocator, GlobalTransform};

use super::luts::AtmosphereFrame;
use super::uniforms::{
    AtmosphereUniform, LightUniform, LightsUniform, MAX_LIGHTS, SUN_ANGULAR_SIZE, ViewUniform,
    atmosphere_transforms,
};

/// `None` when the scene has no active atmosphere. `view_proj` is the unjittered camera matrix.
pub fn primary_frame(
    resources: &Resources,
    view_proj: Mat4,
    camera: Vec3,
) -> Option<AtmosphereFrame> {
    let alive = resources.get::<EntityAllocator>();
    let live = |entity: Entity| alive.is_none_or(|alloc| alloc.is_alive(entity));

    // Smallest distance above the shell: negative inside it, so the one around the camera wins.
    let mut primary: Option<(f32, AtmosphereUniform)> = None;
    Query::<(&AtmosphereVolume, &GlobalTransform)>::new(resources).for_each_entity(
        |entity, (volume, transform)| {
            if !live(entity) || !volume.active || !(volume.radius > 0.0) || !(volume.height > 0.0) {
                return;
            }
            let centre = transform.matrix.w_axis.truncate();
            let outer = volume.radius + volume.height;
            let above = centre.distance(camera) - outer;
            if primary.as_ref().is_some_and(|(best, _)| *best <= above) {
                return;
            }
            let uniform = AtmosphereUniform {
                ground_albedo: volume.ground_albedo.to_array(),
                inner_radius: volume.radius,
                outer_radius: outer,
                _pad: [0.0; 3],
                world_to_atmosphere: Mat4::from_translation(-centre).to_cols_array_2d(),
            };
            primary = Some((above, uniform));
        },
    );
    let (_, atmosphere) = primary?;

    let mut lights = LightsUniform {
        count: 0,
        _pad: [0; 3],
        lights: [LightUniform::default(); MAX_LIGHTS],
    };
    Query::<(&DirectionalLight, &GlobalTransform)>::new(resources).for_each_entity(
        |entity, (light, transform)| {
            let slot = lights.count as usize;
            if !live(entity) || !light.active || slot >= MAX_LIGHTS {
                return;
            }
            let travel = transform.matrix.transform_vector3(Vec3::NEG_Z);
            lights.lights[slot] = LightUniform {
                direction_to_light: (-travel.normalize_or(Vec3::NEG_Y)).to_array(),
                sun_disk_angular_size: SUN_ANGULAR_SIZE,
                color: (light.color * light.intensity).extend(1.0).to_array(),
                sun_disk_intensity: 1.0,
                _pad: [0.0; 3],
            };
            lights.count += 1;
        },
    );

    let world_to_atmosphere = Mat4::from_cols_array_2d(&atmosphere.world_to_atmosphere);
    Some(AtmosphereFrame {
        atmosphere,
        transforms: atmosphere_transforms(world_to_atmosphere, camera),
        view: view_uniform(view_proj, camera),
        lights,
    })
}

/// Bevy splits the camera into view and projection; only the product reaches the meshlet path.
/// A view space with the camera at its origin and world axes satisfies every read Bevy makes,
/// and is inverted in f64 so planet-scale positions keep their precision.
fn view_uniform(view_proj: Mat4, camera: Vec3) -> ViewUniform {
    let camera_d = DVec3::from(camera);
    let world_from_clip = view_proj.as_dmat4().inverse();
    let view_from_clip = DMat4::from_translation(-camera_d) * world_from_clip;
    ViewUniform {
        world_from_view: Mat4::from_translation(camera).to_cols_array_2d(),
        view_from_clip: view_from_clip.as_mat4().to_cols_array_2d(),
        world_position: camera.to_array(),
        // The tonemap applies the exposure.
        exposure: 1.0,
    }
}

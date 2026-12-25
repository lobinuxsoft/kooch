//! The frame's atmospheres, gathered from the world: the `AtmosphereVolume` around the camera, the
//! others as shells, and the active directional lights.

use glam::{DMat4, DVec3, DVec4, Mat4, Vec3};
use kooch_core::resource::Resources;
use kooch_ecs::query::Query;
use kooch_ecs::{AtmosphereVolume, DirectionalLight, Entity, EntityAllocator, GlobalTransform};

use super::luts::{AtmosphereFrame, AtmosphereLayer};
use super::medium::EARTH_ATMOSPHERE_HEIGHT;
use super::uniforms::{
    AtmosphereUniform, LightUniform, LightsUniform, MAX_LIGHTS, ViewUniform, atmosphere_transforms,
};

/// The farthest shells past this many are not drawn: each is a raymarch over its screen rect.
pub const MAX_SHELLS: usize = 8;

/// `None` when the scene has no active atmosphere. `view_proj` is the unjittered camera matrix;
/// `exposure` the tonemap's.
pub fn atmosphere_frame(
    resources: &Resources,
    view_proj: Mat4,
    camera: Vec3,
    exposure: f32,
) -> Option<AtmosphereFrame> {
    let alive = resources.get::<EntityAllocator>();
    let live = |entity: Entity| alive.is_none_or(|alloc| alloc.is_alive(entity));

    // (distance above the shell, centre, layer): negative inside it.
    let mut volumes: Vec<(f32, Vec3, AtmosphereLayer)> = Vec::new();
    Query::<(&AtmosphereVolume, &GlobalTransform)>::new(resources).for_each_entity(
        |entity, (volume, transform)| {
            let sized = volume.radius > 0.0 && volume.height > 0.0 && volume.density > 0.0;
            if !live(entity) || !volume.active || !sized {
                return;
            }
            let centre = transform.matrix.w_axis.truncate();
            let outer = volume.radius + volume.height;
            volumes.push((
                centre.distance(camera) - outer,
                centre,
                AtmosphereLayer {
                    atmosphere: AtmosphereUniform {
                        ground_albedo: volume.ground_color.to_array(),
                        inner_radius: volume.radius,
                        outer_radius: outer,
                        medium_scale: volume.density * EARTH_ATMOSPHERE_HEIGHT / volume.height,
                        _pad: [0.0; 2],
                        world_to_atmosphere: Mat4::from_translation(-centre).to_cols_array_2d(),
                    },
                    sky_color: volume.sky_color,
                    bounds: [0.0, 0.0, 1.0, 1.0],
                },
            ));
        },
    );
    if volumes.is_empty() {
        return None;
    }
    volumes.sort_by(|a, b| a.0.total_cmp(&b.0));
    // Only an atmosphere around the camera draws the sky; from outside, every one is a shell.
    let inside = volumes.first().is_some_and(|(above, ..)| *above < 0.0);
    let primary = inside.then(|| volumes[0].2);
    let first_shell = usize::from(inside);
    let shells = volumes
        .iter()
        .skip(first_shell)
        .take(MAX_SHELLS)
        .rev()
        .map(|(_, centre, layer)| AtmosphereLayer {
            bounds: screen_bounds(view_proj, *centre, layer.atmosphere.outer_radius),
            ..*layer
        })
        .collect();
    let world_to_atmosphere = primary
        .map(|p| Mat4::from_cols_array_2d(&p.atmosphere.world_to_atmosphere))
        .unwrap_or(Mat4::IDENTITY);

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
                sun_disk_angular_size: light.disk_size.max(0.0).to_radians(),
                color: (light.color * light.intensity).extend(1.0).to_array(),
                sun_disk_intensity: 1.0,
                _pad: [0.0; 3],
            };
            lights.count += 1;
        },
    );

    Some(AtmosphereFrame {
        primary,
        shells,
        transforms: atmosphere_transforms(world_to_atmosphere, camera),
        view: view_uniform(view_proj, camera, exposure),
        lights,
    })
}

/// Bevy splits the camera into view and projection; only the product reaches the meshlet path.
/// A view space with the camera at its origin and world axes satisfies every read Bevy makes.
fn view_uniform(view_proj: Mat4, camera: Vec3, exposure: f32) -> ViewUniform {
    let view_from_clip = clip_from_eye(view_proj, camera).inverse();
    ViewUniform {
        world_from_view: Mat4::from_translation(camera).to_cols_array_2d(),
        view_from_clip: view_from_clip.as_mat4().to_cols_array_2d(),
        world_position: camera.to_array(),
        // The tonemap applies the exposure.
        exposure: 1.0,
        display_exposure: exposure,
        _pad: [0.0; 3],
    }
}

/// `view_proj` for positions taken from the camera. Its f32 translation is metres off when the camera
/// is thousands of kilometres from the origin, as while the origin catches up with a fast one, and
/// a ray is read 10 cm away, at the near plane: only the projection's own terms are kept.
fn clip_from_eye(view_proj: Mat4, camera: Vec3) -> DMat4 {
    let mut clip = view_proj.as_dmat4();
    let eye = clip * camera.as_dvec3().extend(1.0);
    // An orthographic `w` ignores the position; a perspective one is zero at the eye.
    let flat = clip.row(3).truncate() == DVec3::ZERO;
    let w = if flat { clip.w_axis.w } else { 0.0 };
    clip.w_axis = DVec4::new(0.0, 0.0, eye.z, w);
    clip
}

/// The uv rect a sphere covers, from its bounding box's corners; the whole screen when any corner
/// is behind the camera.
#[allow(clippy::neg_cmp_op_on_partial_ord)]
fn screen_bounds(view_proj: Mat4, centre: Vec3, radius: f32) -> [f32; 4] {
    let clip_from_world = view_proj.as_dmat4();
    let (centre, radius) = (centre.as_dvec3(), f64::from(radius));
    let mut bounds = [f64::MAX, f64::MAX, f64::MIN, f64::MIN];
    for corner in 0..8u32 {
        let sign = |bit: u32| if corner & bit == 0 { -1.0 } else { 1.0 };
        let point = centre + DVec3::new(sign(1), sign(2), sign(4)) * radius;
        let clip = clip_from_world * point.extend(1.0);
        if !(clip.w > 0.0) {
            return [0.0, 0.0, 1.0, 1.0];
        }
        let (u, v) = (clip.x / clip.w * 0.5 + 0.5, 0.5 - clip.y / clip.w * 0.5);
        bounds = [
            bounds[0].min(u),
            bounds[1].min(v),
            bounds[2].max(u),
            bounds[3].max(v),
        ];
    }
    bounds.map(|b| b as f32)
}

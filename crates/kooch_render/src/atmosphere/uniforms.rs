//! The uniforms the atmosphere shaders read, laid out as `atmosphere_common.wgsl` declares them.

use bytemuck::{Pod, Zeroable};
use glam::{Mat4, Vec3, Vec3A};

/// The shader's light array length.
pub const MAX_LIGHTS: usize = 4;

#[repr(C)]
#[derive(Clone, Copy, Debug, Pod, Zeroable)]
pub struct AtmosphereUniform {
    pub ground_albedo: [f32; 3],
    pub inner_radius: f32,
    pub outer_radius: f32,
    /// The shared medium's coefficients times this.
    pub medium_scale: f32,
    pub _pad: [f32; 2],
    pub world_to_atmosphere: [[f32; 4]; 4],
}

/// Bevy's `AtmosphereSettings` defaults: LUT sizes and sample counts.
#[repr(C)]
#[derive(Clone, Copy, Debug, PartialEq, Pod, Zeroable)]
pub struct AtmosphereSettings {
    pub transmittance_lut_size: [u32; 2],
    pub multiscattering_lut_size: [u32; 2],
    pub sky_view_lut_size: [u32; 2],
    pub _pad0: [u32; 2],
    pub aerial_view_lut_size: [u32; 3],
    pub transmittance_lut_samples: u32,
    pub multiscattering_lut_dirs: u32,
    pub multiscattering_lut_samples: u32,
    pub sky_view_lut_samples: u32,
    pub aerial_view_lut_samples: u32,
    pub aerial_view_lut_max_distance: f32,
    pub sky_max_samples: u32,
    pub rendering_method: u32,
    pub _pad1: u32,
}

impl Default for AtmosphereSettings {
    fn default() -> Self {
        Self {
            transmittance_lut_size: [256, 128],
            multiscattering_lut_size: [32, 32],
            sky_view_lut_size: [400, 200],
            _pad0: [0; 2],
            aerial_view_lut_size: [32, 32, 32],
            transmittance_lut_samples: 40,
            multiscattering_lut_dirs: 64,
            multiscattering_lut_samples: 20,
            sky_view_lut_samples: 16,
            aerial_view_lut_samples: 10,
            aerial_view_lut_max_distance: 3.2e4,
            sky_max_samples: 16,
            rendering_method: 0,
            _pad1: 0,
        }
    }
}

#[repr(C)]
#[derive(Clone, Copy, Debug, Pod, Zeroable)]
pub struct TransformsUniform {
    pub world_from_atmosphere: [[f32; 4]; 4],
    pub atmosphere_from_world: [[f32; 4]; 4],
}

#[repr(C)]
#[derive(Clone, Copy, Debug, Pod, Zeroable)]
pub struct ViewUniform {
    pub world_from_view: [[f32; 4]; 4],
    pub view_from_clip: [[f32; 4]; 4],
    pub world_position: [f32; 3],
    pub exposure: f32,
    /// The tonemap's exposure, which decides how bright a sky hides the stars behind it.
    pub display_exposure: f32,
    pub _pad: [f32; 3],
}

#[repr(C)]
#[derive(Clone, Copy, Debug, Default, Pod, Zeroable)]
pub struct LightUniform {
    pub direction_to_light: [f32; 3],
    pub sun_disk_angular_size: f32,
    pub color: [f32; 4],
    pub sun_disk_intensity: f32,
    pub _pad: [f32; 3],
}

#[repr(C)]
#[derive(Clone, Copy, Debug, Pod, Zeroable)]
pub struct LightsUniform {
    pub count: u32,
    pub _pad: [u32; 3],
    pub lights: [LightUniform; MAX_LIGHTS],
}

/// Bevy's `prepare_atmosphere_transforms`: a frame whose up is the planet normal under the camera,
/// so the sky-view LUT spends its rows around the horizon wherever on the planet the camera is.
pub fn atmosphere_transforms(world_to_atmosphere: Mat4, camera: Vec3) -> TransformsUniform {
    let cam_pos = Vec3A::from(world_to_atmosphere.transform_point3(camera));
    let atmo_y = cam_pos.try_normalize().unwrap_or(Vec3A::Y);
    let world_ref = Vec3A::NEG_Z;
    let ref_horizontal = world_ref - atmo_y * atmo_y.dot(world_ref);
    let atmo_z = ref_horizontal.try_normalize().unwrap_or_else(|| {
        let fallback_ref = Vec3A::NEG_Y;
        (fallback_ref - atmo_y * atmo_y.dot(fallback_ref)).normalize_or_zero()
    });
    let atmo_x = atmo_y.cross(atmo_z).normalize_or_zero();
    let world_from_atmosphere = Mat4::from_cols(
        atmo_x.extend(0.0),
        atmo_y.extend(0.0),
        atmo_z.extend(0.0),
        camera.extend(1.0),
    );
    // Only the 3x3 block is read, where the transpose of an orthonormal basis is its inverse.
    TransformsUniform {
        world_from_atmosphere: world_from_atmosphere.to_cols_array_2d(),
        atmosphere_from_world: world_from_atmosphere.transpose().to_cols_array_2d(),
    }
}

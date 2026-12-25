// Ported from Bevy's render_sky.wesl and `sample_sun_radiance` (functions.wesl), bevy d27c313,
// MIT OR Apache-2.0. Blended premultiplied-over, so alpha is one minus Bevy's mean transmittance.

// How bright, once exposed, a sky has to be to hide the stars of the present's sky behind it.
const STAR_VEIL: f32 = 20.0;

// Kóoch: a sky pixel below the horizon is a gap in the terrain, a valley seen past its rim. Bevy
// would paint the planet's dark ground there, so the ray is raised to just above the horizon.
fn above_horizon(r: f32, ray_dir_as: vec3<f32>) -> vec3<f32> {
    if !ray_intersects_ground(r, ray_dir_as.y) {
        return ray_dir_as;
    }
    let ratio = atmosphere.inner_radius / r;
    let mu = -sqrt(max(1.0 - ratio * ratio, 0.0)) + 1e-3;
    let across = ray_dir_as.xz / max(length(ray_dir_as.xz), 1e-6);
    return vec3(across.x, 0.0, across.y) * sqrt(max(1.0 - mu * mu, 0.0)) + vec3(0.0, mu, 0.0);
}

// Fragment-only: `fwidth` antialiases the disk's edge.
fn sample_sun_radiance(ray_dir_ws: vec3<f32>) -> vec3<f32> {
    let view_pos = get_view_position();
    let r = length(view_pos);
    let up = normalize(view_pos);
    let mu_view = dot(ray_dir_ws, up);
    let shadow_factor = f32(!ray_intersects_ground(r, mu_view));
    var sun_radiance = vec3(0.0);
    for (var light_i: u32 = 0u; light_i < min(lights.n_directional_lights, MAX_DIRECTIONAL_LIGHTS); light_i++) {
        let light = lights.directional_lights[light_i];
        let neg_LdotV = dot(light.direction_to_light, ray_dir_ws);
        let angle_to_sun = fast_acos(neg_LdotV);
        let w = max(0.5 * fwidth(angle_to_sun), 1e-6);
        let sun_angular_size = light.sun_disk_angular_size;
        let sun_intensity = light.sun_disk_intensity;
        if sun_angular_size > 0.0 && sun_intensity > 0.0 {
            let factor = 1.0 - smoothstep(sun_angular_size * 0.5 - w, sun_angular_size * 0.5 + w, angle_to_sun);
            let sun_solid_angle = (sun_angular_size * sun_angular_size) * 0.25 * PI;
            sun_radiance += (light.color.rgb / sun_solid_angle) * sun_intensity * factor * shadow_factor;
        }
    }
    return sun_radiance;
}

@fragment
fn main(in: FullscreenVertexOutput) -> @location(0) vec4<f32> {
    let depth = textureLoad(depth_texture, vec2<i32>(in.position.xy), 0);

    let ray_dir_ws = uv_to_ray_direction(in.uv);
    let world_pos = get_view_position();
    let r = length(world_pos);
    let up = normalize(world_pos);
    let mu = dot(ray_dir_ws, up);
    let max_samples = settings.sky_max_samples;
    let should_raymarch = settings.rendering_method == 1u;

    var transmittance: vec3<f32>;
    var inscattering: vec3<f32>;

    let sun_radiance = sample_sun_radiance(ray_dir_ws);

    // Reversed-Z: nothing drawn is depth 0.
    if depth == 0.0 {
        let ray_dir_as = above_horizon(r, direction_world_to_atmosphere(ray_dir_ws));
        transmittance = sample_transmittance_lut(r, ray_dir_as.y);
        inscattering = sample_sky_view_lut(r, ray_dir_as);
        if should_raymarch {
            let t_max = max_atmosphere_distance(r, mu);
            let result = raymarch_atmosphere(world_pos, ray_dir_ws, t_max, max_samples, MIDPOINT_RATIO, true);
            inscattering = result.inscattering;
            transmittance = result.transmittance;
        }
        inscattering += sun_radiance * transmittance;
        let shown = dot(inscattering * view.display_exposure, vec3(0.2126, 0.7152, 0.0722));
        let veil = saturate(shown * STAR_VEIL);
        return layer(inscattering * view.exposure, transmittance * (1.0 - veil));
    } else {
        let t = ndc_to_camera_dist(vec3(uv_to_ndc(in.uv), depth));
        inscattering = sample_aerial_view_lut(in.uv, t, aerial_view_reach(r, mu));
        transmittance = sample_transmittance_lut_segment(r, mu, t);
        if should_raymarch {
            let result = raymarch_atmosphere(world_pos, ray_dir_ws, t, max_samples, MIDPOINT_RATIO, false);
            inscattering = result.inscattering;
            transmittance = result.transmittance;
        }
    }

    return layer(inscattering * view.exposure, transmittance);
}

// Ported from Bevy's render_sky.wesl and `sample_sun_radiance` (functions.wesl), bevy d27c313,
// MIT OR Apache-2.0. The non-dual-source path: the blend multiplies the target by the mean
// transmittance in alpha, and the sky's alpha of 1 marks its pixels as covered for the blit.

const HDR_MAX: f32 = 60000.0;

@group(0) @binding(13) var depth_texture: texture_depth_2d;

struct FullscreenVertexOutput {
    @builtin(position) position: vec4<f32>,
    @location(0) uv: vec2<f32>,
}

@vertex
fn vs_fullscreen(@builtin(vertex_index) vertex_index: u32) -> FullscreenVertexOutput {
    let uv = vec2<f32>(f32(vertex_index >> 1u), f32(vertex_index & 1u)) * 2.0;
    return FullscreenVertexOutput(vec4(uv * vec2(2.0, -2.0) + vec2(-1.0, 1.0), 0.0, 1.0), uv);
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
        let ray_dir_as = direction_world_to_atmosphere(ray_dir_ws);
        transmittance = sample_transmittance_lut(r, mu);
        inscattering = sample_sky_view_lut(r, ray_dir_as);
        if should_raymarch {
            let t_max = max_atmosphere_distance(r, mu);
            let result = raymarch_atmosphere(world_pos, ray_dir_ws, t_max, max_samples, in.uv, true);
            inscattering = result.inscattering;
            transmittance = result.transmittance;
        }
        inscattering += sun_radiance * transmittance;
        inscattering *= view.exposure;
        // The target is Rgba16Float before exposure: the disk's ~1e9 would store as inf.
        return vec4(min(inscattering, vec3(HDR_MAX)), 1.0);
    }

    let t = ndc_to_camera_dist(vec3(uv_to_ndc(in.uv), depth));
    inscattering = sample_aerial_view_lut(in.uv, t);
    transmittance = sample_transmittance_lut_segment(r, mu, t);
    if should_raymarch {
        let result = raymarch_atmosphere(world_pos, ray_dir_ws, t, max_samples, in.uv, false);
        inscattering = result.inscattering;
        transmittance = result.transmittance;
    }
    inscattering *= view.exposure;
    let mean_transmittance = (transmittance.r + transmittance.g + transmittance.b) / 3.0;
    return vec4(inscattering, mean_transmittance);
}

// Another planet's atmosphere, seen from outside it (#248): Bevy's raymarch over that planet's own
// transmittance and multiscattering LUTs, clipped by the scene depth. Scissored to the planet.

// Few steps, dithered per pixel; the temporal resolve averages the dither away.
const SHELL_SAMPLES: u32 = 8u;
const NOTHING_HIT: f32 = 3.0e38;

fn interleaved_gradient_noise(pixel: vec2<f32>) -> f32 {
    return fract(52.9829189 * fract(dot(pixel, vec2(0.06711056, 0.00583715))));
}

@fragment
fn main(in: FullscreenVertexOutput) -> @location(0) vec4<f32> {
    let ray_dir = uv_to_ray_direction(in.uv);
    let origin = (atmosphere.world_to_atmosphere * vec4(view.world_position, 1.0)).xyz;
    let r = length(origin);
    let mu = dot(ray_dir, origin / r);
    if ray_sphere_intersect(r, mu, atmosphere.outer_radius).y <= 0.0 {
        discard;
    }
    let depth = textureLoad(depth_texture, vec2<i32>(in.position.xy), 0);
    var t_max = NOTHING_HIT;
    if depth != 0.0 {
        t_max = ndc_to_camera_dist(vec3(uv_to_ndc(in.uv), depth));
    }
    // Without geometry the ground sphere stands in for the planet, lit by its albedo.
    let result = raymarch_atmosphere(
        origin,
        ray_dir,
        t_max,
        SHELL_SAMPLES,
        interleaved_gradient_noise(in.position.xy),
        depth == 0.0,
    );
    // The planet's body hides what is behind it.
    let body = depth == 0.0 && ray_intersects_ground(r, mu);
    let transmittance = select(result.transmittance, vec3(0.0), body);
    return layer(result.inscattering * view.exposure, transmittance);
}

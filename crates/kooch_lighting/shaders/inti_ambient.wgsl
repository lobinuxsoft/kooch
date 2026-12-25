// Inti's ambient light. Appended to inti_pbr.wgsl and inti_ao.wgsl.

// Hemisphere ambient, standing in for IBL (#450) so metals are not black. Where the GI's probes
// cover the pixel (#2150) their irradiance replaces the sky's diffuse half; specular keeps the sky,
// which probes do not carry. Both are occluded at short range (#2162). ⚠️ `n.y` is world up.
fn inti_ambient(
    p: vec3<f32>,
    n: vec3<f32>,
    diffuse_color: vec3<f32>,
    f0: vec3<f32>,
    f_ab: vec2<f32>,
    n_dot_v: f32,
    perceptual: f32,
    frag_coord: vec2<f32>,
) -> vec3<f32> {
    let sky = inti_sky_ambient(p, n);
    // Split-sum specular against a uniform environment: `F0·f_ab.x + f_ab.y` is the exact DFG
    // answer here, not a fudge.
    let specular = f0 * f_ab.x + f_ab.y;
    // Diffuse gets what specular did not reflect, weighted by the same term; a Schlick at N·V
    // instead stops the halves summing to one.
    let visibility = inti_ao_at(frag_coord);
    let diffuse = inti_ao_light(inti_ambient_diffuse(p, n, frag_coord), frag_coord, visibility, diffuse_color);
    let occluded = inti_ao_specular(visibility, n_dot_v, perceptual);
    return diffuse * diffuse_color * (vec3<f32>(1.0) - specular) + sky * specular * occluded;
}

fn inti_sky_ambient(p: vec3<f32>, n: vec3<f32>) -> vec3<f32> {
    let frame = inti_sky_frame(p);
    let t = dot(n, frame) * 0.5 + 0.5;
    return mix(inti.ambient_ground, inti.ambient_sky, t) * inti.ambient_intensity;
}

// The sky's up at `p`: away from the nearest planet's centre, world up without one. The night side
// keeps the authored ambient until an atmosphere replaces it (#248).
fn inti_sky_frame(p: vec3<f32>) -> vec3<f32> {
    var up = vec3<f32>(0.0, 1.0, 0.0);
    var gap = 3.4e38;
    for (var i = 0u; i < min(inti.body_count, {{INTI_MAX_BODIES}}u); i++) {
        let body = inti.bodies[i];
        let off = p - body.xyz;
        let d = length(off) - body.w;
        if (d < gap && length(off) > 0.0) {
            gap = d;
            up = off / length(off);
        }
    }
    return up;
}

// The ambient's diffuse half on a white surface: the GI's irradiance as far as it is
// trusted, the sky's for the rest. What the "GI" debug view shows.
fn inti_ambient_diffuse(p: vec3<f32>, n: vec3<f32>, frag_coord: vec2<f32>) -> vec3<f32> {
    let gi = inti_gi_at(frag_coord);
    let sky = inti_sky_ambient(p, n);
    return mix(sky, inti_gi_floor(gi.rgb, sky), gi.a);
}

// The GI never falls under the authored ambient (#2220): in the dark both sides of its edge read the
// same light. Under the ambient's luminance the result has exactly that one, and the GI's own light
// counts by the square of its share, so its last traces do not stain the night. The probes never
// read this, or it would bounce.
fn inti_gi_floor(light: vec3<f32>, sky: vec3<f32>) -> vec3<f32> {
    let weights = vec3<f32>(0.2126, 0.7152, 0.0722);
    let least = dot(sky, weights);
    if (!(least > 0.0)) {
        return light;
    }
    let share = saturate(dot(light, weights) / least);
    return light * share + sky * (1.0 - share * share);
}

fn inti_gi_at(frag_coord: vec2<f32>) -> vec4<f32> {
    let last = textureDimensions(inti_gi) - vec2<u32>(1u);
    return textureLoad(inti_gi, min(vec2<u32>(max(frag_coord, vec2<f32>(0.0))), last), 0);
}

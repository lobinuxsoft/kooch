
// The far layer as the surfels read it (#2153): what lights the terrain past `far.north.w`, where no
// surfel lives, and what a pixel no surfel reaches falls back to.

@group(0) @binding(36) var<uniform> far: GiFar;
@group(0) @binding(37) var far_light: texture_2d_array<f32>;

// Texels over which a level gives way to the next one out, so its edge never cuts.
const FAR_BLEND: f32 = 8.0;

// Whether the far layer, not the surfels, lights `world`.
fn far_takes(world: vec3<f32>) -> bool {
    let start = far.north.w;
    return far.count > 0u && start > 0.0 && distance(world, surfels.eye.xyz) > start
        && far_covers(world);
}

fn far_covers(world: vec3<f32>) -> bool {
    let p = far_planet(world);
    if !far_flat() && !(dot(normalize(p), far.up.xyz) > 0.2) {
        return false;
    }
    return far_level_of(far_coords(p).xy, 1.0) < FAR_LEVELS;
}

fn far_sample(k: u32, xy: vec2<f32>) -> vec4<f32> {
    let uv = xy / far.levels[k].texel / FAR_SIDE;
    return textureSampleLevel(far_light, field_sampler, uv, k, 0.0);
}

// The far layer's irradiance at render-space `world` with normal `n`; w how much of it is lit yet.
fn far_irradiance(world: vec3<f32>, n: vec3<f32>) -> vec4<f32> {
    if far.count == 0u {
        return vec4<f32>(0.0);
    }
    let p = far_planet(world);
    if !far_flat() && !(dot(normalize(p), far.up.xyz) > 0.2) {
        return vec4<f32>(0.0);
    }
    let xy = far_coords(p).xy;
    let k = far_level_of(xy, 1.0);
    if k >= FAR_LEVELS {
        return vec4<f32>(0.0);
    }
    var v = far_sample(k, xy);
    let keep = saturate((far_edge(k, xy) - 1.0) / FAR_BLEND);
    if keep < 1.0 && k + 1u < FAR_LEVELS && far_edge(k + 1u, xy) >= 1.0 {
        v = mix(far_sample(k + 1u, xy), v, keep);
    }
    // An unlit texel's w is 0; filtering across one fades it in.
    if !(v.w > 0.0) {
        return vec4<f32>(0.0);
    }
    let lit = v.xyz / v.w;
    let e = sky_radiance(n) * lit.x + surfels.sun_color.rgb * lit.y;
    return vec4<f32>(e, v.w);
}

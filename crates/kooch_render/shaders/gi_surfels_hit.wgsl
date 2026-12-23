// How the surfels light a ray's hit, and what they learn of the surfaces drawn over them (#2158).

// A hit on screen this close to the depth there, relative to the distance, is the drawn surface.
const SURFEL_SAME_SURFACE: f32 = 0.02;
// How much of a surfel's albedo one frame's pixel replaces: an average over the texels it covers.
const SURFEL_ALBEDO_BLEND: f32 = 0.1;

// The render pixel that draws `p`, or -1 when `p` is off screen or hidden behind another surface.
fn drawn_pixel(p: vec3<f32>) -> vec2<i32> {
    let uv = clip_uv(surfels.clip_from_world, p);
    if !in_frame(uv) {
        return vec2<i32>(-1);
    }
    let pixel = min(vec2<u32>(uv.xy * vec2<f32>(surfels.size.xy)), surfels.size.xy - vec2<u32>(1u));
    let depth = textureLoad(depth_tex, vec2<i32>(pixel), 0);
    if !(depth > 0.0) {
        return vec2<i32>(-1);
    }
    let far = distance(p, surfels.eye.xyz);
    if !(abs(distance(world_at(pixel, depth), surfels.eye.xyz) - far) <= far * SURFEL_SAME_SURFACE) {
        return vec2<i32>(-1);
    }
    return vec2<i32>(pixel);
}

// The colour drawn under surfel `slot` this frame, blended into what it learnt: an off-screen hit
// near it then bounces what the material really drew, not its flat base colour (#2158).
fn learn_albedo(slot: u32, p: vec3<f32>) {
    let pixel = drawn_pixel(p);
    if pixel.x < 0 {
        return;
    }
    let seen = textureLoad(albedo_tex, pixel, 0);
    if !(seen.a > 0.5) {
        return;
    }
    let old = unpack4x8unorm(surfel_albedo[slot]);
    let rgb = select(mix(old.rgb, seen.rgb, SURFEL_ALBEDO_BLEND), seen.rgb, old.a < 0.5);
    surfel_albedo[slot] = pack4x8unorm(vec4<f32>(rgb, 1.0));
}

// A ray's hit, lit by the surfels there (the bounce) and the sun when `sunlit` says it reaches,
// times the albedo those surfels learnt, else `albedo`, the material's own. Never the drawn frame:
// a hit's light must not change as it enters or leaves the screen (#2166).
fn hit_light(p: vec3<f32>, n_in: vec3<f32>, dir: vec3<f32>, albedo: vec3<f32>, sunlit: bool) -> vec3<f32> {
    var n = n_in;
    // A degenerate normal reads as facing the ray, like a back face.
    if !(dot(n, dir) < 0.0) {
        n = -n;
    }
    if !all(n == n) {
        n = -dir;
    }
    // Irradiance over π, as `surfel_irradiance` keeps it: the surfels there, else the sky's.
    let g = gather(p, n, false);
    var base = albedo;
    if g.known > 0.0 {
        base = g.albedo / g.known;
    }
    var e = sky_radiance(n);
    if g.weight > 0.0 {
        e = g.light / g.weight;
    }
    let lit = dot(n, -surfels.sun.xyz);
    if surfels.sun.w > 0.0 && lit > 0.0 && sunlit {
        e = e + surfels.sun_color.rgb * (lit / 3.14159265);
    }
    return min(max(base * e, vec3<f32>(0.0)), vec3<f32>(SURFEL_RADIANCE_CAP));
}

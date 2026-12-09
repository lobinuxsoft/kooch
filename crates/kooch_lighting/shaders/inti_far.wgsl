// The far field (#2026): camera-centred SDF cascades `inti_page_shadow` marches past the clipmap's
// reach, addressed by absolute texel and wrapped by the Repeat sampler. Filled by the terrain.
// Mirrors `FarUniform` in far_field.rs.
const FAR_CASCADES: u32 = 3u;
const FAR_SIDE: f32 = 128.0;
struct IntiFarCascade {
    lo_render: vec3<f32>,
    texel: f32,
    wrap: vec3<f32>,
    ready: u32,
}
struct IntiFar {
    cascades: array<IntiFarCascade, 3>,
    count: u32,
    steps: u32,
    softness: f32,
    _pad: u32,
}
@group({{INTI_GROUP}}) @binding(14) var<uniform> inti_far: IntiFar;
@group({{INTI_GROUP}}) @binding(15) var inti_far_0: texture_3d<f32>;
@group({{INTI_GROUP}}) @binding(16) var inti_far_1: texture_3d<f32>;
@group({{INTI_GROUP}}) @binding(17) var inti_far_2: texture_3d<f32>;
@group({{INTI_GROUP}}) @binding(18) var inti_far_sampler: sampler;

fn inti_far_sample(i: u32, uvw: vec3<f32>) -> f32 {
    switch i {
        case 0u: { return textureSampleLevel(inti_far_0, inti_far_sampler, uvw, 0.0).x; }
        case 1u: { return textureSampleLevel(inti_far_1, inti_far_sampler, uvw, 0.0).x; }
        default: { return textureSampleLevel(inti_far_2, inti_far_sampler, uvw, 0.0).x; }
    }
}

/// The distance to the far field's geometry at `p` and the texel it was read at, from the finest
/// cascade holding `p`; `y == 0` outside every one.
fn inti_far_distance(p: vec3<f32>) -> vec2<f32> {
    for (var i = 0u; i < min(inti_far.count, FAR_CASCADES); i = i + 1u) {
        let c = inti_far.cascades[i];
        if c.ready == 0u {
            continue;
        }
        let u = (p - c.lo_render) / c.texel;
        // One texel of margin: the filter's footprint must stay inside the window.
        if all(u >= vec3<f32>(1.0)) && all(u <= vec3<f32>(FAR_SIDE - 1.0)) {
            return vec2<f32>(inti_far_sample(i, (c.wrap + u) / FAR_SIDE), c.texel);
        }
    }
    return vec2<f32>(0.0);
}

/// Sphere-traces the far field toward the light, with a `k·d/t` penumbra (#2026).
fn inti_far_shadow(world: vec3<f32>, normal: vec3<f32>, to_light: vec3<f32>) -> f32 {
    if inti_far.count == 0u {
        return 1.0;
    }
    let first = inti_far_distance(world);
    if !(first.y > 0.0) {
        return 1.0;
    }
    // Off the receiver's own surface, which a cascade resolves no finer than a texel or two.
    let dir = normalize(to_light);
    let origin = world + normal * first.y;
    var t = 2.0 * first.y;
    var lit = 1.0;
    for (var s = 0u; s < inti_far.steps; s = s + 1u) {
        let at = inti_far_distance(origin + dir * t);
        // Out of the field: nothing farther casts.
        if !(at.y > 0.0) {
            break;
        }
        if at.x < 0.05 * at.y {
            return 0.0;
        }
        lit = min(lit, inti_far.softness * at.x / t);
        t = t + max(at.x, 0.5 * at.y);
    }
    return clamp(lit, 0.0, 1.0);
}

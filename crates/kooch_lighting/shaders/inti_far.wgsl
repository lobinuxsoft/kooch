// The far field (#2026): camera-centred SDF cascades for what lies past the clipmap's reach,
// addressed by absolute texel and wrapped by the Repeat sampler. Filled by the terrain; read only
// by its debug view until the field is measured clean. Mirrors `FarUniform` in far_field.rs.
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

/// The far field's distance at a surface (#2026), in texels of the cascade read. A field that
/// matches the geometry reads ~0 on every surface: white. Bands are its error, one per texel;
/// warm below the surface, cascade-tinted above it. Grey outside every cascade, magenta unfed.
fn inti_far_debug(world_position: vec3<f32>) -> vec3<f32> {
    if inti_far.count == 0u {
        return vec3<f32>(1.0, 0.0, 1.0);
    }
    let at = inti_far_distance(world_position);
    if !(at.y > 0.0) {
        return vec3<f32>(0.2);
    }
    let texels = at.x / at.y;
    if abs(texels) < 0.25 {
        return vec3<f32>(1.0);
    }
    var hue = vec3<f32>(0.3, 0.6, 1.0);
    if at.y > inti_far.cascades[0].texel * 1.5 {
        hue = vec3<f32>(0.3, 0.9, 0.4);
    }
    if at.y > inti_far.cascades[1].texel * 1.5 {
        hue = vec3<f32>(0.75, 0.4, 1.0);
    }
    if texels < 0.0 {
        hue = vec3<f32>(1.0, 0.45, 0.1);
    }
    return hue * (0.35 + 0.65 * fract(abs(texels)));
}

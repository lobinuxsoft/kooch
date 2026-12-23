
// The terrain for the rays (#2158): what leaves the screen sphere-traces the GI field, camera-centred
// SDF cascades the terrain fills (`kooch_terrain/shaders/field_fill.wgsl`), one filtered read a step
// instead of a walk down the octree. Planets mirror `kooch_terrain/shaders/runtime/common.wgsl`.

struct TerrainPlanet {
    radius: f32,
    extent: f32,
    relief: f32,
    depth: f32,
    voxel: f32,
    lod: f32,
    reach: f32,
    flags: u32,
    root: u32,
    deep: u32,
    revision: u32,
    pass_index: u32,
    views: u32,
    boxes: u32,
    box_count: u32,
    floor: u32,
    turn_x: vec4<f32>,
    turn_y: vec4<f32>,
    turn_z: vec4<f32>,
    margin: f32,
    row_template: u32,
    stamps_first: u32,
    stamps_count: u32,
}

struct TerrainLevel {
    origin_cell: vec3<i32>,
    side: f32,
    origin_frac: vec3<f32>,
    voxel: f32,
    k_hi: u32,
    k_lo: u32,
    k_frac: f32,
    _pad: u32,
}

// Mirrors `MaterialParams`: the base colour, then 128 bytes this pass does not read.
struct SurfelMaterial {
    base_color: vec4<f32>,
    rest: array<vec4<f32>, 8>,
}

struct FieldCascade {
    lo_render: vec3<f32>,
    texel: f32,
    wrap: vec3<f32>,
    ready: u32,
}

// Mirrors `FieldUniform` in `gi/field.rs`.
struct GiField {
    cascades: array<FieldCascade, 4>,
    count: u32,
    pad0: u32,
    pad1: u32,
    pad2: u32,
}

@group(0) @binding(20) var<storage, read> materials: array<SurfelMaterial>;
@group(0) @binding(21) var<storage, read> terrain_planets: array<TerrainPlanet>;
@group(0) @binding(22) var<storage, read> terrain_levels: array<TerrainLevel>;
@group(0) @binding(23) var<storage, read> terrain_templates: array<SurfelInstance>;
@group(0) @binding(24) var<uniform> gi_field: GiField;
@group(0) @binding(25) var field_0: texture_3d<f32>;
@group(0) @binding(26) var field_1: texture_3d<f32>;
@group(0) @binding(27) var field_2: texture_3d<f32>;
@group(0) @binding(28) var field_3: texture_3d<f32>;
@group(0) @binding(29) var field_sampler: sampler;

const FIELD_CASCADES: u32 = 4u;
const FIELD_SIDE: f32 = 128.0;
const TERRAIN_LEVELS: u32 = 64u;
const TERRAIN_ALIVE: u32 = 1u;
const TERRAIN_PLANE: u32 = 4u;
const TERRAIN_STEPS: u32 = 48u;
// A shadow only asks whether anything blocks: a coarser march.
const TERRAIN_SHADOW_STEPS: u32 = 24u;
// Farther than this, in texels, a ray has left the surface it started on.
const TERRAIN_CLEAR: f32 = 1.0;
// The least step, in texels, so a grazing ray still advances.
const TERRAIN_CREEP: f32 = 0.25;
// Off the surface a shadow ray starts, against hitting its own triangle.
const SURFEL_SHADOW_BIAS: f32 = 0.02;
// A hit on screen this close to the depth there, relative to the distance, is the drawn surface.
const SURFEL_SAME_SURFACE: f32 = 0.02;
// How much of a surfel's albedo one frame's pixel replaces: an average over the texels it covers.
const SURFEL_ALBEDO_BLEND: f32 = 0.1;

struct TerrainHit {
    // Negative on a miss.
    t: f32,
    n: vec3<f32>,
    planet: u32,
    // A texel there, in metres: how far a shadow ray starts off it.
    voxel: f32,
}

fn terrain_on() -> bool {
    return surfels.hardware.z > 0.0 && gi_field.count > 0u;
}

// The finest ready cascade holding `w` a texel inside its walls, where the filter stays in the
// window; FIELD_CASCADES when none does.
fn field_pick(w: vec3<f32>) -> u32 {
    for (var i = 0u; i < min(gi_field.count, FIELD_CASCADES); i = i + 1u) {
        let c = gi_field.cascades[i];
        let u = (w - c.lo_render) / c.texel;
        if c.ready != 0u && all(u >= vec3<f32>(1.0)) && all(u <= vec3<f32>(FIELD_SIDE - 1.0)) {
            return i;
        }
    }
    return FIELD_CASCADES;
}

// Cascade `i`'s distance at `w`, in metres; the texture wraps, so the window's corner is `wrap`.
fn field_sample(i: u32, w: vec3<f32>) -> f32 {
    let c = gi_field.cascades[i];
    let uvw = (c.wrap + (w - c.lo_render) / c.texel) / FIELD_SIDE;
    switch i {
        case 0u: { return textureSampleLevel(field_0, field_sampler, uvw, 0.0).x; }
        case 1u: { return textureSampleLevel(field_1, field_sampler, uvw, 0.0).x; }
        case 2u: { return textureSampleLevel(field_2, field_sampler, uvw, 0.0).x; }
        default: { return textureSampleLevel(field_3, field_sampler, uvw, 0.0).x; }
    }
}

fn field_normal(i: u32, w: vec3<f32>) -> vec3<f32> {
    let e = vec2<f32>(gi_field.cascades[i].texel * 0.5, 0.0);
    return vec3<f32>(
        field_sample(i, w + e.xyy) - field_sample(i, w - e.xyy),
        field_sample(i, w + e.yxy) - field_sample(i, w - e.yxy),
        field_sample(i, w + e.yyx) - field_sample(i, w - e.yyx),
    );
}

// The planet whose shell is nearest `w`: the one a field hit lies on.
fn terrain_planet_at(w: vec3<f32>) -> u32 {
    var best = 0u;
    var gap = 1e30;
    for (var p = 0u; p < arrayLength(&terrain_planets); p = p + 1u) {
        let planet = terrain_planets[p];
        let scale = length(planet.turn_x.xyz);
        if (planet.flags & TERRAIN_ALIVE) == 0u || !(scale > 0.0) {
            continue;
        }
        let turn = mat3x3<f32>(planet.turn_x.xyz, planet.turn_y.xyz, planet.turn_z.xyz);
        let row = terrain_levels[p * TERRAIN_LEVELS];
        let at = (transpose(turn) * w) / (scale * scale) + row.origin_frac + vec3<f32>(row.origin_cell) * row.side;
        var altitude = length(at) - planet.radius;
        if (planet.flags & TERRAIN_PLANE) != 0u {
            altitude = at.y;
        }
        let d = abs(altitude) * scale;
        if d < gap {
            gap = d;
            best = p;
        }
    }
    return best;
}

// The nearest terrain the ray meets within `reach`, marching the finest cascade at each step.
fn terrain_trace(origin: vec3<f32>, dir: vec3<f32>, reach: f32, steps: u32) -> TerrainHit {
    let miss = TerrainHit(-1.0, vec3<f32>(0.0), 0u, 0.0);
    if !terrain_on() {
        return miss;
    }
    var t = 0.0;
    // A ray leaving the surface it starts on hits only once it has been clear of it.
    var clear = false;
    for (var k = 0u; k < steps && t < reach; k = k + 1u) {
        let w = origin + dir * t;
        let i = field_pick(w);
        if i >= FIELD_CASCADES {
            return miss;
        }
        let texel = gi_field.cascades[i].texel;
        let d = field_sample(i, w);
        // Only entering the solid is a hit: above the relief band and in empty leaves the field is
        // a lower bound, near zero at the band's top, and "close" there hit air (#2173).
        if d < 0.0 && clear {
            let back = w + dir * d;
            let n = field_normal(i, back);
            let len = length(n);
            return TerrainHit(max(t + d, 0.0), select(-dir, n / len, len > 0.0), terrain_planet_at(back), texel);
        }
        clear = clear || d > TERRAIN_CLEAR * texel;
        t = t + max(d, TERRAIN_CREEP * texel);
    }
    return miss;
}

// The sun on `p`: the planet's bulk, the shadow pages, else the terrain march.
fn terrain_sunlit(p: vec3<f32>) -> bool {
    if !planet_sunlit(p) {
        return false;
    }
    // The screen's own shadow first, which sees every caster; the march where no page covers.
    let paged = gi_page_sun(p);
    if paged >= 0.0 {
        return paged > 0.5;
    }
    return terrain_trace(p, -surfels.sun.xyz, surfels.hardware.y, TERRAIN_SHADOW_STEPS).t < 0.0;
}

// Whether the planet's bulk, which no march reaches, hides the sun: the line toward it passes
// through the body. Without it a night-side face turned down at the sun was lit (#2166).
fn planet_sunlit(p: vec3<f32>) -> bool {
    if !(surfels.body.w > 0.0) {
        return true;
    }
    let oc = p - surfels.body.xyz;
    let b = dot(oc, -surfels.sun.xyz);
    return b >= 0.0 || dot(oc, oc) - b * b > surfels.body.w * surfels.body.w;
}

// Whether the sun reaches a terrain hit: the surface faces it and no terrain on the way blocks it.
fn terrain_lit(hit: TerrainHit, p: vec3<f32>) -> bool {
    return surfels.sun.w > 0.0 && dot(hit.n, -surfels.sun.xyz) > 0.0
        && terrain_sunlit(p + hit.n * hit.voxel);
}

fn terrain_albedo(planet: u32) -> vec3<f32> {
    if planet >= arrayLength(&terrain_planets) {
        return vec3<f32>(0.5);
    }
    let row = terrain_planets[planet].row_template;
    if row >= arrayLength(&terrain_templates) {
        return vec3<f32>(0.5);
    }
    return material_albedo(terrain_templates[row].material_id);
}

fn material_albedo(id: u32) -> vec3<f32> {
    if id >= arrayLength(&materials) {
        return vec3<f32>(0.5);
    }
    return saturate(materials[id].base_color.rgb);
}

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
    // Irradiance over π, as `surfel_irradiance` keeps it: the surfels there, else the far layer's.
    let g = gather(p, n, false);
    var base = albedo;
    if g.known > 0.0 {
        base = g.albedo / g.known;
    }
    var e = vec3<f32>(0.0);
    if g.weight > 0.0 {
        e = g.light / g.weight;
    } else {
        let f = far_irradiance(p, n);
        e = mix(open_sky(p, n), f.rgb, f.w);
    }
    let lit = dot(n, -surfels.sun.xyz);
    if surfels.sun.w > 0.0 && lit > 0.0 && sunlit {
        e = e + surfels.sun_color.rgb * (lit / 3.14159265);
    }
    return min(max(base * e, vec3<f32>(0.0)), vec3<f32>(SURFEL_RADIANCE_CAP));
}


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
struct GiMaterial {
    base_color: vec4<f32>,
    // x metallic, z emissive.
    scalars: vec4<f32>,
    // The base colour over its map's mean: a ray reaches no texture.
    bounce: vec4<f32>,
    rest: array<vec4<f32>, 6>,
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

@group(0) @binding(20) var<storage, read> materials: array<GiMaterial>;
@group(0) @binding(21) var<storage, read> terrain_planets: array<TerrainPlanet>;
@group(0) @binding(22) var<storage, read> terrain_levels: array<TerrainLevel>;
@group(0) @binding(23) var<storage, read> terrain_templates: array<GiInstance>;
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
const TERRAIN_STEPS: u32 = 24u;
// A step against the distance read, and the least one in texels, so a grazing ray still advances.
const TERRAIN_STRETCH: f32 = 1.6;
const TERRAIN_CREEP: f32 = 0.5;
// Where a ray starts the field may already read solid. That much and this share of a texel are
// forgiven, less and less over these many texels: any longer and a cave's rays cross its rock.
const TERRAIN_GRAIN: f32 = 0.1;
const TERRAIN_NEAR: f32 = 4.0;
// A march out of steps hit what it grazes, if nearer than this share of its way: as open sky it lit
// the caves.
const TERRAIN_GRAZE: f32 = 0.1;
// Off the surface a shadow ray starts, against hitting its own triangle.
const GI_SHADOW_BIAS: f32 = 0.02;

struct Ray {
    origin: vec3<f32>,
    reach: f32,
    dir: vec3<f32>,
    // Whether the terrain can stop it.
    ground: bool,
    // It only asks whether anything blocks it.
    shadow: bool,
    // It passes through the meshes that are lamps themselves (#2208).
    past_lamps: bool,
}

// What a ray met.
struct RayHit {
    // Negative on a miss.
    t: f32,
    n: vec3<f32>,
    material: u32,
    // How far off the surface a ray from it starts.
    lift: f32,
    // Its glow lights the scene as a lamp already (#2208).
    lamp: bool,
}

// How far a ray went and nothing else: a miss, or what blocked a shadow's.
fn ray_met(t: f32) -> RayHit {
    return RayHit(t, vec3<f32>(0.0), 0xffffffffu, 0.0, false);
}

struct TerrainHit {
    // Negative on a miss.
    t: f32,
    // Where the march crossed the ground, and the cascade it read there.
    at: vec3<f32>,
    cascade: u32,
}

fn terrain_on() -> bool {
    return ray_frame.hardware.z > 0.0 && gi_field.count > 0u;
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

// The nearest terrain the ray meets within `reach`, marching the finest cascade at each step by
// Keinert's enhanced sphere tracing.
fn terrain_trace(origin: vec3<f32>, dir: vec3<f32>, reach: f32) -> TerrainHit {
    let miss = TerrainHit(-1.0, vec3<f32>(0.0), 0u);
    if !terrain_on() {
        return miss;
    }
    var t = 0.0;
    var off = 0.0;
    var radius = 0.0;
    var stride = 0.0;
    var grazed = miss;
    for (var k = 0u; k < TERRAIN_STEPS; k = k + 1u) {
        let w = origin + dir * t;
        let i = field_pick(w);
        if i >= FIELD_CASCADES {
            return miss;
        }
        let texel = gi_field.cascades[i].texel;
        let d = field_sample(i, w);
        if k == 0u {
            off = max(-d, 0.0);
        }
        // The last sphere and this one do not touch, so what lies between was not seen: back.
        if stride > radius + abs(d) {
            t = t - stride + radius;
            stride = radius;
            continue;
        }
        // Only entering the solid is a hit: above the relief band and in empty leaves the field is
        // a lower bound, near zero at the band's top, and "close" there hit air (#2173).
        let forgiven = (off + TERRAIN_GRAIN * texel) * saturate(1.0 - t / (TERRAIN_NEAR * texel));
        if d < -forgiven {
            return TerrainHit(max(t + d, 0.0), w + dir * d, i);
        }
        grazed = TerrainHit(select(-1.0, t, d < t * TERRAIN_GRAZE), w, i);
        radius = max(d, TERRAIN_CREEP * texel);
        stride = radius * TERRAIN_STRETCH;
        t = t + stride;
        if t >= reach {
            return miss;
        }
    }
    return grazed;
}

// The ground a march met. A texel there is how far a shadow ray starts off it.
fn terrain_surface(ground: TerrainHit, dir: vec3<f32>) -> RayHit {
    let n = field_normal(ground.cascade, ground.at);
    let len = length(n);
    return RayHit(
        ground.t,
        select(-dir, n / len, len > 0.0),
        terrain_material(terrain_planet_at(ground.at)),
        gi_field.cascades[ground.cascade].texel,
        false,
    );
}

// What the sun's own shadow says of `p`, before any ray: 0 shadowed, 1 lit, -1 when no page covers
// the way and the terrain has to be marched.
fn sun_paged(p: vec3<f32>, slack: f32) -> f32 {
    if !planet_sunlit(p) {
        return 0.0;
    }
    return gi_page_sun(p, slack);
}

// Whether the planet's bulk, which no march reaches, hides the sun: the line toward it passes
// through the body. Without it a night-side face turned down at the sun was lit (#2166).
fn planet_sunlit(p: vec3<f32>) -> bool {
    if !(ray_frame.body.w > 0.0) {
        return true;
    }
    let oc = p - ray_frame.body.xyz;
    let b = dot(oc, -ray_frame.sun.xyz);
    return b >= 0.0 || dot(oc, oc) - b * b > ray_frame.body.w * ray_frame.body.w;
}

// A row outside the material pool where there is none: `material_albedo` greys it.
fn terrain_material(planet: u32) -> u32 {
    if planet >= arrayLength(&terrain_planets) {
        return 0xffffffffu;
    }
    let row = terrain_planets[planet].row_template;
    if row >= arrayLength(&terrain_templates) {
        return 0xffffffffu;
    }
    return terrain_templates[row].material_id;
}

fn material_albedo(id: u32) -> vec3<f32> {
    if id >= arrayLength(&materials) {
        return vec3<f32>(0.5);
    }
    return saturate(materials[id].bounce.rgb);
}

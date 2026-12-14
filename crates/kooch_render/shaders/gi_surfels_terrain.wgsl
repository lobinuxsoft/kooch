
// The terrain's own geometry for the rays (#2155): what leaves the screen sphere-traces the SDF
// blocks the terrain's meshlets are cut from, down its octree on the GPU, so the terrain needs no
// acceleration structure. Mirrors `kooch_terrain/shaders/runtime/common.wgsl`.

struct TerrainNode {
    cell: vec3<i32>,
    // Level in bits 0-7, planet above.
    tag: u32,
    parent: u32,
    brood: u32,
    slot: u32,
    draw: u32,
    flags: u32,
    op: u32,
    next_brood: u32,
    tile_rev: u32,
    shown: vec2<u32>,
    fresh: vec2<u32>,
    need: u32,
    gen: u32,
    prio: f32,
    next_rev: u32,
    answer: array<u32, 20>,
}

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

struct TerrainHeld {
    roots: u32,
    level: u32,
    old_roots: u32,
    old_level: u32,
}

// Mirrors `MaterialParams`: the base colour, then 128 bytes this pass does not read.
struct SurfelMaterial {
    base_color: vec4<f32>,
    rest: array<vec4<f32>, 8>,
}

@group(0) @binding(20) var<storage, read> materials: array<SurfelMaterial>;
@group(0) @binding(21) var<storage, read> terrain_nodes: array<TerrainNode>;
@group(0) @binding(22) var<storage, read> terrain_planets: array<TerrainPlanet>;
@group(0) @binding(23) var<storage, read> terrain_levels: array<TerrainLevel>;
@group(0) @binding(24) var<storage, read> terrain_held: array<TerrainHeld>;
@group(0) @binding(25) var<storage, read> terrain_templates: array<SurfelInstance>;
@group(0) @binding(26) var terrain_atlas: texture_3d<f32>;

const TERRAIN_NONE: u32 = 0xffffffffu;
const TERRAIN_LEVELS: u32 = 64u;
const TERRAIN_ALIVE: u32 = 1u;
const TERRAIN_PRESENT: u32 = 2u;
const TERRAIN_TILELESS: u32 = 8u;
// `TILE_SAMPLES`: a block's 16 voxels plus a border sample each side.
const TERRAIN_TILE: i32 = 18;
const TERRAIN_STEPS: u32 = 48u;
// A shadow only asks whether anything blocks: a coarser march.
const TERRAIN_SHADOW_STEPS: u32 = 24u;
// Closer than this, in voxels, is the surface.
const TERRAIN_HIT: f32 = 0.3;
// Farther than this, in voxels, a ray has left the surface it started on.
const TERRAIN_CLEAR: f32 = 1.0;
// The least step, in voxels, so a grazing ray still advances.
const TERRAIN_CREEP: f32 = 0.25;
// Off the surface a shadow ray starts, against hitting its own triangle.
const SURFEL_SHADOW_BIAS: f32 = 0.02;
// A hit on screen this close to the depth there, relative to the distance, is the drawn surface.
const SURFEL_SAME_SURFACE: f32 = 0.02;

struct TerrainHit {
    // Negative on a miss.
    t: f32,
    n: vec3<f32>,
    planet: u32,
    // A voxel there, in metres: how far a shadow ray starts off it.
    voxel: f32,
}

// A planet in the ray's frame: the world turned into planet space, `t` kept shared.
struct TerrainFrame {
    p: u32,
    // World into planet space, rotation over scale.
    inv: mat3x3<f32>,
    turn: mat3x3<f32>,
}

fn terrain_on() -> bool {
    return surfels.hardware.z > 0.0;
}

// Metres past the level's origin cell, in planet space.
fn terrain_rel(f: TerrainFrame, level: u32, w: vec3<f32>) -> vec3<f32> {
    return f.inv * w + terrain_levels[f.p * TERRAIN_LEVELS + level].origin_frac;
}

fn terrain_cell(f: TerrainFrame, level: u32, w: vec3<f32>) -> vec3<i32> {
    let row = terrain_levels[f.p * TERRAIN_LEVELS + level];
    return row.origin_cell + vec3<i32>(floor(terrain_rel(f, level, w) / row.side));
}

fn terrain_octant(c: vec3<i32>) -> u32 {
    let o = vec3<u32>(c & vec3<i32>(1));
    return o.x | (o.y << 1u) | (o.z << 2u);
}

// The committed leaf holding `w`, from the planet's roots down; NONE outside them.
fn terrain_leaf(f: TerrainFrame, w: vec3<f32>) -> u32 {
    let h = terrain_held[f.p];
    if h.roots == TERRAIN_NONE || h.level >= TERRAIN_LEVELS {
        return TERRAIN_NONE;
    }
    let top = terrain_cell(f, h.level, w);
    if any(top < vec3<i32>(-1)) || any(top > vec3<i32>(0)) {
        return TERRAIN_NONE;
    }
    return terrain_descend(f, h.roots * 8u + terrain_octant(top + vec3<i32>(1)), w);
}

fn terrain_descend(f: TerrainFrame, start: u32, w: vec3<f32>) -> u32 {
    let count = arrayLength(&terrain_nodes);
    var a = start;
    for (var guard = 0u; guard < TERRAIN_LEVELS; guard = guard + 1u) {
        if a >= count {
            return TERRAIN_NONE;
        }
        let b = terrain_nodes[a].brood;
        let level = terrain_nodes[a].tag & 0xffu;
        if b == TERRAIN_NONE || level == 0u {
            return a;
        }
        a = b * 8u + terrain_octant(terrain_cell(f, level - 1u, w));
    }
    return TERRAIN_NONE;
}

// The leaf holding `w`, from the last step's: a march stays in a block for several steps, so it
// climbs only to the nearest ancestor holding `w` instead of walking down from the roots.
fn terrain_find(f: TerrainFrame, last: u32, w: vec3<f32>) -> u32 {
    let count = arrayLength(&terrain_nodes);
    var a = last;
    for (var guard = 0u; guard < TERRAIN_LEVELS; guard = guard + 1u) {
        if a >= count {
            return terrain_leaf(f, w);
        }
        let level = terrain_nodes[a].tag & 0xffu;
        if all(terrain_cell(f, level, w) == terrain_nodes[a].cell) {
            return terrain_descend(f, a, w);
        }
        a = terrain_nodes[a].parent;
    }
    return terrain_leaf(f, w);
}

fn terrain_corner(slot: u32) -> vec3<i32> {
    let size = vec3<u32>(textureDimensions(terrain_atlas)) / u32(TERRAIN_TILE);
    let tiles = max(size, vec3<u32>(1u));
    let tile = vec3<u32>(slot % tiles.x, (slot / tiles.x) % tiles.y, slot / (tiles.x * tiles.y));
    return vec3<i32>(tile) * TERRAIN_TILE;
}

// The tile's distance in voxels at sample coordinate `u`, trilinear between its samples.
fn terrain_sample(corner: vec3<i32>, u: vec3<f32>) -> f32 {
    let c = clamp(u, vec3<f32>(0.0), vec3<f32>(f32(TERRAIN_TILE) - 1.001));
    let i = vec3<i32>(floor(c));
    let t = c - floor(c);
    let o = corner + i;
    let d00 = mix(textureLoad(terrain_atlas, o, 0).x, textureLoad(terrain_atlas, o + vec3<i32>(1, 0, 0), 0).x, t.x);
    let d10 = mix(textureLoad(terrain_atlas, o + vec3<i32>(0, 1, 0), 0).x, textureLoad(terrain_atlas, o + vec3<i32>(1, 1, 0), 0).x, t.x);
    let d01 = mix(textureLoad(terrain_atlas, o + vec3<i32>(0, 0, 1), 0).x, textureLoad(terrain_atlas, o + vec3<i32>(1, 0, 1), 0).x, t.x);
    let d11 = mix(textureLoad(terrain_atlas, o + vec3<i32>(0, 1, 1), 0).x, textureLoad(terrain_atlas, o + vec3<i32>(1, 1, 1), 0).x, t.x);
    return mix(mix(d00, d10, t.y), mix(d01, d11, t.y), t.z);
}

fn terrain_normal(corner: vec3<i32>, u: vec3<f32>) -> vec3<f32> {
    let e = vec2<f32>(0.5, 0.0);
    return vec3<f32>(
        terrain_sample(corner, u + e.xyy) - terrain_sample(corner, u - e.xyy),
        terrain_sample(corner, u + e.yxy) - terrain_sample(corner, u - e.yxy),
        terrain_sample(corner, u + e.yyx) - terrain_sample(corner, u - e.yyx),
    );
}

// Where the ray enters and leaves the planet's roots, a cube two root blocks wide about its
// centre; empty when `x > y`.
fn terrain_span(f: TerrainFrame, origin: vec3<f32>, dir: vec3<f32>) -> vec2<f32> {
    let h = terrain_held[f.p];
    let row = terrain_levels[f.p * TERRAIN_LEVELS + h.level];
    let o = f.inv * origin + row.origin_frac + vec3<f32>(row.origin_cell) * row.side;
    let d = f.inv * dir;
    let inv_d = 1.0 / d;
    let a = (vec3<f32>(-row.side) - o) * inv_d;
    let b = (vec3<f32>(row.side) - o) * inv_d;
    let lo = min(a, b);
    let hi = max(a, b);
    return vec2<f32>(max(max(lo.x, lo.y), lo.z), min(min(hi.x, hi.y), hi.z));
}

// One planet's march over `[t, end]`.
fn terrain_march(f: TerrainFrame, origin: vec3<f32>, dir: vec3<f32>, t0: f32, end: f32, steps: u32) -> TerrainHit {
    var miss = TerrainHit(-1.0, vec3<f32>(0.0), f.p, 0.0);
    // Planet metres a unit of `t` covers: the turn's scale, inverted.
    let pace = length(f.inv * dir);
    if !(pace > 0.0) {
        return miss;
    }
    var t = t0;
    // A ray leaving the surface it starts on hits only once it has been clear of it.
    var clear = false;
    var leaf = TERRAIN_NONE;
    for (var k = 0u; k < steps && t < end; k = k + 1u) {
        let w = origin + dir * t;
        leaf = terrain_find(f, leaf, w);
        if leaf == TERRAIN_NONE {
            return miss;
        }
        let node = terrain_nodes[leaf];
        let level = node.tag & 0xffu;
        let row = terrain_levels[f.p * TERRAIN_LEVELS + level];
        let rel = terrain_rel(f, level, w);
        let local = rel - floor(rel / row.side) * row.side;
        let empty = (node.flags & TERRAIN_PRESENT) == 0u || (node.flags & TERRAIN_TILELESS) != 0u
            || node.slot == TERRAIN_NONE;
        if empty {
            // No tile: nothing drawn there; leave the block.
            let d = f.inv * dir;
            let far = select(local, vec3<f32>(row.side) - local, d > vec3<f32>(0.0)) / max(abs(d), vec3<f32>(1e-12));
            t = t + min(min(far.x, far.y), far.z) + row.voxel * TERRAIN_CREEP / pace;
            continue;
        }
        let corner = terrain_corner(node.slot);
        let u = local / row.voxel + vec3<f32>(1.0);
        let d = terrain_sample(corner, u);
        if d < TERRAIN_HIT && clear {
            let n = f.turn * terrain_normal(corner, u);
            let len = length(n);
            return TerrainHit(t, select(-dir, n / len, len > 0.0), f.p, row.voxel / pace);
        }
        clear = clear || d > TERRAIN_CLEAR;
        t = t + max(d, TERRAIN_CREEP) * row.voxel / pace;
    }
    return miss;
}

// The nearest terrain the ray meets within `reach`, over every live planet.
fn terrain_trace(origin: vec3<f32>, dir: vec3<f32>, reach: f32, steps: u32) -> TerrainHit {
    var best = TerrainHit(-1.0, vec3<f32>(0.0), 0u, 0.0);
    if !terrain_on() {
        return best;
    }
    var end = reach;
    let count = min(arrayLength(&terrain_planets), arrayLength(&terrain_held));
    for (var p = 0u; p < count; p = p + 1u) {
        let planet = terrain_planets[p];
        if (planet.flags & TERRAIN_ALIVE) == 0u || terrain_held[p].level >= TERRAIN_LEVELS {
            continue;
        }
        let turn = mat3x3<f32>(planet.turn_x.xyz, planet.turn_y.xyz, planet.turn_z.xyz);
        let f = TerrainFrame(p, inverse3(turn), turn);
        let span = terrain_span(f, origin, dir);
        let enter = max(span.x, 0.0);
        let leave = min(span.y, end);
        if !(enter < leave) {
            continue;
        }
        let hit = terrain_march(f, origin, dir, enter, leave, steps);
        if hit.t >= 0.0 {
            best = hit;
            end = hit.t;
        }
    }
    return best;
}

// The sun on `p`, as far as the terrain is concerned.
fn terrain_sunlit(p: vec3<f32>) -> bool {
    return terrain_trace(p, -surfels.sun.xyz, surfels.hardware.y, TERRAIN_SHADOW_STEPS).t < 0.0;
}

// Whether the sun reaches a terrain hit: the surface faces it and no terrain on the way blocks it.
fn terrain_lit(hit: TerrainHit, p: vec3<f32>) -> bool {
    return surfels.sun.w > 0.0 && dot(hit.n, -surfels.sun.xyz) > 0.0
        && terrain_sunlit(p + hit.n * hit.voxel);
}

fn terrain_albedo(planet: u32) -> vec3<f32> {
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

// The shading's own radiance when `p` is the surface drawn under it.
fn drawn_at(p: vec3<f32>, dir: vec3<f32>) -> vec4<f32> {
    let uv = clip_uv(surfels.clip_from_world, p);
    if !in_frame(uv) {
        return vec4<f32>(0.0);
    }
    let pixel = min(vec2<u32>(uv.xy * vec2<f32>(surfels.size.xy)), surfels.size.xy - vec2<u32>(1u));
    let depth = textureLoad(depth_tex, vec2<i32>(pixel), 0);
    if !(depth > 0.0) {
        return vec4<f32>(0.0);
    }
    let surface = world_at(pixel, depth);
    let far = distance(p, surfels.eye.xyz);
    if !(abs(distance(surface, surfels.eye.xyz) - far) <= far * SURFEL_SAME_SURFACE) {
        return vec4<f32>(0.0);
    }
    return vec4<f32>(radiance_at(surface, dir), 1.0);
}

// An off-screen hit, lit by the surfels there (the bounce) and the sun when `sunlit` says it
// reaches, times its base colour.
fn hit_light(p: vec3<f32>, n_in: vec3<f32>, dir: vec3<f32>, albedo: vec3<f32>, sunlit: bool) -> vec3<f32> {
    let drawn = drawn_at(p, dir);
    if drawn.w > 0.0 {
        return drawn.rgb;
    }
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
    var e = sky_radiance(n);
    if g.weight > 0.0 {
        e = g.light / g.weight;
    }
    let lit = dot(n, -surfels.sun.xyz);
    if surfels.sun.w > 0.0 && lit > 0.0 && sunlit {
        e = e + surfels.sun_color.rgb * (lit / 3.14159265);
    }
    return min(max(albedo * e, vec3<f32>(0.0)), vec3<f32>(SURFEL_RADIANCE_CAP));
}

// Split Radiance Cascades' probe tables (#2202): sparse probes in a hash table a cascade, their
// cells in the turning space of the body they stand on. Ported from three.js PR 35349,
// RealtimeRadianceCascades.js (MIT, Copyright © 2010-2026 three.js authors); see NOTICE.
//
// A key is 7 bits a cell axis, 4 of level and 4 of body. A level spans under 128 cells around the
// eye, so the wrapped cell is unique in it and the slot's `keys` holds the whole one.

struct SplitBody {
    // xyz the centre, w how far its space reaches: twice the core's radius; 0 is no body.
    centre: vec4<f32>,
    // Its rotation, a quaternion.
    turn: vec4<f32>,
    // The eye in its space.
    eye: vec4<f32>,
}

struct SplitFrame {
    world_from_clip: mat4x4<f32>,
    eye: vec4<f32>,
    // xy the render size, z every table's entries, w every cascade's slots.
    size: vec4<u32>,
    // x the tick, y which half is this frame's, z frames a probe outlives its last use, w the
    // world's index in `bodies`.
    clock: vec4<u32>,
    // x the finest spacing, y the finest level's reach, both metres; z the blend between levels in
    // octaves, w the bias toward coarser levels.
    tune: vec4<f32>,
    // xy output pixels a render pixel, zw the output's size.
    paint: vec4<f32>,
    // x the debug view, y pixels between the points that read the probes, z where the maps start in
    // `merged`, w points a row.
    mode: vec4<u32>,
    // xy how many tiles, z how many cascades run, w a tile's side in pixels.
    tiles: vec4<u32>,
    // x the exposure the summed light is scaled by, y a bin's decay a frame, z the first interval in
    // spacings, w the weight the decay stops at.
    light: vec4<f32>,
    // Each cascade: x its slots, y its table's entries, z and w where both start.
    cascades: array<vec4<u32>, 4>,
    // Its light: x bins a probe, y where they start, z bins from pole to pole, w
    // where its merged light starts.
    bins: array<vec4<u32>, 4>,
    bodies: array<SplitBody, 16>,
}

const SPLIT_NONE: u32 = 0xffffffffu;
const SPLIT_CASCADES: u32 = 4u;
const SPLIT_LEVELS: i32 = 16;
const SPLIT_BODIES: u32 = 16u;
// Most entries an insert or a lookup walks; the tables are a quarter full at most.
const SPLIT_WALK: u32 = 64u;
// Bins a tile's rays may touch: a cascade's each, in its own ray's two levels and its bounce's one.
const SPLIT_RECORD: u32 = 12u;
// How far in front of its surface a cell is picked, in spacings: a wall on a cell's face would
// otherwise flip between two.
const SPLIT_LIFT: f32 = 0.25;
// Words of one half of `counters`: a count a cascade of each of these, then the tick.
const COUNT_PROBES: u32 = 0u;
const COUNT_ASKED: u32 = 4u;
const COUNT_FREED: u32 = 8u;
const COUNT_LOST: u32 = 12u;
const COUNT_TICK: u32 = 13u;
const COUNT_RAYS: u32 = 14u;
const COUNT_WORDS: u32 = 16u;

@group(0) @binding(0) var<uniform> split: SplitFrame;
// Two halves, this frame's and the last's.
@group(0) @binding(1) var<storage, read_write> counters: array<atomic<u32>>;
// Two halves of keys, and the slot of each.
@group(0) @binding(2) var<storage, read_write> table: array<atomic<u32>>;
@group(0) @binding(3) var<storage, read_write> slot_of: array<u32>;
// The slots without a probe, a stack of indices a cascade.
@group(0) @binding(4) var<storage, read_write> free_slots: array<u32>;
// The tick each slot last held a probe, the one it got it, and the last it may keep it unused.
@group(0) @binding(5) var<storage, read_write> alive: array<u32>;
@group(0) @binding(6) var<storage, read_write> born: array<u32>;
@group(0) @binding(7) var<storage, read_write> expiry: array<atomic<u32>>;
// xyz the whole cell, w the level and the body above it.
@group(0) @binding(8) var<storage, read_write> keys: array<vec4<i32>>;
@group(0) @binding(9) var depth_tex: texture_depth_2d;
@group(0) @binding(10) var color_out: texture_storage_2d<rgba8unorm, write>;
// Four words a bin, summed by this frame's rays: the light in fixed point, then how many rays and,
// in the high half, how many went past.
@group(0) @binding(11) var<storage, read_write> deposits: array<atomic<u32>>;
// Three words a bin: red and green, blue and the share that went past, the weight and its tick.
@group(0) @binding(12) var<storage, read_write> bins: array<u32>;
// The bins each tile's rays touched, then where its own hit, then the screen's points.
@group(0) @binding(13) var<storage, read_write> records: array<u32>;
// Three runs of a word a slot: the rays its tiles shoot, the rays it was given, and how many of its
// own have started.
@group(0) @binding(14) var<storage, read_write> ray_words: array<atomic<u32>>;
@group(0) @binding(17) var<storage, read_write> ray_offset: array<u32>;
@group(0) @binding(18) var<storage, read_write> quality: array<f32>;
// Half floats: each cascade's merged light, then the finest probes' octahedral maps.
@group(0) @binding(30) var<storage, read_write> merged: array<vec2<u32>>;
@group(0) @binding(31) var light_out: texture_storage_2d<rgba16float, write>;

fn world_at(pixel: vec2<u32>, depth: f32) -> vec3<f32> {
    let uv = (vec2<f32>(pixel) + vec2<f32>(0.5)) / vec2<f32>(split.size.xy);
    let hom = split.world_from_clip * vec4<f32>(uv.x * 2.0 - 1.0, 1.0 - uv.y * 2.0, depth, 1.0);
    if abs(hom.w) < 1e-12 {
        return vec3<f32>(1e30);
    }
    return hom.xyz / hom.w;
}

// The surface's normal toward the eye, from the smaller difference a side so an edge stays out.
fn depth_normal(pixel: vec2<u32>, world: vec3<f32>) -> vec3<f32> {
    let top = split.size.xy - vec2<u32>(1u);
    let r = min(pixel + vec2<u32>(1u, 0u), top);
    let l = vec2<u32>(max(pixel.x, 1u) - 1u, pixel.y);
    let d = min(pixel + vec2<u32>(0u, 1u), top);
    let u = vec2<u32>(pixel.x, max(pixel.y, 1u) - 1u);
    let dr = world_at(r, textureLoad(depth_tex, vec2<i32>(r), 0)) - world;
    let dl = world - world_at(l, textureLoad(depth_tex, vec2<i32>(l), 0));
    let dd = world_at(d, textureLoad(depth_tex, vec2<i32>(d), 0)) - world;
    let du = world - world_at(u, textureLoad(depth_tex, vec2<i32>(u), 0));
    // On the screen's border one side is the pixel itself: a zero difference is no slope.
    let dx = select(dl, dr, pixel.x == 0u || (r.x != pixel.x && dot(dr, dr) < dot(dl, dl)));
    let dy = select(du, dd, pixel.y == 0u || (d.y != pixel.y && dot(dd, dd) < dot(du, du)));
    let toward = split.eye.xyz - world;
    let n = cross(dx, dy);
    if !(dot(n, n) > 1e-20) {
        return normalize(toward);
    }
    let unit = normalize(n);
    return select(-unit, unit, dot(unit, toward) >= 0.0);
}

fn unturn(q: vec4<f32>, v: vec3<f32>) -> vec3<f32> {
    return v + 2.0 * cross(-q.xyz, cross(-q.xyz, v) + q.w * v);
}

// The body whose space holds a point: the one with the nearest ground among those in reach, else
// the world. By position alone, so a pixel, a ray's hit and a building agree.
fn body_at(p: vec3<f32>) -> u32 {
    var best = split.clock.w;
    var nearest = 1e30;
    for (var i = 0u; i < SPLIT_BODIES; i = i + 1u) {
        let c = split.bodies[i].centre;
        if !(c.w > 0.0) {
            continue;
        }
        let away = distance(p, c.xyz);
        let gap = away - c.w * 0.5;
        if away < c.w && gap < nearest {
            nearest = gap;
            best = i;
        }
    }
    return best;
}

fn body_stands(body: u32) -> bool {
    return body == split.clock.w || split.bodies[body].centre.w > 0.0;
}

// A point's levels: the finer one, and how much of its light the next one gives.
struct Lod {
    level: i32,
    coarse: f32,
}

fn lod_at(local: vec3<f32>, body: u32) -> Lod {
    let off = abs(local - split.bodies[body].eye.xyz);
    let away = max(off.x, max(off.y, off.z));
    let octave = log2(max(away / split.tune.y, 1e-6)) + split.tune.w;
    let level = i32(ceil(max(octave, 0.0)));
    if level >= SPLIT_LEVELS {
        return Lod(-1, 0.0);
    }
    let coarse = saturate(1.0 - (f32(level) - octave) / split.tune.z);
    return Lod(level, select(coarse, 0.0, level + 1 >= SPLIT_LEVELS));
}

// Which of the two levels a ray belongs to: the one that gives most of the light.
fn main_level(lod: Lod) -> u32 {
    return select(0u, 1u, lod.coarse > 0.5);
}

fn cell_spacing(level: i32, n: u32) -> f32 {
    return split.tune.x * exp2(f32(level) + f32(n));
}

fn key_of(cell: vec3<i32>, level: i32, body: u32) -> u32 {
    let c = vec3<u32>(cell) & vec3<u32>(127u);
    return c.x | (c.y << 7u) | (c.z << 14u) | (u32(level) << 21u) | (body << 25u);
}

fn eye_cell(level: i32, body: u32, n: u32) -> vec3<i32> {
    return vec3<i32>(floor(split.bodies[body].eye.xyz / cell_spacing(level, n)));
}

// The cell a key names: the one nearest the eye's with its wrapped coordinates.
fn whole_key(key: u32, n: u32) -> vec4<i32> {
    let level = i32((key >> 21u) & 15u);
    let body = (key >> 25u) & 15u;
    let wrapped = vec3<i32>(vec3<u32>(key, key >> 7u, key >> 14u) & vec3<u32>(127u));
    let eye = eye_cell(level, body, n);
    let delta = ((wrapped - eye + vec3<i32>(64)) & vec3<i32>(127)) - vec3<i32>(64);
    return vec4<i32>(eye + delta, level | i32(body << 4u));
}

// Where a surface asks for probes.
struct Spot {
    local: vec3<f32>,
    normal: vec3<f32>,
    body: u32,
    lod: Lod,
}

fn spot_at(world: vec3<f32>, normal: vec3<f32>) -> Spot {
    let body = body_at(world);
    let turn = split.bodies[body].turn;
    let local = unturn(turn, world - split.bodies[body].centre.xyz);
    return Spot(local, unturn(turn, normal), body, lod_at(local, body));
}

// The c0 cell a spot has in a level, and its key.
fn spot_cell(spot: Spot, level: i32) -> vec3<i32> {
    let spacing = cell_spacing(level, 0u);
    let lifted = spot.local + spot.normal * (spacing * SPLIT_LIFT);
    return vec3<i32>(floor(lifted / spacing));
}

fn spot_key(spot: Spot, level: i32) -> u32 {
    return key_of(spot_cell(spot, level), level, spot.body);
}

// The keys of a spot's two levels, SPLIT_NONE for one that lights none of it.
fn spot_keys(spot: Spot) -> vec2<u32> {
    var out = vec2<u32>(SPLIT_NONE);
    if spot.lod.level < 0 {
        return out;
    }
    if spot.lod.coarse < 1.0 {
        out.x = spot_key(spot, spot.lod.level);
    }
    if spot.lod.coarse > 0.0 {
        out.y = spot_key(spot, spot.lod.level + 1);
    }
    return out;
}

fn mix_key(key: u32) -> u32 {
    var h = key;
    h = (h ^ (h >> 16u)) * 0x85ebca6bu;
    h = (h ^ (h >> 13u)) * 0xc2b2ae35u;
    return h ^ (h >> 16u);
}

fn counter_at(word: u32) -> u32 {
    return split.clock.y * COUNT_WORDS + word;
}

fn last_counter(word: u32) -> u32 {
    return (1u - split.clock.y) * COUNT_WORDS + word;
}

// Lock-free: an insert that meets a larger key takes its entry and carries that key on.
fn insert_key(n: u32, key: u32) {
    let c = split.cascades[n];
    let base = split.clock.y * split.size.z + c.z;
    var item = key;
    var at = mix_key(item) & (c.y - 1u);
    for (var i = 0u; i < SPLIT_WALK; i = i + 1u) {
        let seen = atomicMin(&table[base + at], item);
        if seen == SPLIT_NONE || seen == item {
            return;
        }
        item = max(item, seen);
        at = (at + 1u) & (c.y - 1u);
    }
    atomicAdd(&counters[counter_at(COUNT_LOST)], 1u);
}

// A key's slot in one half of a cascade's table, counted from the cascade's first.
fn find_slot(n: u32, key: u32, half: u32) -> u32 {
    let c = split.cascades[n];
    let base = half * split.size.z + c.z;
    var at = mix_key(key) & (c.y - 1u);
    for (var i = 0u; i < SPLIT_WALK; i = i + 1u) {
        let seen = atomicLoad(&table[base + at]);
        if seen == key {
            return slot_of[base + at];
        }
        if seen == SPLIT_NONE {
            return SPLIT_NONE;
        }
        at = (at + 1u) & (c.y - 1u);
    }
    return SPLIT_NONE;
}

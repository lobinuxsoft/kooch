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
    // The eye in its space, which counts from a place near it (`ANCHOR` in `gi/split/bodies.rs`).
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
    // x the debug view, y pixels between the points that read the probes, z the most extra rays a
    // frame, w points a row.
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
    // x where the bins' weights start in `bins`, y where the lit bits do in `ray_words`, z one past
    // the last body's index.
    parts: vec4<u32>,
    bodies: array<SplitBody, 16>,
}

struct Lamp {
    // xyz its place, w its range.
    place: vec4<f32>,
    // rgb candela, w the cone's offset: 1 for a point, whose axis is zero.
    color: vec4<f32>,
    // xyz where a spot points times the cone's scale, w the emitting sphere's radius.
    axis: vec4<f32>,
}

// What the shared ray shaders read of a frame, under the name they read it by.
struct RayFrame {
    sky: array<vec4<f32>, 4>,
    // xyz where the sun's light travels, w 1 with a sun; then its colour times its intensity.
    sun: vec4<f32>,
    sun_color: vec4<f32>,
    // y how far a ray looks, z 1 with a terrain, w 1 with shadow pages.
    hardware: vec4<f32>,
    // The nearest body: xyz its centre, w its radius.
    body: vec4<f32>,
    // x how many lamps, y how many hits share a bounce ray a frame, 0 for no bounce.
    lamps_at: vec4<u32>,
    lamps: array<Lamp, 64>,
}

// Which cascade a pass runs for, and the next coarser one, itself for the last.
override CASCADE: u32 = 0u;
override WIDER: u32 = min(CASCADE + 1u, SPLIT_CASCADES - 1u);

const SPLIT_NONE: u32 = 0xffffffffu;
const SPLIT_CASCADES: u32 = 4u;
const SPLIT_LEVELS: i32 = 16;
// Most entries an insert or a lookup walks; the tables are a quarter full at most.
const SPLIT_WALK: u32 = 64u;
// Bins a tile's rays may touch: a cascade's each, in its own ray's two levels and its bounce's one.
const SPLIT_RECORD: u32 = 12u;
// How far in front of its surface a cell is picked, in spacings: a wall on a cell's face would
// otherwise flip between two.
const SPLIT_LIFT: f32 = 0.25;
// Slots a dispatch lays along x: one workgroup a slot would pass its limit in a row.
const SLOT_ROW: u32 = 256u;
// Words of one half of `counters`: a count a cascade of each of these, then the tick.
const COUNT_PROBES: u32 = 0u;
const COUNT_ASKED: u32 = 4u;
const COUNT_FREED: u32 = 8u;
const COUNT_LOST: u32 = 12u;
const COUNT_TICK: u32 = 13u;
const COUNT_RAYS: u32 = 14u;
// The extra rays new probes would take, and those they got.
const COUNT_WANTED: u32 = 15u;
const COUNT_EXTRA: u32 = 16u;
const COUNT_WORDS: u32 = 20u;

@group(0) @binding(0) var<uniform> split: SplitFrame;
// Two halves, this frame's and the last's.
@group(0) @binding(1) var<storage, read_write> counters: array<atomic<u32>>;
// The slot of each entry of `table`, which `gi_split_table.wgsl` and `gi_split_find.wgsl` declare.
@group(0) @binding(3) var<storage, read_write> slot_of: array<u32>;
// Two runs of a word a slot: a stack of each cascade's slots without a probe, then a list of those
// with one.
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
// Two words a bin: red and green, blue and the share that went past. Then one more a bin: the weight
// and its tick, which only the rays' passes read.
@group(0) @binding(12) var<storage, read_write> bins: array<u32>;
// The bins each tile's rays touched, then where its own hit, then the screen's points, then the tile
// of each extra ray and the bins it touched.
@group(0) @binding(13) var<storage, read_write> records: array<u32>;
// Three runs of a word a slot: the rays its tiles shoot, the rays it was given, and how many of its
// own have started. Then a bit a bin: whether a ray lit it since its probe was born.
@group(0) @binding(14) var<storage, read_write> ray_words: array<atomic<u32>>;
// `gi_split_normals.wgsl`'s, octahedral.
@group(0) @binding(32) var normals: texture_2d<u32>;
@group(0) @binding(16) var<uniform> ray_frame: RayFrame;
@group(0) @binding(17) var<storage, read_write> ray_offset: array<u32>;
@group(0) @binding(18) var<storage, read_write> quality: array<f32>;
// Half floats: each coarser cascade's merged light.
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

// The interpolated vertex normal, as the shading has it: a triangle's flat one shows every facet
// wherever this light is all there is.
fn surface_normal(pixel: vec2<u32>) -> vec3<f32> {
    return octa_decode(unpack2x16unorm(textureLoad(normals, vec2<i32>(pixel), 0).x));
}

fn unturn(q: vec4<f32>, v: vec3<f32>) -> vec3<f32> {
    return v + 2.0 * cross(-q.xyz, cross(-q.xyz, v) + q.w * v);
}

// The body whose space holds a point: the one with the nearest ground among those in reach, else
// the world. By position alone, so a pixel, a ray's hit and a building agree.
fn body_at(p: vec3<f32>) -> u32 {
    var best = split.clock.w;
    var nearest = 1e30;
    for (var i = 0u; i < split.parts.z; i = i + 1u) {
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
    // From the eye and never the centre, which is too far for an f32 on a planet.
    let local = split.bodies[body].eye.xyz + unturn(turn, world - split.eye.xyz);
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

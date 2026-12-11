// gi_surfels.wgsl — the GIBS surfel pool (#2149). Surfels spawn where the depth is least covered,
// retire when unseen, and sit in per-tile lists rebuilt every frame by counting sort. Free slots are
// an index stack under one atomic: nothing links one slot to another (#2114, #2130).

struct SurfelFrame {
    clip_from_world: mat4x4<f32>,
    world_from_clip: mat4x4<f32>,
    // xyz the eye, w the world size of one pixel one metre away.
    eye: vec4<f32>,
    // xy the render size, zw the tile grid.
    size: vec4<u32>,
    // x capacity, y list capacity, z frame, w frames a surfel may go unseen.
    life: vec4<u32>,
    // x the spawn radius in pixels, y the exposure, z how far a ray marches in metres.
    tune: vec4<f32>,
    // xy output pixels per render pixel, zw the output size.
    paint: vec4<f32>,
    // The sky a missed ray sees, as `inti_ambient`'s: rgb up, then rgb down, intensity folded in.
    sky: vec4<f32>,
    ground: vec4<f32>,
    // x the debug paint (0 off, 1 surfels, 2 irradiance), y rays per surfel a frame.
    mode: vec4<u32>,
}

const SURFEL_TILE: u32 = 16u;
const SURFEL_GROUP: u32 = 64u;
// Widest footprint, in tiles, a surfel is listed over; a wider one is retired and respawned smaller.
const SURFEL_SPAN: u32 = 8u;
// How far past its radius a surfel's light spreads (#2151): listed over this, so a pixel blends
// every surfel whose spread reaches it and no disc edge shows.
const SURFEL_REACH: f32 = 2.0;
// A tile reads at most this many of its surfels: the workgroup's shared copy.
const SURFEL_LISTED: u32 = 256u;
const SURFEL_SPAWN_BELOW: f32 = 0.5;
// Out of 256: a quarter of the starved tiles spawn each frame, so neighbours do not spawn together
// on their shared edge.
const SURFEL_CHANCE: u32 = 64u;
const SURFEL_NO_KEY: u32 = 0xffffffffu;

const STATE_HEAD: u32 = 0u;
const STATE_ALIVE: u32 = 1u;
const STATE_SPAWNED: u32 = 2u;
const STATE_RETIRED: u32 = 3u;
const STATE_DROPPED: u32 = 4u;

@group(0) @binding(0) var<uniform> surfels: SurfelFrame;
@group(0) @binding(1) var<storage, read_write> place: array<vec4<f32>>;
// x the octahedral normal, y the frame it spawned (0 = free slot), z the frame it was last seen,
// w the frames of rays it has averaged (low byte, capped) and its relative variance (high f16).
@group(0) @binding(2) var<storage, read_write> surfel_meta: array<vec4<u32>>;
@group(0) @binding(3) var<storage, read_write> free_stack: array<u32>;
@group(0) @binding(4) var<storage, read_write> state: array<atomic<i32>>;
// [0, n) each tile's count, then its cursor; [n, 2n] each tile's first item.
@group(0) @binding(5) var<storage, read_write> tiles: array<atomic<u32>>;
@group(0) @binding(6) var<storage, read_write> items: array<u32>;
// Three entries a slot, one per colour channel: the incoming radiance's mean and its mean times the
// direction, as four f16 (see `gi_trace`).
@group(0) @binding(7) var<storage, read_write> sh: array<vec2<u32>>;
@group(0) @binding(8) var depth_tex: texture_depth_2d;
@group(0) @binding(9) var color_out: texture_storage_2d<rgba8unorm, write>;
// This frame's linear radiance: the rays run after the shading, since the raster clears it.
@group(0) @binding(10) var radiance_tex: texture_2d<f32>;
// What the shading's ambient reads: irradiance over π, alpha the coverage.
@group(0) @binding(11) var irradiance_out: texture_storage_2d<rgba16float, write>;

fn tile_total() -> u32 {
    return surfels.size.z * surfels.size.w;
}

fn surfel_hash(x: u32) -> u32 {
    var h = x * 747796405u + 2891336453u;
    h = ((h >> ((h >> 28u) + 4u)) ^ h) * 277803737u;
    return (h >> 22u) ^ h;
}

fn world_at(pixel: vec2<u32>, depth: f32) -> vec3<f32> {
    let uv = (vec2<f32>(pixel) + vec2<f32>(0.5)) / vec2<f32>(surfels.size.xy);
    let hom = surfels.world_from_clip * vec4<f32>(uv.x * 2.0 - 1.0, 1.0 - uv.y * 2.0, depth, 1.0);
    if abs(hom.w) < 1e-12 {
        return vec3<f32>(1e30);
    }
    return hom.xyz / hom.w;
}

fn oct_pack(n: vec3<f32>) -> u32 {
    var p = n.xy / max(abs(n.x) + abs(n.y) + abs(n.z), 1e-12);
    if n.z < 0.0 {
        p = (vec2<f32>(1.0) - abs(p.yx)) * select(vec2<f32>(-1.0), vec2<f32>(1.0), p >= vec2<f32>(0.0));
    }
    return pack2x16snorm(p);
}

fn oct_unpack(packed: u32) -> vec3<f32> {
    let p = unpack2x16snorm(packed);
    var n = vec3<f32>(p, 1.0 - abs(p.x) - abs(p.y));
    let fold = max(-n.z, 0.0);
    n.x = n.x + select(fold, -fold, n.x >= 0.0);
    n.y = n.y + select(fold, -fold, n.y >= 0.0);
    return normalize(n);
}

// The tiles a surfel's screen square covers, `lo` to `hi` exclusive; empty when it is behind the
// eye, off screen, or wider than `SURFEL_SPAN`.
struct Footprint {
    lo: vec2<u32>,
    hi: vec2<u32>,
    center: vec2<f32>,
    pixels: f32,
    front: bool,
}

fn footprint(p: vec4<f32>) -> Footprint {
    var out = Footprint(vec2<u32>(0u), vec2<u32>(0u), vec2<f32>(-1.0), 0.0, false);
    let clip = surfels.clip_from_world * vec4<f32>(p.xyz, 1.0);
    if clip.w <= 1e-4 {
        return out;
    }
    let size = vec2<f32>(surfels.size.xy);
    let ndc = clip.xy / clip.w;
    out.center = vec2<f32>(ndc.x * 0.5 + 0.5, 0.5 - ndc.y * 0.5) * size;
    out.pixels = p.w / (clip.w * max(surfels.eye.w, 1e-9));
    out.front = true;
    let grid = vec2<f32>(surfels.size.zw);
    let spread = out.pixels * SURFEL_REACH;
    let lo = clamp(floor((out.center - spread) / f32(SURFEL_TILE)), vec2<f32>(0.0), grid);
    let hi = clamp(floor((out.center + spread) / f32(SURFEL_TILE)) + 1.0, vec2<f32>(0.0), grid);
    if any(hi - lo > vec2<f32>(f32(SURFEL_SPAN + 1u))) {
        return out;
    }
    out.lo = vec2<u32>(lo);
    out.hi = vec2<u32>(hi);
    return out;
}

fn on_screen(center: vec2<f32>) -> bool {
    return all(center >= vec2<f32>(0.0)) && all(center < vec2<f32>(surfels.size.xy));
}

// The whole pool back to free: the stack holds every slot once, which is the ledger's start.
@compute @workgroup_size(SURFEL_GROUP)
fn gi_reset(@builtin(global_invocation_id) id: vec3<u32>) {
    let slot = id.x;
    if slot >= surfels.life.x {
        return;
    }
    surfel_meta[slot] = vec4<u32>(0u);
    free_stack[slot] = surfels.life.x - 1u - slot;
    if slot == 0u {
        atomicStore(&state[STATE_HEAD], i32(surfels.life.x));
    }
}

// The tile counts and this frame's counters back to zero.
@compute @workgroup_size(SURFEL_GROUP)
fn gi_clear(@builtin(global_invocation_id) id: vec3<u32>) {
    if id.x < tile_total() {
        atomicStore(&tiles[id.x], 0u);
    }
    if id.x >= STATE_ALIVE && id.x <= STATE_DROPPED {
        atomicStore(&state[id.x], 0);
    }
}

// Per slot: seen this frame, retired, or counted into the tiles it covers.
@compute @workgroup_size(SURFEL_GROUP)
fn gi_survey(@builtin(global_invocation_id) id: vec3<u32>) {
    let slot = id.x;
    if slot >= surfels.life.x {
        return;
    }
    let life = surfel_meta[slot];
    if life.y == 0u {
        return;
    }
    let p = place[slot];
    let f = footprint(p);
    var seen = life.z;
    var visible = false;
    if f.front && on_screen(f.center) {
        let pixel = vec2<u32>(f.center);
        let depth = textureLoad(depth_tex, vec2<i32>(pixel), 0);
        visible = depth > 0.0 && distance(world_at(pixel, depth), p.xyz) < p.w;
    }
    if visible {
        seen = surfels.life.z;
    }
    // Sized for the distance it spawned at: once the camera moves far off either way it is
    // respawned at the right size rather than kept.
    let shrunk = visible && f.pixels < surfels.tune.x * 0.25;
    let grown = visible && f.pixels * SURFEL_REACH > f32(SURFEL_SPAN * SURFEL_TILE) * 0.5;
    if surfels.life.z - seen > surfels.life.w || shrunk || grown {
        surfel_meta[slot] = vec4<u32>(0u);
        let top = u32(atomicAdd(&state[STATE_HEAD], 1));
        if top < arrayLength(&free_stack) {
            free_stack[top] = slot;
        }
        atomicAdd(&state[STATE_RETIRED], 1);
        return;
    }
    surfel_meta[slot].z = seen;
    atomicAdd(&state[STATE_ALIVE], 1);
    for (var y = f.lo.y; y < f.hi.y; y = y + 1u) {
        for (var x = f.lo.x; x < f.hi.x; x = x + 1u) {
            atomicAdd(&tiles[y * surfels.size.z + x], 1u);
        }
    }
}

var<workgroup> sums: array<u32, 256>;

// Counts to first items, one workgroup: each lane scans a run of tiles, the lanes scan each other.
@compute @workgroup_size(256)
fn gi_prefix(@builtin(local_invocation_index) lane: u32) {
    let n = tile_total();
    let run = (n + 255u) / 256u;
    let begin = min(lane * run, n);
    let end = min(begin + run, n);
    var own = 0u;
    for (var t = begin; t < end; t = t + 1u) {
        own = own + atomicLoad(&tiles[t]);
    }
    sums[lane] = own;
    workgroupBarrier();
    for (var gap = 1u; gap < 256u; gap = gap << 1u) {
        var left = 0u;
        if lane >= gap {
            left = sums[lane - gap];
        }
        workgroupBarrier();
        sums[lane] = sums[lane] + left;
        workgroupBarrier();
    }
    var first = sums[lane] - own;
    for (var t = begin; t < end; t = t + 1u) {
        let count = atomicLoad(&tiles[t]);
        atomicStore(&tiles[n + t], first);
        atomicStore(&tiles[t], 0u);
        first = first + count;
    }
    if lane == 255u {
        atomicStore(&tiles[2u * n], sums[255]);
    }
}

// Each survivor written into the tiles it was counted in; the count is now the cursor.
@compute @workgroup_size(SURFEL_GROUP)
fn gi_scatter(@builtin(global_invocation_id) id: vec3<u32>) {
    let slot = id.x;
    if slot >= surfels.life.x || surfel_meta[slot].y == 0u {
        return;
    }
    let f = footprint(place[slot]);
    let n = tile_total();
    for (var y = f.lo.y; y < f.hi.y; y = y + 1u) {
        for (var x = f.lo.x; x < f.hi.x; x = x + 1u) {
            let t = y * surfels.size.z + x;
            let at = atomicLoad(&tiles[n + t]) + atomicAdd(&tiles[t], 1u);
            if at < surfels.life.y {
                items[at] = slot;
            } else {
                atomicAdd(&state[STATE_DROPPED], 1);
            }
        }
    }
}

var<workgroup> near_place: array<vec4<f32>, SURFEL_LISTED>;
var<workgroup> near_meta: array<vec4<u32>, SURFEL_LISTED>;
var<workgroup> near_slot: array<u32, SURFEL_LISTED>;
var<workgroup> near_sh: array<vec4<u32>, SURFEL_LISTED>;
var<workgroup> near_blue: array<vec2<u32>, SURFEL_LISTED>;
var<workgroup> best: atomic<u32>;

// Copies a tile's list into the workgroup; returns how many it holds.
fn load_tile(tile: u32, lane: u32) -> u32 {
    let n = tile_total();
    let first = atomicLoad(&tiles[n + tile]);
    let last = min(first + atomicLoad(&tiles[tile]), surfels.life.y);
    let listed = min(select(0u, last - first, last > first), SURFEL_LISTED);
    if lane < listed {
        let slot = items[first + lane];
        near_place[lane] = place[slot];
        near_meta[lane] = surfel_meta[slot];
        near_slot[lane] = slot;
        near_sh[lane] = vec4<u32>(sh[slot * 3u], sh[slot * 3u + 1u]);
        near_blue[lane] = sh[slot * 3u + 2u];
    }
    if lane == 0u {
        atomicStore(&best, SURFEL_NO_KEY);
    }
    workgroupBarrier();
    return listed;
}

// How much of surfel `i`'s disc covers `world`: flat to 0.6 of the radius, then down to its rim. The
// plane test keeps a wall's surfel off the floor it meets.
fn surfel_weight(i: u32, world: vec3<f32>) -> f32 {
    let s = near_place[i];
    let d = world - s.xyz;
    if abs(dot(d, oct_unpack(near_meta[i].x))) > s.w * 0.5 {
        return 0.0;
    }
    return 1.0 - smoothstep(0.6, 1.0, length(d) / s.w);
}

// How much of surfel `i`'s light reaches `world`: a gaussian out to `SURFEL_REACH` radii, lowered
// to meet zero there, so neighbours blend instead of showing their rims.
fn surfel_spread(i: u32, world: vec3<f32>) -> f32 {
    let s = near_place[i];
    let d = world - s.xyz;
    if abs(dot(d, oct_unpack(near_meta[i].x))) > s.w {
        return 0.0;
    }
    let x = length(d) / s.w;
    let edge = exp(-SURFEL_REACH * SURFEL_REACH);
    return max(exp(-x * x) - edge, 0.0) / (1.0 - edge);
}

// The normal of the depth at `pixel`, from whichever neighbour on each axis is nearer: the far one
// across a silhouette would tilt it.
fn depth_normal(pixel: vec2<u32>, world: vec3<f32>) -> vec3<f32> {
    let top = surfels.size.xy - vec2<u32>(1u);
    let r = min(pixel + vec2<u32>(1u, 0u), top);
    let l = vec2<u32>(max(pixel.x, 1u) - 1u, pixel.y);
    let d = min(pixel + vec2<u32>(0u, 1u), top);
    let u = vec2<u32>(pixel.x, max(pixel.y, 1u) - 1u);
    let dr = world_at(r, textureLoad(depth_tex, vec2<i32>(r), 0)) - world;
    let dl = world - world_at(l, textureLoad(depth_tex, vec2<i32>(l), 0));
    let dd = world_at(d, textureLoad(depth_tex, vec2<i32>(d), 0)) - world;
    let du = world - world_at(u, textureLoad(depth_tex, vec2<i32>(u), 0));
    let dx = select(dl, dr, dot(dr, dr) < dot(dl, dl));
    let dy = select(du, dd, dot(dd, dd) < dot(du, du));
    let toward = surfels.eye.xyz - world;
    var n = cross(dx, dy);
    if !(dot(n, n) > 1e-20) {
        return normalize(toward);
    }
    n = normalize(n);
    return select(-n, n, dot(n, toward) >= 0.0);
}

// One workgroup per tile: its least-covered pixel asks for a surfel, and pops a slot off the stack.
@compute @workgroup_size(SURFEL_TILE, SURFEL_TILE, 1)
fn gi_spawn(
    @builtin(workgroup_id) group: vec3<u32>,
    @builtin(local_invocation_id) local: vec3<u32>,
    @builtin(local_invocation_index) lane: u32,
) {
    let tile = group.y * surfels.size.z + group.x;
    let listed = load_tile(tile, lane);
    let pixel = group.xy * SURFEL_TILE + local.xy;
    var key = SURFEL_NO_KEY;
    var world = vec3<f32>(0.0);
    if all(pixel < surfels.size.xy) {
        let depth = textureLoad(depth_tex, vec2<i32>(pixel), 0);
        // Reversed-Z: zero is the sky, which never spawns.
        if depth > 0.0 {
            world = world_at(pixel, depth);
            var cover = 0.0;
            for (var i = 0u; i < listed; i = i + 1u) {
                cover = cover + surfel_weight(i, world);
            }
            // Coverage high, a random byte so ties do not all fall on the tile's corner, the lane
            // so the key is unique.
            let noise = surfel_hash(pixel.x + pixel.y * surfels.size.x + surfels.life.z * 7919u);
            key = (min(u32(cover * 1024.0), 0xffffu) << 16u) | ((noise & 0xffu) << 8u) | lane;
        }
    }
    atomicMin(&best, key);
    workgroupBarrier();
    if key == SURFEL_NO_KEY || key != atomicLoad(&best) {
        return;
    }
    if f32(key >> 16u) / 1024.0 >= SURFEL_SPAWN_BELOW {
        return;
    }
    if (surfel_hash(tile * 9781u + surfels.life.z) & 0xffu) >= SURFEL_CHANCE {
        return;
    }
    // Only pops in this pass, so a failed pop handing its count back cannot hand out a slot twice.
    let top = atomicSub(&state[STATE_HEAD], 1);
    if top <= 0 {
        atomicAdd(&state[STATE_HEAD], 1);
        return;
    }
    let slot = free_stack[u32(top - 1)];
    let radius = distance(world, surfels.eye.xyz) * surfels.eye.w * surfels.tune.x;
    place[slot] = vec4<f32>(world, radius);
    let born = max(surfels.life.z, 1u);
    surfel_meta[slot] = vec4<u32>(oct_pack(depth_normal(pixel, world)), born, surfels.life.z, 0u);
    atomicAdd(&state[STATE_SPAWNED], 1);
}

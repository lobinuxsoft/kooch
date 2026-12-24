// The split cascades' rays (#2202): one from a pixel of each tile, along its probe's own low
// discrepancy sequence. A ray leaves its light in the cascade whose interval holds the hit, and
// that it passed in the finer ones.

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

@group(0) @binding(16) var<uniform> ray_frame: RayFrame;

const R2_X: u32 = 3242174889u;
const R2_Y: u32 = 2447445413u;
// Fixed point of the summed light, and the most one ray brings: 512 of them fit a word.
const SPLIT_FIXED: f32 = 16384.0;
const SPLIT_BRIGHTEST: f32 = 500.0;
const SPLIT_BIN_RAYS: u32 = 512u;
// How far off its surface a ray starts, in spacings.
const SPLIT_RAY_LIFT: f32 = 0.05;

fn sky_radiance(dir: vec3<f32>) -> vec3<f32> {
    let s = ray_frame.sky;
    return max(s[0].rgb + s[1].rgb * dir.x + s[2].rgb * dir.y + s[3].rgb * dir.z, vec3<f32>(0.0));
}

fn turned(q: vec4<f32>, v: vec3<f32>) -> vec3<f32> {
    return v + 2.0 * cross(q.xyz, cross(q.xyz, v) + q.w * v);
}

// Adds this tile's ray to its probe, and keeps both its levels' probes alive.
@compute @workgroup_size(8, 8)
fn split_count(@builtin(global_invocation_id) id: vec3<u32>) {
    let own = tile_spot(id.xy);
    if !own.seen {
        return;
    }
    let both = spot_keys(own.spot);
    for (var i = 0u; i < 2u; i = i + 1u) {
        if both[i] == SPLIT_NONE {
            continue;
        }
        let slot = find_slot(0u, both[i], split.clock.y);
        if slot == SPLIT_NONE {
            continue;
        }
        atomicMax(&expiry[slot], split.clock.x + split.clock.z);
        if i == main_level(own.spot.lod) {
            atomicAdd(&ray_words[slot], 1u);
        }
    }
}

// The rays of a cascade's probes, added to the cells of the next that hold them.
@compute @workgroup_size(64)
fn split_count_up(@builtin(global_invocation_id) id: vec3<u32>) {
    let finer = split.cascades[CASCADE - 1u];
    if id.x >= finer.x || alive[finer.w + id.x] != split.clock.x {
        return;
    }
    let rays = atomicLoad(&ray_words[finer.w + id.x]);
    if rays == 0u {
        return;
    }
    let key = keys[finer.w + id.x];
    let up = key_of(key.xyz >> vec3<u32>(1u), key.w & 15, u32(key.w >> 4u));
    let slot = find_slot(CASCADE, up, split.clock.y);
    if slot != SPLIT_NONE {
        atomicAdd(&ray_words[split.cascades[CASCADE].w + slot], rays);
    }
}

// Every probe gets a contiguous run of one sequence, so its rays and its neighbours' spread over
// the coarse cell they share: the coarsest take theirs from a counter.
@compute @workgroup_size(64)
fn split_offset_top(@builtin(global_invocation_id) id: vec3<u32>) {
    let c = split.cascades[CASCADE];
    if id.x >= c.x || alive[c.w + id.x] != split.clock.x {
        return;
    }
    let rays = atomicLoad(&ray_words[c.w + id.x]);
    ray_offset[c.w + id.x] = atomicAdd(&counters[counter_at(COUNT_RAYS)], rays);
}

// A coarse probe's run, split among the eight finer cells inside it.
@compute @workgroup_size(64)
fn split_offset(@builtin(global_invocation_id) id: vec3<u32>) {
    let c = split.cascades[CASCADE];
    let finer = split.cascades[CASCADE - 1u];
    if id.x >= c.x || alive[c.w + id.x] != split.clock.x {
        return;
    }
    let key = keys[c.w + id.x];
    var offset = ray_offset[c.w + id.x];
    for (var i = 0u; i < 8u; i = i + 1u) {
        let corner = vec3<i32>(vec3<u32>(i, i >> 1u, i >> 2u) & vec3<u32>(1u));
        let down = key_of(key.xyz * 2 + corner, key.w & 15, u32(key.w >> 4u));
        let slot = find_slot(CASCADE - 1u, down, split.clock.y);
        if slot != SPLIT_NONE {
            ray_offset[finer.w + slot] = offset;
            offset = offset + atomicLoad(&ray_words[finer.w + slot]);
        }
    }
}

// Equal-area over the half turn in x; the caller flips it onto the surface's side.
fn line_direction(u: vec2<f32>) -> vec3<f32> {
    let phi = u.x * 3.14159265;
    let z = u.y * 2.0 - 1.0;
    let r = sqrt(max(1.0 - z * z, 0.0));
    return vec3<f32>(r * cos(phi), r * sin(phi), z);
}

fn bin_of(dir: vec3<f32>, n: u32) -> u32 {
    let theta = split.bins[n].z;
    let u = fract(atan2(dir.y, dir.x) / 6.28318531);
    let v = saturate(dir.z * 0.5 + 0.5);
    let i = min(u32(u * f32(2u * theta)), 2u * theta - 1u);
    let j = min(u32(v * f32(theta)), theta - 1u);
    return j * 2u * theta + i;
}

// One ray in a bin: its light, or that it went past. Returns the bin for the accumulation.
fn deposit(n: u32, slot: u32, dir: vec3<f32>, light: vec3<f32>, passed: bool) -> u32 {
    let bin = split.bins[n].y + slot * split.bins[n].x + bin_of(dir, n);
    atomicAdd(&ray_words[split.size.w + split.cascades[n].w + slot], 1u);
    let before = atomicAdd(&deposits[bin * 4u + 3u], select(1u, 0x10001u, passed));
    if !passed && (before & 0xffffu) < SPLIT_BIN_RAYS {
        let fixed = vec3<u32>(light * SPLIT_FIXED + vec3<f32>(0.5));
        for (var i = 0u; i < 3u; i = i + 1u) {
            if fixed[i] > 0u {
                atomicAdd(&deposits[bin * 4u + i], fixed[i]);
            }
        }
    }
    return bin;
}

// A direction of the sequence, on the surface's side.
fn side_direction(unit: vec2<f32>, normal: vec3<f32>) -> vec3<f32> {
    let dir = line_direction(unit);
    return select(dir, -dir, dot(dir, normal) < 0.0);
}

// A ray into a level's cascades: its light where the interval holds the hit, that it went past in
// the finer ones. Each interval is four times the one before; the last runs to the sky.
fn deposit_ray(spot: Spot, level: i32, dir: vec3<f32>, back: vec4<f32>, record: u32) {
    let light = min(max(back.rgb * split.light.x, vec3<f32>(0.0)), vec3<f32>(SPLIT_BRIGHTEST));
    let cell = spot_cell(spot, level);
    let first = cell_spacing(level, 0u) * split.light.z;
    let top = split.tiles.z - 1u;
    var holds = top;
    if back.w >= 0.0 {
        holds = min(u32(ceil(max(log2(max(back.w / first, 1e-6)) * 0.5, 0.0))), top);
    }
    for (var n = 0u; n <= holds; n = n + 1u) {
        let slot = find_slot(n, key_of(cell >> vec3<u32>(n), level, spot.body), split.clock.y);
        if slot != SPLIT_NONE {
            records[record + n] = deposit(n, slot, dir, light, n < holds);
        }
    }
}

@compute @workgroup_size(8, 8)
fn split_trace(@builtin(global_invocation_id) id: vec3<u32>) {
    if any(id.xy >= split.tiles.xy) {
        return;
    }
    let record = (id.y * split.tiles.x + id.x) * SPLIT_RECORD;
    for (var i = 0u; i < SPLIT_CASCADES * 2u; i = i + 1u) {
        records[record + i] = SPLIT_NONE;
    }
    let kept = hit_words(id.xy);
    records[kept + 3u] = 0u;
    let own = tile_spot(id.xy);
    if !own.seen {
        return;
    }
    let spot = own.spot;
    let level = spot.lod.level + i32(main_level(spot.lod));
    let home = find_slot(0u, spot_key(spot, level), split.clock.y);
    if home == SPLIT_NONE {
        return;
    }
    let turn = atomicAdd(&ray_words[split.size.w * 2u + home], 1u);
    let at = ray_offset[home] + turn;
    // The whole sequence shifts every frame, or each probe would repeat its directions.
    let shift = vec2<u32>(mix_key(split.clock.x), mix_key(split.clock.x ^ 0x5bd1e995u));
    let unit = vec2<f32>(vec2<u32>(at * R2_X, at * R2_Y) + shift) / 4294967296.0;
    let dir = side_direction(fract(unit), spot.normal);

    let origin = own.world + own.normal * (cell_spacing(level, 0u) * SPLIT_RAY_LIFT);
    let back = ray_light_to(origin, turned(split.bodies[spot.body].turn, dir), ray_frame.hardware.y);
    if back.w >= 0.0 {
        hit_store(kept, lit_spot);
    }
    if spot.lod.coarse < 1.0 {
        deposit_ray(spot, spot.lod.level, dir, back, record);
    }
    if spot.lod.coarse > 0.0 {
        deposit_ray(spot, spot.lod.level + 1, dir, back, record + SPLIT_CASCADES);
    }
}

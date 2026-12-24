// The split cascades' merge and gather (#2202), after three.js PR 35349: each cascade takes the
// light past its intervals from the coarser one, the finest is projected into octahedral maps, and
// the pixels read those of the 8 probes around them. All of it is a mean radiance over the cosine
// lobe, as the ambient's.

// Slots a dispatch lays along x: one workgroup a slot would pass its limit in a row.
const MERGE_ROW: u32 = 256u;
const MERGE_LANES: u32 = 64u;
const PROBE_BINS: u32 = 32u;
const MAP_SIDE: i32 = 6;
const MAP_TEXELS: u32 = 36u;
// Words of a point of the coarse screen grid, and how far off a pixel's plane one may lie, as a
// share of its distance to the eye.
const POINT_WORDS: u32 = 4u;
const POINT_GAP: f32 = 0.02;

fn light_read(at: u32) -> vec4<f32> {
    let packed = merged[at];
    return vec4<f32>(unpack2x16float(packed.x), unpack2x16float(packed.y));
}

fn light_write(at: u32, light: vec4<f32>) {
    let v = min(light, vec4<f32>(65000.0));
    merged[at] = vec2<u32>(pack2x16float(v.xy), pack2x16float(v.zw));
}

// Lights a merged probe holds: a coarse one's already averaged over the finer one's bins.
fn outputs_of(n: u32) -> u32 {
    return select(split.bins[n].x / 4u, split.bins[n].x, n == 0u);
}

var<workgroup> near_slots: array<u32, 8>;
var<workgroup> near_weights: array<f32, 8>;

// A coarser probe around this one: its cells lie a quarter and three quarters of a cell away.
fn find_near(slot: u32, lane: u32) {
    near_weights[lane] = 0.0;
    if CASCADE + 1u >= split.tiles.z {
        return;
    }
    let key = keys[split.cascades[CASCADE].w + slot];
    let corner = vec3<i32>((vec3<u32>(lane) >> vec3<u32>(0u, 1u, 2u)) & vec3<u32>(1u));
    let cell = ((key.xyz - vec3<i32>(1)) >> vec3<u32>(1u)) + corner;
    let near = find_slot(CASCADE + 1u, key_of(cell, key.w & 15, u32(key.w >> 4u)), split.clock.y);
    if near == SPLIT_NONE {
        return;
    }
    let low = vec3<f32>(key.xyz & vec3<i32>(1)) * 0.5 + vec3<f32>(0.25);
    let w = select(low, vec3<f32>(1.0) - low, corner == vec3<i32>(1));
    near_slots[lane] = near;
    near_weights[lane] = w.x * w.y * w.z * quality[split.cascades[CASCADE + 1u].w + near];
}

// One bin's light and, past its interval, what the coarser probes around see that way. w is 0 for
// a bin no ray lit.
fn bin_light(slot: u32, bin: u32) -> vec4<f32> {
    let held = bin_at(
        split.bins[CASCADE].y + slot * split.bins[CASCADE].x + bin,
        split.cascades[CASCADE].w + slot,
    );
    if !(held.weight > 0.0) {
        return vec4<f32>(0.0);
    }
    var sum = vec4<f32>(0.0);
    if held.past > 0.0 && CASCADE + 1u < split.tiles.z {
        let wide = outputs_of(CASCADE + 1u);
        for (var i = 0u; i < 8u; i = i + 1u) {
            if near_weights[i] > 0.0 {
                let far = light_read(split.bins[CASCADE + 1u].w + near_slots[i] * wide + bin);
                sum = sum + vec4<f32>(far.rgb, 1.0) * (far.w * near_weights[i]);
            }
        }
    }
    let beyond = select(vec3<f32>(0.0), sum.rgb / max(sum.w, 1e-20), sum.w > 0.0);
    return vec4<f32>(held.light + beyond * held.past, 1.0);
}

@compute @workgroup_size(64)
fn split_merge(
    @builtin(workgroup_id) group: vec3<u32>,
    @builtin(local_invocation_index) lane: u32,
) {
    let slot = group.y * MERGE_ROW + group.x;
    let c = split.cascades[CASCADE];
    let live = slot < c.x && alive[c.w + min(slot, c.x - 1u)] == split.clock.x;
    if live && lane < 8u {
        find_near(slot, lane);
    }
    workgroupBarrier();
    if !live {
        return;
    }
    let outputs = outputs_of(CASCADE);
    let theta = split.bins[CASCADE].z;
    for (var out = lane; out < outputs; out = out + MERGE_LANES) {
        var light = vec4<f32>(0.0);
        if CASCADE == 0u {
            light = bin_light(slot, out);
        } else {
            let column = (out % theta) * 2u;
            let row = (out / theta) * 2u;
            var sum = vec4<f32>(0.0);
            for (var i = 0u; i < 4u; i = i + 1u) {
                sum = sum + bin_light(slot, (row + (i >> 1u)) * 2u * theta + column + (i & 1u));
            }
            light = vec4<f32>(sum.rgb / max(sum.w, 1.0), min(sum.w, 1.0));
        }
        light_write(split.bins[CASCADE].w + slot * outputs + out, light);
    }
}

fn octa_encode(d: vec3<f32>) -> vec2<f32> {
    let n = d / max(abs(d.x) + abs(d.y) + abs(d.z), 1e-20);
    let signs = select(vec2<f32>(-1.0), vec2<f32>(1.0), n.xy >= vec2<f32>(0.0));
    let folded = select((vec2<f32>(1.0) - abs(n.yx)) * signs, n.xy, n.z >= 0.0);
    return folded * 0.5 + vec2<f32>(0.5);
}

fn octa_decode(uv: vec2<f32>) -> vec3<f32> {
    let v = uv * 2.0 - vec2<f32>(1.0);
    let z = 1.0 - abs(v.x) - abs(v.y);
    let signs = select(vec2<f32>(-1.0), vec2<f32>(1.0), v >= vec2<f32>(0.0));
    return normalize(vec3<f32>(select((vec2<f32>(1.0) - abs(v.yx)) * signs, v, z >= 0.0), z));
}

// A map's texel, one past an edge mirrored across it as the octahedron folds.
fn octa_texel(texel: vec2<i32>) -> u32 {
    let last = MAP_SIDE - 1;
    let outside = (texel < vec2<i32>(0)) | (texel > vec2<i32>(last));
    var t = texel;
    if all(outside) {
        t = select(vec2<i32>(0), vec2<i32>(last), texel < vec2<i32>(0));
    } else if outside.y {
        t = vec2<i32>(last - texel.x, clamp(texel.y, 0, last));
    } else if outside.x {
        t = vec2<i32>(clamp(texel.x, 0, last), last - texel.y);
    }
    return u32(t.y * MAP_SIDE + t.x);
}

var<workgroup> probe_lights: array<vec4<f32>, PROBE_BINS>;

// A finest probe's light through every direction a surface may face, a thread a texel.
@compute @workgroup_size(36)
fn split_map(
    @builtin(workgroup_id) group: vec3<u32>,
    @builtin(local_invocation_index) texel: u32,
) {
    let slot = group.y * MERGE_ROW + group.x;
    let live = slot < split.cascades[0].x
        && alive[min(slot, split.cascades[0].x - 1u)] == split.clock.x;
    if live && texel < PROBE_BINS {
        probe_lights[texel] = light_read(split.bins[0].w + slot * PROBE_BINS + texel);
    }
    workgroupBarrier();
    if !live {
        return;
    }
    let side = u32(MAP_SIDE);
    let uv = (vec2<f32>(f32(texel % side), f32(texel / side)) + vec2<f32>(0.5)) / f32(MAP_SIDE);
    let facing = octa_decode(uv);
    var sum = vec4<f32>(0.0);
    for (var b = 0u; b < PROBE_BINS; b = b + 1u) {
        let held = probe_lights[b];
        let w = max(dot(facing, bin_direction(b, 0u)), 0.0) * held.w;
        sum = sum + vec4<f32>(held.rgb, 1.0) * w;
    }
    // The mean and its weight apart: their product overflows a half under a bright sky.
    let light = vec4<f32>(sum.rgb / max(sum.w, 1e-5), sum.w);
    light_write(split.mode.z + slot * MAP_TEXELS + texel, light);
}

// The four texels of a map around a normal, and each one's share.
struct MapTaps {
    at: vec4<u32>,
    part: vec4<f32>,
}

fn map_taps(normal: vec3<f32>) -> MapTaps {
    let texel = octa_encode(normal) * f32(MAP_SIDE) - vec2<f32>(0.5);
    let base = vec2<i32>(floor(texel));
    let t = texel - vec2<f32>(base);
    let at = vec4<u32>(
        octa_texel(base),
        octa_texel(base + vec2<i32>(1, 0)),
        octa_texel(base + vec2<i32>(0, 1)),
        octa_texel(base + vec2<i32>(1, 1)),
    );
    let part = vec4<f32>((1.0 - t.x) * (1.0 - t.y), t.x * (1.0 - t.y), (1.0 - t.x) * t.y, t.x * t.y);
    return MapTaps(at, part);
}

// The light on a spot from the finest probes around it, in each of its levels. w is how much of the
// levels had any.
fn gather_light(spot: Spot) -> vec4<f32> {
    if spot.lod.level < 0 {
        return vec4<f32>(0.0);
    }
    let taps = map_taps(spot.normal);
    var total = vec4<f32>(0.0);
    for (var l = 0; l < 2; l = l + 1) {
        let share = select(1.0 - spot.lod.coarse, spot.lod.coarse, l == 1);
        if !(share > 0.0) {
            continue;
        }
        let level = spot.lod.level + l;
        let spacing = cell_spacing(level, 0u);
        let grid = (spot.local + spot.normal * (spacing * SPLIT_LIFT)) / spacing - vec3<f32>(0.5);
        let low = vec3<i32>(floor(grid));
        let f = grid - vec3<f32>(low);
        var sum = vec4<f32>(0.0);
        for (var i = 0u; i < 8u; i = i + 1u) {
            let corner = vec3<i32>((vec3<u32>(i) >> vec3<u32>(0u, 1u, 2u)) & vec3<u32>(1u));
            let slot = find_slot(0u, key_of(low + corner, level, spot.body), split.clock.y);
            if slot == SPLIT_NONE {
                continue;
            }
            let w = select(vec3<f32>(1.0) - f, f, corner == vec3<i32>(1));
            let weight = w.x * w.y * w.z * quality[slot];
            for (var k = 0u; k < 4u; k = k + 1u) {
                let light = light_read(split.mode.z + slot * MAP_TEXELS + taps.at[k]);
                sum = sum + vec4<f32>(light.rgb, 1.0) * (light.w * taps.part[k] * weight);
            }
        }
        if sum.w > 0.0 {
            total = total + vec4<f32>(sum.rgb / sum.w, 1.0) * share;
        }
    }
    return vec4<f32>(total.rgb / max(total.w, 1e-5), total.w);
}

fn point_words(cell: vec2<u32>) -> u32 {
    return split.tiles.x * split.tiles.y * (SPLIT_RECORD + HIT_WORDS)
        + (cell.y * split.mode.w + cell.x) * POINT_WORDS;
}

fn point_pixel(cell: vec2<u32>) -> vec2<u32> {
    return min(cell * split.mode.y + vec2<u32>(split.mode.y / 2u), split.size.xy - vec2<u32>(1u));
}

fn point_grid() -> vec2<u32> {
    return (split.size.xy + vec2<u32>(split.mode.y - 1u)) / split.mode.y;
}

// The light of one pixel in `mode.y` each way, with the surface it was read for.
@compute @workgroup_size(8, 8)
fn split_points(@builtin(global_invocation_id) id: vec3<u32>) {
    if any(id.xy >= point_grid()) {
        return;
    }
    let pixel = point_pixel(id.xy);
    let depth = textureLoad(depth_tex, vec2<i32>(pixel), 0);
    var light = vec4<f32>(0.0);
    var normal = vec3<f32>(0.0, 0.0, 1.0);
    if depth > 0.0 {
        let world = world_at(pixel, depth);
        normal = depth_normal(pixel, world);
        light = gather_light(spot_at(world, normal));
    }
    let at = point_words(id.xy);
    records[at] = pack2x16float(light.rg);
    records[at + 1u] = pack2x16float(vec2<f32>(light.b, select(0.0, 1.0, light.w > 0.0)));
    records[at + 2u] = pack2x16unorm(octa_encode(normal));
    records[at + 3u] = bitcast<u32>(depth);
}

// Every pixel's light, from the four points around it that lie on its own surface; one unlike them
// all, on an edge or something thin, gathers its own.
@compute @workgroup_size(8, 8)
fn split_resolve(@builtin(global_invocation_id) id: vec3<u32>) {
    let pixel = id.xy;
    if any(pixel >= split.size.xy) {
        return;
    }
    let depth = textureLoad(depth_tex, vec2<i32>(pixel), 0);
    if depth <= 0.0 {
        textureStore(light_out, vec2<i32>(pixel), vec4<f32>(0.0));
        return;
    }
    let world = world_at(pixel, depth);
    let normal = depth_normal(pixel, world);
    var sum = vec4<f32>(0.0);
    var plain = vec4<f32>(0.0);
    if split.mode.y > 1u {
        let grid = (vec2<f32>(pixel) + vec2<f32>(0.5)) / f32(split.mode.y) - vec2<f32>(0.5);
        let low = vec2<i32>(floor(grid));
        let f = grid - vec2<f32>(low);
        let last = vec2<i32>(point_grid()) - vec2<i32>(1);
        let gap = max(distance(world, split.eye.xyz) * POINT_GAP, 1e-4);
        for (var i = 0; i < 4; i = i + 1) {
            let corner = vec2<i32>(i & 1, i >> 1u);
            let cell = vec2<u32>(clamp(low + corner, vec2<i32>(0), last));
            let at = point_words(cell);
            let rest = unpack2x16float(records[at + 1u]);
            if !(rest.y > 0.0) {
                continue;
            }
            let light = vec4<f32>(unpack2x16float(records[at]), rest.x, 1.0);
            let w = select(vec2<f32>(1.0) - f, f, corner == vec2<i32>(1));
            let there = world_at(point_pixel(cell), bitcast<f32>(records[at + 3u]));
            let faces = max(dot(normal, octa_decode(unpack2x16unorm(records[at + 2u]))), 0.0);
            let alike = exp(-abs(dot(normal, there - world)) / gap) * faces * faces * faces * faces;
            plain = plain + light * (w.x * w.y);
            sum = sum + light * (w.x * w.y * alike);
        }
    }
    if !(sum.w > 1e-3) {
        let own = gather_light(spot_at(world, normal));
        sum = select(plain, vec4<f32>(own.rgb, 1.0), own.w > 0.0);
    }
    let lit = select(0.0, 1.0, sum.w > 0.0);
    let light = min(sum.rgb / max(sum.w, 1e-5), vec3<f32>(65000.0));
    textureStore(light_out, vec2<i32>(pixel), vec4<f32>(light, lit));
}

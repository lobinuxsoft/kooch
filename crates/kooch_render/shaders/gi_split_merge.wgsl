// The split cascades' merge (#2202), after three.js PR 35349: each cascade takes the light past its
// intervals from the coarser one, and the finest's goes into octahedral maps. All of it is a mean
// radiance over the cosine lobe, as the ambient's.

@group(1) @binding(0) var maps_out: texture_storage_2d<rgba16float, write>;

const MERGE_LANES: u32 = 64u;
// The finest cascade's bins, `DIRECTIONS` from pole to pole.
const PROBE_ROWS: u32 = 4u;
const PROBE_BINS: u32 = 32u;
// What every bin's cosine adds up to, so a map's weight is about 1 where they are all lit.
const PROBE_LOBE: f32 = 8.0;

fn light_read(at: u32) -> vec4<f32> {
    let packed = merged[at];
    return vec4<f32>(unpack2x16float(packed.x), unpack2x16float(packed.y));
}

fn light_write(at: u32, light: vec4<f32>) {
    let v = min(light, vec4<f32>(65000.0));
    merged[at] = vec2<u32>(pack2x16float(v.xy), pack2x16float(v.zw));
}

// Lights a merged probe holds, already averaged over the finer one's bins.
fn outputs_of(n: u32) -> u32 {
    return split.bins[n].x / 4u;
}

var<workgroup> near_slots: array<u32, 8>;
var<workgroup> near_weights: array<f32, 8>;
// Which of the probe's bins hold light, a bit each.
var<workgroup> lit_bits: array<u32, MERGE_LANES>;

// What the group's lanes share of a probe: the eight coarser ones around it, whose cells lie a
// quarter and three quarters of a cell away, and its lit bits.
fn share_probe(slot: u32, lane: u32) {
    let words = split.bins[CASCADE].x / 32u;
    if lane < words {
        let first = split.parts.y + split.bins[CASCADE].y / 32u + slot * words;
        lit_bits[lane] = atomicLoad(&ray_words[first + lane]);
    }
    if lane >= 8u {
        return;
    }
    near_slots[lane] = 0u;
    near_weights[lane] = 0.0;
    if CASCADE + 1u >= split.tiles.z {
        return;
    }
    let key = keys[split.cascades[CASCADE].w + slot];
    let corner = vec3<i32>((vec3<u32>(lane) >> vec3<u32>(0u, 1u, 2u)) & vec3<u32>(1u));
    let cell = ((key.xyz - vec3<i32>(1)) >> vec3<u32>(1u)) + corner;
    let near = find_slot(WIDER, key_of(cell, key.w & 15, u32(key.w >> 4u)));
    if near == SPLIT_NONE {
        return;
    }
    let low = vec3<f32>(key.xyz & vec3<i32>(1)) * 0.5 + vec3<f32>(0.25);
    let w = select(low, vec3<f32>(1.0) - low, corner == vec3<i32>(1));
    near_slots[lane] = near;
    near_weights[lane] = w.x * w.y * w.z * quality[split.cascades[WIDER].w + near];
}

// One bin's light and, past its interval, what the coarser probes around see that way. w is 0 for
// a bin no ray lit.
fn bin_light(slot: u32, bin: u32) -> vec4<f32> {
    if ((lit_bits[bin >> 5u] >> (bin & 31u)) & 1u) == 0u {
        return vec4<f32>(0.0);
    }
    let held = bin_held(split.bins[CASCADE].y + slot * split.bins[CASCADE].x + bin);
    if !(held.past > 0.0) || CASCADE + 1u >= split.tiles.z {
        return vec4<f32>(held.light, 1.0);
    }
    var sum = vec4<f32>(0.0);
    // No branch on a missing one, so the eight loads go out together.
    for (var i = 0u; i < 8u; i = i + 1u) {
        let far = light_read(split.bins[WIDER].w + near_slots[i] * outputs_of(WIDER) + bin);
        sum = sum + vec4<f32>(far.rgb, 1.0) * (far.w * near_weights[i]);
    }
    return vec4<f32>(held.light + sum.rgb * (held.past / max(sum.w, 1e-20)), 1.0);
}

// A coarser cascade's light, four bins to an output.
@compute @workgroup_size(64)
fn split_merge(
    @builtin(workgroup_id) group: vec3<u32>,
    @builtin(local_invocation_index) lane: u32,
) {
    let slot = listed_slot(group);
    if slot != SPLIT_NONE {
        share_probe(slot, lane);
    }
    workgroupBarrier();
    if slot == SPLIT_NONE {
        return;
    }
    let outputs = outputs_of(CASCADE);
    let theta = split.bins[CASCADE].z;
    for (var out = lane; out < outputs; out = out + MERGE_LANES) {
        let column = (out % theta) * 2u;
        let row = (out / theta) * 2u;
        var sum = vec4<f32>(0.0);
        for (var i = 0u; i < 4u; i = i + 1u) {
            sum = sum + bin_light(slot, (row + (i >> 1u)) * 2u * theta + column + (i & 1u));
        }
        let light = vec4<f32>(sum.rgb / max(sum.w, 1.0), min(sum.w, 1.0));
        light_write(split.bins[CASCADE].w + slot * outputs + out, light);
    }
}

// A map's texel, one past an edge mirrored across it as the octahedron folds.
fn octa_texel(texel: vec2<i32>) -> vec2<i32> {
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
    return t;
}

fn probe_direction(bin: u32) -> vec3<f32> {
    let phi = (f32(bin % (2u * PROBE_ROWS)) + 0.5) / f32(2u * PROBE_ROWS) * 6.28318531;
    let z = (f32(bin / (2u * PROBE_ROWS)) + 0.5) / f32(PROBE_ROWS) * 2.0 - 1.0;
    let r = sqrt(max(1.0 - z * z, 0.0));
    return vec3<f32>(r * cos(phi), r * sin(phi), z);
}

var<workgroup> probe_lights: array<vec4<f32>, PROBE_BINS>;

// A finest probe's light, merged and turned into what a surface facing each way takes, a lane a
// texel of its map.
@compute @workgroup_size(64)
fn split_map(
    @builtin(workgroup_id) group: vec3<u32>,
    @builtin(local_invocation_index) lane: u32,
) {
    let slot = listed_slot(group);
    let live = slot != SPLIT_NONE;
    if live {
        share_probe(slot, lane);
    }
    workgroupBarrier();
    if live && lane < PROBE_BINS {
        probe_lights[lane] = bin_light(slot, lane);
    }
    workgroupBarrier();
    if !live {
        return;
    }
    let within = vec2<u32>(lane % MAP_BLOCK, lane / MAP_BLOCK);
    let texel = octa_texel(vec2<i32>(within) - vec2<i32>(1));
    let facing = octa_decode((vec2<f32>(texel) + vec2<f32>(0.5)) / f32(MAP_SIDE));
    var sum = vec4<f32>(0.0);
    for (var b = 0u; b < PROBE_BINS; b = b + 1u) {
        let held = probe_lights[b];
        let w = max(dot(facing, probe_direction(b)), 0.0) * held.w;
        sum = sum + vec4<f32>(held.rgb, 1.0) * w;
    }
    let light = min(sum / PROBE_LOBE, vec4<f32>(65000.0));
    textureStore(maps_out, vec2<i32>(map_corner(slot) + within), light);
}

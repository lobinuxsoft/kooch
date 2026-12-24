// The light a split cascade ray's hit gives back (#2202), after three.js PR 35349: its emission,
// and the sun, one lamp and the bounce on its albedo. The bounce is the last frame's light of a
// probe two levels coarser, which the frame's hits ask for and light with a ray each.

// Words of a tile's hit, after the bins of every tile: where, in its body's space, then `hit_pack`.
const HIT_WORDS: u32 = 4u;
const HIT_COARSER: i32 = 2;
// Frames such a probe outlives its last hit: another point is hit every frame.
const HIT_LIFETIME: u32 = 10u;
const HIT_SIDE: f32 = 8191.0;
// Lamps that add less than this share of a hit's light trace their shadow ray only sometimes.
const LAMP_SHARE: f32 = 0.1;

// The last hit lit, for the trace to keep.
var<private> lit_spot: Spot;

fn hit_words(tile: vec2<u32>) -> u32 {
    return split.tiles.x * split.tiles.y * SPLIT_RECORD + (tile.y * split.tiles.x + tile.x) * HIT_WORDS;
}

fn hit_store(at: u32, spot: Spot) {
    let q = vec2<u32>(octa_encode(spot.normal) * HIT_SIDE + vec2<f32>(0.5));
    records[at] = bitcast<u32>(spot.local.x);
    records[at + 1u] = bitcast<u32>(spot.local.y);
    records[at + 2u] = bitcast<u32>(spot.local.z);
    records[at + 3u] = q.x | (q.y << 13u) | (spot.body << 26u) | 0x80000000u;
}

struct TileHit {
    seen: bool,
    spot: Spot,
}

// The tile's hit of the last frame, on the frames it is its turn to bounce.
fn tile_hit(tile: vec2<u32>) -> TileHit {
    var out: TileHit;
    let every = ray_frame.lamps_at.y;
    if every == 0u || any(tile >= split.tiles.xy) {
        return out;
    }
    if (mix_key(tile.y * split.tiles.x + tile.x) + split.clock.x) % every != 0u {
        return out;
    }
    let at = hit_words(tile);
    let packed = records[at + 3u];
    let body = (packed >> 26u) & 15u;
    if (packed & 0x80000000u) == 0u || !body_stands(body) {
        return out;
    }
    let local = vec3<f32>(
        bitcast<f32>(records[at]),
        bitcast<f32>(records[at + 1u]),
        bitcast<f32>(records[at + 2u]),
    );
    let q = vec2<f32>(vec2<u32>(packed & 8191u, (packed >> 13u) & 8191u)) / HIT_SIDE;
    out.spot = Spot(local, octa_decode(q), body, lod_at(local, body));
    out.seen = out.spot.lod.level >= 0 && out.spot.lod.level + HIT_COARSER < SPLIT_LEVELS;
    return out;
}

// The probes the last frame's hits read their bounce from.
@compute @workgroup_size(8, 8)
fn split_insert_hits(@builtin(global_invocation_id) id: vec3<u32>) {
    let hit = tile_hit(id.xy);
    if hit.seen {
        insert_key(0u, spot_key(hit.spot, hit.spot.lod.level + HIT_COARSER));
    }
}

fn bounce_at(spot: Spot) -> vec3<f32> {
    let level = spot.lod.level + HIT_COARSER;
    if ray_frame.lamps_at.y == 0u || spot.lod.level < 0 || level >= SPLIT_LEVELS {
        return vec3<f32>(0.0);
    }
    let slot = find_slot(0u, spot_key(spot, level), split.clock.y);
    // One born this frame still holds the slot's last owner's light.
    if slot == SPLIT_NONE || born[slot] == split.clock.x {
        return vec3<f32>(0.0);
    }
    let taps = map_taps(spot.normal);
    var sum = vec4<f32>(0.0);
    for (var k = 0u; k < 4u; k = k + 1u) {
        let light = light_read(split.mode.z + slot * MAP_TEXELS + taps.at[k]);
        sum = sum + vec4<f32>(light.rgb, 1.0) * (light.w * taps.part[k]);
    }
    return sum.rgb / max(sum.w, 1e-5);
}

fn unit_hash(seed: u32) -> f32 {
    return f32(mix_key(seed) >> 8u) / 16777216.0;
}

fn light_sum(c: vec3<f32>) -> f32 {
    return c.r + c.g + c.b;
}

// The lamps at a hit: one picked in proportion to its light there, over the odds of the pick, with
// a shadow ray. `other` is the rest of the hit's light.
fn lamp_light(p: vec3<f32>, n: vec3<f32>, other: vec3<f32>) -> vec3<f32> {
    let bits = bitcast<vec3<u32>>(p);
    let seed = bits.x + bits.y * 7919u + bits.z * 104729u + split.clock.x * 31337u;
    var total = 0.0;
    var picked = vec4<f32>(0.0);
    var chosen = 0u;
    for (var i = 0u; i < ray_frame.lamps_at.x; i = i + 1u) {
        let lamp = ray_frame.lamps[i];
        let offset = lamp.place.xyz - p;
        let far_sq = dot(offset, offset);
        let toward = offset * inverseSqrt(max(far_sq, 1e-8));
        // The shading's own falloff and cone, `inti_sample_light`.
        let window = far_sq / max(lamp.place.w * lamp.place.w, 1e-4);
        let fade = saturate(1.0 - window * window);
        let cone = saturate(dot(lamp.axis.xyz, -toward) + lamp.color.w);
        let falls = fade * fade * cone * cone
            / max(max(far_sq, lamp.axis.w * lamp.axis.w), 1e-4);
        let light = lamp.color.rgb * (falls * max(dot(n, toward), 0.0) / 3.14159265);
        let weight = light_sum(light);
        if !(weight > 0.0) {
            continue;
        }
        total = total + weight;
        if unit_hash(seed + i) * total <= weight {
            picked = vec4<f32>(light, weight);
            chosen = i;
        }
    }
    if !(total > 0.0) {
        return vec3<f32>(0.0);
    }
    let odds = min(total / ((total + light_sum(other)) * LAMP_SHARE), 1.0);
    if unit_hash(seed + 7177u) >= odds {
        return vec3<f32>(0.0);
    }
    let lamp = ray_frame.lamps[chosen];
    let offset = lamp.place.xyz - p;
    let far = length(offset);
    // Short of the lamp's own sphere, whose mesh would shadow it.
    let reach = far * 0.99 - lamp.axis.w;
    if reach > 0.0 && !lamp_visible(p, offset / max(far, 1e-4), reach) {
        return vec3<f32>(0.0);
    }
    return picked.rgb * (total / (picked.w * odds));
}

fn hit_light(hit: RayHit, dir: vec3<f32>) -> vec3<f32> {
    let n = select(-hit.n, hit.n, dot(hit.n, dir) < 0.0);
    let lifted = hit.p + n * hit.lift;
    lit_spot = spot_at(lifted, n);
    var albedo = material_albedo(hit.material);
    var glow = vec3<f32>(0.0);
    if hit.material < arrayLength(&materials) {
        // x metallic, z emissive. A metal has no diffuse; the glow is authored after the exposure.
        let surface = materials[hit.material].rest[0];
        glow = select(albedo * (max(surface.z, 0.0) / split.light.x), glow, hit.lamp);
        albedo = albedo * (1.0 - saturate(surface.x));
    }
    var light = bounce_at(lit_spot);
    let lit = dot(n, -ray_frame.sun.xyz);
    if ray_frame.sun.w > 0.0 && lit > 0.0 && hit.sunlit {
        light = light + ray_frame.sun_color.rgb * (lit / 3.14159265);
    }
    light = light + lamp_light(lifted, n, light);
    return glow + albedo * light;
}

// A ray from each of the last frame's hits, into the probe its bounce is read from.
@compute @workgroup_size(8, 8)
fn split_trace_hits(@builtin(global_invocation_id) id: vec3<u32>) {
    if any(id.xy >= split.tiles.xy) {
        return;
    }
    let record = (id.y * split.tiles.x + id.x) * SPLIT_RECORD + SPLIT_CASCADES * 2u;
    for (var n = 0u; n < SPLIT_CASCADES; n = n + 1u) {
        records[record + n] = SPLIT_NONE;
    }
    let hit = tile_hit(id.xy);
    if !hit.seen {
        return;
    }
    let spot = hit.spot;
    let level = spot.lod.level + HIT_COARSER;
    let seed = mix_key(id.y * split.tiles.x + id.x) ^ mix_key(split.clock.x * 173u);
    let dir = side_direction(vec2<f32>(unit_hash(seed), unit_hash(seed ^ 0x5bd1e995u)), spot.normal);
    let body = split.bodies[spot.body];
    let lift = spot.normal * (cell_spacing(spot.lod.level, 0u) * SPLIT_RAY_LIFT);
    let origin = split.eye.xyz + turned(body.turn, spot.local + lift - body.eye.xyz);
    let back = ray_light_to(origin, turned(body.turn, dir), ray_frame.hardware.y);
    let slot = find_slot(0u, spot_key(spot, level), split.clock.y);
    if slot != SPLIT_NONE {
        atomicMax(&expiry[slot], split.clock.x + HIT_LIFETIME);
    }
    deposit_ray(spot, level, dir, back, record);
}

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
    // A workgroup's tiles take their turn together: a lane left out costs as much as one that traces.
    if (mix_key((tile.y >> 3u) * split.tiles.x + (tile.x >> 3u)) + split.clock.x) % every != 0u {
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

// A lamp's light on a surface before its shadow ray, and the way to it.
struct LampPick {
    light: vec3<f32>,
    // Negative where the hit's light has no use for a lamp.
    reach: f32,
    toward: vec3<f32>,
}

// One lamp picked in proportion to its light there, over the odds of the pick. `other` is the rest of
// the hit's light.
fn lamp_pick(p: vec3<f32>, n: vec3<f32>, other: vec3<f32>) -> LampPick {
    let none = LampPick(vec3<f32>(0.0), -1.0, vec3<f32>(0.0));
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
        return none;
    }
    let odds = min(total / ((total + light_sum(other)) * LAMP_SHARE), 1.0);
    if unit_hash(seed + 7177u) >= odds {
        return none;
    }
    let lamp = ray_frame.lamps[chosen];
    let offset = lamp.place.xyz - p;
    let far = length(offset);
    // Short of the lamp's own sphere, whose mesh would shadow it.
    let reach = max(far * 0.99 - lamp.axis.w, 0.0);
    return LampPick(picked.rgb * (total / (picked.w * odds)), reach, offset / max(far, 1e-4));
}

// The surface a ray met, lifted off itself: how much of the light on it comes back, and its own.
struct Surface {
    p: vec3<f32>,
    n: vec3<f32>,
    albedo: vec3<f32>,
    glow: vec3<f32>,
}

fn surface_of(hit: RayHit, ray: Ray) -> Surface {
    let n = select(-hit.n, hit.n, dot(hit.n, ray.dir) < 0.0);
    var on = Surface(ray.origin + ray.dir * hit.t + n * hit.lift, n, material_albedo(hit.material), vec3<f32>(0.0));
    if hit.material < arrayLength(&materials) {
        // x metallic, z emissive. A metal has no diffuse; the glow is authored after the exposure.
        let rest = materials[hit.material].rest[0];
        on.glow = select(on.albedo * (max(rest.z, 0.0) / split.light.x), on.glow, hit.lamp);
        on.albedo = on.albedo * (1.0 - saturate(rest.x));
    }
    return on;
}

const STAGE_OWN: u32 = 0u;
const STAGE_SUN: u32 = 1u;
const STAGE_LAMP: u32 = 2u;
const STAGE_DONE: u32 = 3u;

// The light a ray brings back, and in w how far it went, negative on a miss. The ray itself, the one
// toward the sun and the one toward a lamp are turns of one loop, each lane on its own next ray.
fn ray_light_to(origin: vec3<f32>, dir: vec3<f32>, limit: f32) -> vec4<f32> {
    var ray = Ray(origin, limit, dir, true, false, false);
    var on: Surface;
    var far = -1.0;
    var light = vec3<f32>(0.0);
    // What reaches the surface if nothing blocks the shadow ray under way.
    var beyond = vec3<f32>(0.0);
    var stage = STAGE_OWN;
    while stage != STAGE_DONE {
        let hit = ray_hit(ray);
        let was = stage;
        stage = STAGE_DONE;
        if was == STAGE_OWN {
            if hit.t < 0.0 {
                return vec4<f32>(sky_radiance(dir), -1.0);
            }
            far = hit.t;
            on = surface_of(hit, ray);
            lit_spot = spot_at(on.p, on.n);
            // Nothing that falls on it comes back.
            if !(light_sum(on.albedo) > 0.0) {
                break;
            }
            light = bounce_at(lit_spot);
            let toward = -ray_frame.sun.xyz;
            let lit = dot(on.n, toward);
            if ray_frame.sun.w > 0.0 && lit > 0.0 {
                // The screen's own shadow first, which sees every caster: a ray only where it is lit.
                let paged = sun_paged(on.p, hit.lift * 2.0);
                if paged != 0.0 {
                    ray = Ray(on.p, ray_frame.hardware.y, toward, paged < 0.0, true, false);
                    beyond = ray_frame.sun_color.rgb * (lit / 3.14159265);
                    stage = STAGE_SUN;
                }
            }
        } else if hit.t < 0.0 {
            light = light + beyond;
        }
        if stage == STAGE_DONE && was != STAGE_LAMP {
            let lamp = lamp_pick(on.p, on.n, light);
            if lamp.reach >= 0.0 {
                ray = Ray(on.p, lamp.reach, lamp.toward, true, true, true);
                beyond = lamp.light;
                stage = STAGE_LAMP;
            }
        }
    }
    return vec4<f32>(on.glow + on.albedo * light, far);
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

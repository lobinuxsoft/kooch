// The probe tables' debug views (#2202). "GI probes": each pixel in the hue of its level and the
// shade of its probe's slot, so a cell that changes shade changed probe. "GI probe age": red
// newborn, green once 32 frames old. "GI probe light": what each pixel's own probe gives a white
// surface, the coarser cascades sampled in one bin of the four, so it is blocky and grained: the
// merge that smooths it is not this view's. Magenta in all of them has no probe.
// The top rows are the ledger, a bar a cascade from the finest: how full it is, green; orange when
// it ran out of slots, red when a slot was lost or handed out twice.

const LEVEL_HUES: array<vec3<f32>, 6> = array<vec3<f32>, 6>(
    vec3<f32>(1.0, 0.35, 0.3),
    vec3<f32>(1.0, 0.75, 0.25),
    vec3<f32>(0.4, 0.9, 0.35),
    vec3<f32>(0.3, 0.85, 0.9),
    vec3<f32>(0.35, 0.5, 1.0),
    vec3<f32>(0.75, 0.5, 1.0),
);
const LEDGER_ROWS: u32 = 4u;
const SETTLED_TICKS: f32 = 32.0;

fn ledger_color(pixel: vec2<u32>) -> vec3<f32> {
    let n = pixel.y / LEDGER_ROWS;
    if n >= split.tiles.z {
        return vec3<f32>(0.08);
    }
    let slots = split.cascades[n].x;
    let held = atomicLoad(&counters[counter_at(COUNT_PROBES + n)]);
    if (f32(pixel.x) + 0.5) / f32(split.size.x) > f32(held) / f32(slots) {
        return vec3<f32>(0.08);
    }
    let lost = atomicLoad(&counters[counter_at(COUNT_LOST)]);
    if held + atomicLoad(&counters[counter_at(COUNT_FREED + n)]) != slots || lost > 0u {
        return vec3<f32>(0.9, 0.1, 0.1);
    }
    let asked = atomicLoad(&counters[counter_at(COUNT_ASKED + n)]);
    let short = asked > atomicLoad(&counters[last_counter(COUNT_FREED + n)]);
    return select(vec3<f32>(0.1, 0.85, 0.2), vec3<f32>(0.9, 0.5, 0.0), short);
}

// The light a surface gets from one c0 probe and the coarser ones around it.
fn probe_light(pixel: vec2<u32>, spot: Spot, level: i32, slot: u32) -> vec3<f32> {
    let cell = spot_cell(spot, level);
    var slots = array<u32, 4>(slot, SPLIT_NONE, SPLIT_NONE, SPLIT_NONE);
    for (var n = 1u; n < split.tiles.z; n = n + 1u) {
        slots[n] = find_slot(n, key_of(cell >> vec3<u32>(n), level, spot.body), split.clock.y);
    }
    var sum = vec4<f32>(0.0);
    for (var b = 0u; b < split.bins[0].x; b = b + 1u) {
        let facing = dot(bin_direction(b, 0u), spot.normal);
        if !(facing > 0.0) {
            continue;
        }
        var random = mix_key(pixel.y * 8192u + pixel.x + b * 104729u);
        var bin = b;
        var through = 1.0;
        var light = vec3<f32>(0.0);
        var known = false;
        for (var n = 0u; n < split.tiles.z; n = n + 1u) {
            if n > 0u {
                // One of the four finer directions inside this one.
                let wide = split.bins[n].z;
                bin = ((bin / wide) * 2u + (random & 1u)) * 2u * wide
                    + (bin % wide) * 2u + ((random >> 1u) & 1u);
                random = random >> 2u;
            }
            if slots[n] == SPLIT_NONE {
                break;
            }
            let held = bin_at(
                split.bins[n].y + slots[n] * split.bins[n].x + bin,
                split.cascades[n].w + slots[n],
            );
            if !(held.weight > 0.0) {
                break;
            }
            known = true;
            light = light + held.light * through;
            through = through * held.past;
        }
        if known {
            sum = sum + vec4<f32>(light, 1.0) * facing;
        }
    }
    let c = sum.rgb / max(sum.w, 1e-5) * split.light.x;
    return c / (vec3<f32>(1.0) + c);
}

fn probe_color(pixel: vec2<u32>, depth: f32) -> vec3<f32> {
    let world = world_at(pixel, depth);
    let spot = spot_at(world, depth_normal(pixel, world));
    if spot.lod.level < 0 {
        return vec3<f32>(0.35);
    }
    let level = spot.lod.level + i32(main_level(spot.lod));
    let slot = find_slot(0u, spot_key(spot, level), split.clock.y);
    if slot == SPLIT_NONE {
        return vec3<f32>(1.0, 0.0, 1.0);
    }
    if split.mode.x == 2u {
        let settled = saturate(f32(split.clock.x - born[slot]) / SETTLED_TICKS);
        return mix(vec3<f32>(1.0, 0.1, 0.05), vec3<f32>(0.1, 0.9, 0.2), settled);
    }
    if split.mode.x == 3u {
        return probe_light(pixel, spot, level, slot);
    }
    let shade = f32(mix_key(slot + 1u) >> 24u) / 255.0;
    return LEVEL_HUES[u32(level) % 6u] * mix(0.35, 1.0, shade);
}

// The block of output pixels one render pixel covers, filled whole.
@compute @workgroup_size(8, 8)
fn split_paint(@builtin(global_invocation_id) id: vec3<u32>) {
    let pixel = id.xy;
    if any(pixel >= split.size.xy) {
        return;
    }
    var rgb = vec3<f32>(0.0);
    if pixel.y < LEDGER_ROWS * SPLIT_CASCADES {
        rgb = ledger_color(pixel);
    } else {
        let depth = textureLoad(depth_tex, vec2<i32>(pixel), 0);
        if depth <= 0.0 {
            return;
        }
        rgb = probe_color(pixel, depth);
    }
    let lo = vec2<u32>(floor(vec2<f32>(pixel) * split.paint.xy));
    let hi = min(
        vec2<u32>(ceil(vec2<f32>(pixel + vec2<u32>(1u)) * split.paint.xy)),
        vec2<u32>(split.paint.zw),
    );
    for (var y = lo.y; y < hi.y; y = y + 1u) {
        for (var x = lo.x; x < hi.x; x = x + 1u) {
            textureStore(color_out, vec2<i32>(vec2<u32>(x, y)), vec4<f32>(rgb, 1.0));
        }
    }
}

// The probe tables' debug views (#2202). "GI probes": each pixel in the hue of its level and the
// shade of its probe's slot, so a cell that changes shade changed probe. "GI probe age": red
// newborn, green once 32 frames old. Magenta in both has no probe.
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

fn probe_color(pixel: vec2<u32>, depth: f32) -> vec3<f32> {
    let world = world_at(pixel, depth);
    let spot = spot_at(world, depth_normal(pixel, world));
    if spot.lod.level < 0 {
        return vec3<f32>(0.35);
    }
    let level = spot.lod.level + select(0, 1, spot.lod.coarse > 0.5);
    let slot = find_slot(0u, spot_key(spot, level), split.clock.y);
    if slot == SPLIT_NONE {
        return vec3<f32>(1.0, 0.0, 1.0);
    }
    if split.mode.x == 2u {
        let settled = saturate(f32(split.clock.x - born[slot]) / SETTLED_TICKS);
        return mix(vec3<f32>(1.0, 0.1, 0.05), vec3<f32>(0.1, 0.9, 0.2), settled);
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

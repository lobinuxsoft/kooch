// What the split cascades' bins keep of their rays (#2202): a running mean of light and of the share
// that went past. Only the bins a ray touched this frame are visited, so the cost follows the rays
// and not the bins; the frames a bin waited are decayed at once.

struct Bin {
    // The interval's mean light, and the share of rays that went past it.
    light: vec3<f32>,
    past: f32,
}

fn bin_held(bin: u32) -> Bin {
    let a = bins[bin * 2u];
    let b = bins[bin * 2u + 1u];
    return Bin(vec3<f32>(unpack2x16float(a), unpack2x16float(b).x), f32(b >> 16u) / 65535.0);
}

fn bin_keep(bin: u32, held: Bin) {
    let light = min(held.light, vec3<f32>(65000.0));
    bins[bin * 2u] = pack2x16float(light.rg);
    bins[bin * 2u + 1u] = (pack2x16float(vec2<f32>(light.b, 0.0)) & 0xffffu)
        | (u32(saturate(held.past) * 65535.0 + 0.5) << 16u);
}

// The decay stops at the least weight: a bin rarely hit keeps what it knows.
fn decayed(weight: f32, frames: f32) -> f32 {
    return max(weight * pow(split.light.y, frames), min(weight, split.light.w));
}

@compute @workgroup_size(8, 8)
fn split_accumulate(
    @builtin(workgroup_id) group: vec3<u32>,
    @builtin(global_invocation_id) id: vec3<u32>,
    @builtin(local_invocation_index) lane: u32,
) {
    let shot = shot_at(group.xy, id.xy, lane);
    if !shot.real {
        return;
    }
    for (var i = 0u; i < select(SPLIT_RECORD, EXTRA_RECORD, shot.extra); i = i + 1u) {
        let bin = records[shot.record + i];
        if bin == SPLIT_NONE {
            continue;
        }
        // Rays share bins: the first to take the count does the work.
        let word = atomicExchange(&deposits[bin * 4u + 3u], 0u);
        if word == 0u {
            continue;
        }
        let rays = min(word & 0xffffu, SPLIT_BIN_RAYS);
        let past = min(word >> 16u, rays);
        let sum = vec3<f32>(
            f32(atomicExchange(&deposits[bin * 4u], 0u)),
            f32(atomicExchange(&deposits[bin * 4u + 1u], 0u)),
            f32(atomicExchange(&deposits[bin * 4u + 2u], 0u)),
        ) / (SPLIT_FIXED * split.light.x);
        let bit = 1u << (bin & 31u);
        let lit = atomicOr(&ray_words[split.parts.y + (bin >> 5u)], bit) & bit;
        let stamp = bins[split.parts.x + bin];
        let waited = f32((split.clock.x - (stamp >> 16u)) & 0xffffu);
        // Rays behind the mean, none for a bin its probe never lit.
        let kept = select(decayed(unpack2x16float(stamp).x, waited), 0.0, lit == 0u);
        let weight = kept + f32(rays);
        let old = bin_held(bin);
        bin_keep(bin, Bin(
            (old.light * kept + sum) / weight,
            (old.past * kept + f32(past)) / weight,
        ));
        bins[split.parts.x + bin] = (pack2x16float(vec2<f32>(weight, 0.0)) & 0xffffu)
            | ((split.clock.x & 0xffffu) << 16u);
    }
}

// How many rays each probe's light rests on, which weighs it against its neighbours.
@compute @workgroup_size(64)
fn split_quality(@builtin(global_invocation_id) id: vec3<u32>) {
    if id.x >= split.size.w || alive[id.x] != split.clock.x {
        return;
    }
    let rays = f32(atomicExchange(&ray_words[split.size.w + id.x], 0u));
    let before = select(quality[id.x], 0.0, born[id.x] == split.clock.x);
    quality[id.x] = before * split.light.y + rays;
}

// What the split cascades' bins keep of their rays (#2202): a running mean of light and of the share
// that went past. Only the bins a ray touched this frame are visited, so the cost follows the rays
// and not the bins; the frames a bin waited are decayed at once.

struct Bin {
    // The interval's mean light, and the share of rays that went past it.
    light: vec3<f32>,
    past: f32,
    // Rays behind the mean; 0 is a bin its probe never lit.
    weight: f32,
}

// `probe` is the slot counted over every cascade.
fn bin_at(bin: u32, probe: u32) -> Bin {
    let a = bins[bin * 3u];
    let b = bins[bin * 3u + 1u];
    let c = bins[bin * 3u + 2u];
    // The slot's last probe left its light behind: a bin written before this one's birth is empty.
    // Its tick is 16 bits, so one left alone for 18 minutes can pass for a young one.
    let waited = (split.clock.x - (c >> 16u)) & 0xffffu;
    if waited > split.clock.x - born[probe] {
        return Bin(vec3<f32>(0.0), 0.0, 0.0);
    }
    let bx = unpack2x16float(b & 0xffffu).x;
    return Bin(
        vec3<f32>(unpack2x16float(a), bx),
        f32(b >> 16u) / 65535.0,
        unpack2x16float(c & 0xffffu).x,
    );
}

// The decay stops at the least weight: a bin rarely hit keeps what it knows.
fn decayed(weight: f32, frames: f32) -> f32 {
    return max(weight * pow(split.light.y, frames), min(weight, split.light.w));
}

@compute @workgroup_size(8, 8)
fn split_accumulate(@builtin(global_invocation_id) id: vec3<u32>) {
    if any(id.xy >= split.tiles.xy) {
        return;
    }
    let record = (id.y * split.tiles.x + id.x) * SPLIT_RECORD;
    for (var i = 0u; i < SPLIT_RECORD; i = i + 1u) {
        let bin = records[record + i];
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
        let n = i % SPLIT_CASCADES;
        let slot = (bin - split.bins[n].y) / split.bins[n].x;
        let old = bin_at(bin, split.cascades[n].w + slot);
        let waited = (split.clock.x - (bins[bin * 3u + 2u] >> 16u)) & 0xffffu;
        let kept = decayed(old.weight, f32(waited));
        let weight = kept + f32(rays);
        let light = min((old.light * kept + sum) / weight, vec3<f32>(65000.0));
        let share = saturate((old.past * kept + f32(past)) / weight);
        bins[bin * 3u] = pack2x16float(light.rg);
        bins[bin * 3u + 1u] = (pack2x16float(vec2<f32>(light.b, 0.0)) & 0xffffu)
            | (u32(share * 65535.0 + 0.5) << 16u);
        bins[bin * 3u + 2u] = (pack2x16float(vec2<f32>(weight, 0.0)) & 0xffffu)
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

fn bin_direction(bin: u32, n: u32) -> vec3<f32> {
    let theta = split.bins[n].z;
    let phi = (f32(bin % (2u * theta)) + 0.5) / f32(2u * theta) * 6.28318531;
    let z = (f32(bin / (2u * theta)) + 0.5) / f32(theta) * 2.0 - 1.0;
    let r = sqrt(max(1.0 - z * z, 0.0));
    return vec3<f32>(r * cos(phi), r * sin(phi), z);
}


// Where a surfel aims its rays (#2166), webgiya's surfelIntegratePass.ts: an 8×8 grid of lobes over
// its hemisphere learns where the light comes from (SLG), and rays go there nine times in ten once
// it has; the estimate is divided by the mixed pdf, so it stays unbiased. The other lobe is uniform,
// not webgiya's cosine: the SH L1 averages over the uniform hemisphere, and a cosine pdf would weigh
// a grazing ray without bound.

const SLG_DIM: u32 = 8u;
const SLG_LOBES: u32 = 64u;
// The lobes, then a sum a row.
const SLG_FLOATS: u32 = 72u;
const SLG_RATE: f32 = 0.02;
const SURFEL_PI: f32 = 3.14159265;

fn safe_u01(x: f32) -> f32 {
    return clamp(x, 1e-6, 1.0 - 1e-6);
}

// dΩ per unit of uv area at `uv`.
fn hemi_jacobian(uv: vec2<f32>) -> f32 {
    let q = uv * 2.0 - vec2<f32>(1.0);
    let p = vec2<f32>(q.x + q.y, q.x - q.y) * 0.5;
    let v = vec3<f32>(p, 1.0 - abs(p.x) - abs(p.y));
    let inv = inverseSqrt(max(1e-12, dot(v, v)));
    return 2.0 * inv * inv * inv;
}

fn slg_base(slot: u32) -> u32 {
    return slot * SLG_FLOATS;
}

fn slg_mass(slot: u32) -> f32 {
    var total = 0.0;
    for (var r = 0u; r < SLG_DIM; r = r + 1u) {
        total = total + max(0.0, guiding[slg_base(slot) + SLG_LOBES + r]);
    }
    return total;
}

fn slg_pdf(slot: u32, uv: vec2<f32>, mass: f32) -> f32 {
    if mass <= 1e-6 {
        return 0.0;
    }
    let c = min(vec2<u32>(floor(uv * f32(SLG_DIM))), vec2<u32>(SLG_DIM - 1u));
    let w = max(0.0, guiding[slg_base(slot) + c.y * SLG_DIM + c.x]);
    return (w / mass) * f32(SLG_LOBES) / hemi_jacobian(uv);
}

fn slg_clear(slot: u32) {
    for (var j = 0u; j < SLG_FLOATS; j = j + 1u) {
        guiding[slg_base(slot) + j] = 0.0;
    }
}

// A lobe by weight: a row by its sum, then a column in it; -1 with no mass.
fn slg_pick(slot: u32, u: f32, total: f32) -> i32 {
    if total <= 1e-6 {
        return -1;
    }
    let base = slg_base(slot);
    var goal = clamp(u * total, 0.0, total);
    var row = 0u;
    for (var r = 0u; r < SLG_DIM; r = r + 1u) {
        let w = max(0.0, guiding[base + SLG_LOBES + r]);
        if goal <= w || r == SLG_DIM - 1u {
            row = r;
            break;
        }
        goal = goal - w;
    }
    var col = 0u;
    for (var c = 0u; c < SLG_DIM; c = c + 1u) {
        let w = max(0.0, guiding[base + row * SLG_DIM + c]);
        if goal <= w || c == SLG_DIM - 1u {
            col = c;
            break;
        }
        goal = goal - w;
    }
    return i32(row * SLG_DIM + col);
}

// A ray's luminance splatted bilinearly into the lobes around its uv; returns the mass it added.
fn slg_learn(slot: u32, uv: vec2<f32>, lum: f32) -> f32 {
    let pos = uv * f32(SLG_DIM) - vec2<f32>(0.5);
    let lo = vec2<i32>(floor(pos));
    let f = fract(pos);
    let base = slg_base(slot);
    var added = 0.0;
    for (var dy = 0; dy <= 1; dy = dy + 1) {
        for (var dx = 0; dx <= 1; dx = dx + 1) {
            let c = lo + vec2<i32>(dx, dy);
            if all(c >= vec2<i32>(0)) && all(c < vec2<i32>(i32(SLG_DIM))) {
                let w = select(1.0 - f.x, f.x, dx == 1) * select(1.0 - f.y, f.y, dy == 1);
                let idx = base + u32(c.y) * SLG_DIM + u32(c.x);
                let old = guiding[idx];
                let next = mix(old, lum * w, SLG_RATE);
                guiding[idx] = next;
                guiding[base + SLG_LOBES + u32(c.y)] = guiding[base + SLG_LOBES + u32(c.y)] + (next - old);
                added = added + (next - old);
            }
        }
    }
    return added;
}

struct SlgSample {
    dir: vec3<f32>,
    uv: vec2<f32>,
}

// A local direction (z up) and its uv: a guided lobe with chance `guide`, uniform otherwise.
fn slg_sample(slot: u32, mass: f32, guide: f32, u_in: vec4<f32>) -> SlgSample {
    let u = vec4<f32>(safe_u01(u_in.x), safe_u01(u_in.y), safe_u01(u_in.z), safe_u01(u_in.w));
    if mass > 1e-6 && u.w < guide {
        let lobe = slg_pick(slot, u.z, mass);
        if lobe >= 0 {
            let cell = vec2<f32>(f32(u32(lobe) % SLG_DIM), f32(u32(lobe) / SLG_DIM));
            let uv = (cell + u.xy) / f32(SLG_DIM);
            return SlgSample(hemi_decode(uv), uv);
        }
    }
    let ring = sqrt(max(1.0 - u.x * u.x, 0.0));
    let theta = 2.0 * SURFEL_PI * u.y;
    let dir = vec3<f32>(ring * cos(theta), ring * sin(theta), u.x);
    return SlgSample(dir, hemi_encode(dir));
}

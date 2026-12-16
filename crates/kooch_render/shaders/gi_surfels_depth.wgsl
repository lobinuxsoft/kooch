
// The surfels' radial depth (#2166), webgiya's surfelRadialDepth.ts: a 4×4 hemi-oct tile a surfel
// of the depth its rays met, as four moments, and the moment shadow map that turns them into how
// visible a point is from the surfel. It is what stops a surfel's light leaking through a wall.

const DEPTH_TEXELS: u32 = 4u;
// shadowStrength, bleedReduction, grazingBiasScale, varianceBleedScale: webgiya's defaults.
const OCCLUSION: vec4<f32> = vec4<f32>(1.2, 0.2, 0.25, 0.15);

// webgiya's hemiOctSquareEncode: a hemisphere direction (z up) onto the unit square.
fn hemi_encode(d: vec3<f32>) -> vec2<f32> {
    let p = d.xy / (abs(d.x) + abs(d.y) + d.z);
    return vec2<f32>(p.x + p.y, p.x - p.y) * 0.5 + vec2<f32>(0.5);
}

fn hemi_decode(uv: vec2<f32>) -> vec3<f32> {
    let q = uv * 2.0 - vec2<f32>(1.0);
    let p = vec2<f32>(q.x + q.y, q.x - q.y) * 0.5;
    return normalize(vec3<f32>(p, max(0.0, 1.0 - abs(p.x) - abs(p.y))));
}

fn reduce_bleeding(visibility: f32, amount: f32) -> f32 {
    let a = clamp(amount, 0.0, 0.99);
    return clamp((visibility - a) / (1.0 - a), 0.0, 1.0);
}

// webgiya's compute_surfel_depth_weight: Hamburger 4MSM, scale-normalised.
fn depth_weight(m_in: vec4<f32>, dist_in: f32, cos_theta: f32, p: vec4<f32>) -> f32 {
    if m_in.w == 0.0 {
        return 1.0;
    }
    let m = max(m_in, vec4<f32>(0.0));
    let s = max(1e-4, sqrt(m.y));
    let inv = 1.0 / s;
    let z = max(dist_in, 1e-4) * inv;
    var b = vec4<f32>(m.x * inv, m.y * inv * inv, m.z * inv * inv * inv, m.w * inv * inv * inv * inv);
    let alpha = 2e-6;
    b = b * (1.0 - alpha) + vec4<f32>(0.5) * alpha;
    let var_n = max(0.0, b.y - b.x * b.x);
    let var_factor = clamp(sqrt(var_n), 0.0, 1.0);
    let grazing = 1.0 - clamp(cos_theta, 0.0, 1.0);
    let bleed = clamp(p.y + p.w * var_factor + p.z * grazing * var_factor, 0.0, 0.99);
    let eps = 1e-6;
    let l10 = b.x;
    let l20 = b.y;
    let d1 = max(eps, b.y - b.x * b.x);
    let l21 = (b.z - b.y * b.x) / d1;
    let d2 = max(eps, b.w - b.y * b.y - l21 * l21 * d1);
    let y1 = z - l10;
    let y2 = z * z - l20 - l21 * y1;
    let c2 = y2 / d2;
    let c1 = y1 / d1 - l21 * c2;
    let c0 = 1.0 - l10 * c1 - l20 * c2;
    var shadow = 0.0;
    var single = abs(c2) < 1e-6;
    var z2 = 0.0;
    var z3 = 0.0;
    if !single {
        let sd = sqrt(max(0.0, c1 * c1 - 4.0 * c2 * c0));
        z2 = (-c1 - sd) / (2.0 * c2);
        z3 = (-c1 + sd) / (2.0 * c2);
        if z2 > z3 {
            let t = z2;
            z2 = z3;
            z3 = t;
        }
        single = abs(z3 - z2) < 1e-6;
    }
    if single {
        if z > b.x {
            let diff = z - b.x;
            shadow = 1.0 - d1 / (d1 + diff * diff);
        }
    } else if z <= z2 {
        shadow = 0.0;
    } else if z <= z3 {
        shadow = (z * z3 - b.x * (z + z3) + b.y) / ((z3 - z2) * max(eps, z - z2));
    } else {
        shadow = 1.0 - (z2 * z3 - b.x * (z2 + z3) + b.y) / max(eps, (z - z2) * (z - z3));
    }
    shadow = clamp(clamp(shadow, 0.0, 1.0) * max(0.0, p.x), 0.0, 1.0);
    return clamp(reduce_bleeding(1.0 - shadow, bleed), 0.0, 1.0);
}

fn depth_base(slot: u32) -> u32 {
    return slot * DEPTH_TEXELS * DEPTH_TEXELS;
}

// Bilinear over the texels that have learnt something.
fn depth_linear(slot: u32, uv_in: vec2<f32>) -> vec4<f32> {
    let uv = clamp(uv_in, vec2<f32>(0.0), vec2<f32>(0.999));
    let t = i32(DEPTH_TEXELS);
    let base = depth_base(slot);
    let p = uv * f32(DEPTH_TEXELS) - vec2<f32>(0.5);
    let f = fract(p);
    let c0 = clamp(vec2<i32>(floor(p)), vec2<i32>(0), vec2<i32>(t - 1));
    let c1 = clamp(vec2<i32>(floor(p)) + vec2<i32>(1), vec2<i32>(0), vec2<i32>(t - 1));
    let p00 = radial[base + u32(c0.y * t + c0.x)];
    let p10 = radial[base + u32(c0.y * t + c1.x)];
    let p01 = radial[base + u32(c1.y * t + c0.x)];
    let p11 = radial[base + u32(c1.y * t + c1.x)];
    let w00 = (1.0 - f.x) * (1.0 - f.y) * select(0.0, 1.0, p00.w != 0.0);
    let w10 = f.x * (1.0 - f.y) * select(0.0, 1.0, p10.w != 0.0);
    let w01 = (1.0 - f.x) * f.y * select(0.0, 1.0, p01.w != 0.0);
    let w11 = f.x * f.y * select(0.0, 1.0, p11.w != 0.0);
    let sw = w00 + w10 + w01 + w11;
    if sw < 1e-8 {
        return vec4<f32>(0.0);
    }
    return (p00 * w00 + p10 * w10 + p01 * w01 + p11 * w11) / sw;
}

fn depth_point(slot: u32, uv_in: vec2<f32>) -> vec4<f32> {
    let uv = clamp(uv_in, vec2<f32>(0.0), vec2<f32>(0.999));
    let px = min(vec2<u32>(floor(uv * f32(DEPTH_TEXELS))), vec2<u32>(DEPTH_TEXELS - 1u));
    return radial[depth_base(slot) + px.y * DEPTH_TEXELS + px.x];
}

// How visible a point `dist` along `dir` is from the surfel: webgiya's surfel_radial_occlusion,
// bilinear for the resolve, a point sample (`_rw`) inside the integrator.
fn radial_visibility(slot: u32, dir: vec3<f32>, sn: vec3<f32>, dist: f32, bilinear: bool) -> f32 {
    if dist <= 0.0001 {
        return 0.0;
    }
    let basis = surfel_basis(sn);
    var hemi = vec3<f32>(dot(dir, basis[0]), dot(dir, basis[1]), max(0.0, dot(dir, basis[2])));
    if !(dot(hemi, hemi) > 1e-12) {
        hemi = vec3<f32>(0.0, 0.0, 1.0);
    }
    let uv = hemi_encode(normalize(hemi));
    var m = depth_point(slot, uv);
    if bilinear {
        m = depth_linear(slot, uv);
    }
    return depth_weight(m, dist, clamp(hemi.z, 0.0, 1.0), OCCLUSION);
}

// webgiya's update_surfel_depth2: the nearest texel moves toward the ray's depth, faster when it
// came nearer than the mean.
fn depth_learn(slot: u32, uv_in: vec2<f32>, dist: f32) {
    let uv = clamp(uv_in, vec2<f32>(0.0), vec2<f32>(0.999));
    let px = clamp(vec2<i32>(floor(uv * f32(DEPTH_TEXELS))), vec2<i32>(0), vec2<i32>(i32(DEPTH_TEXELS) - 1));
    let idx = depth_base(slot) + u32(px.y) * DEPTH_TEXELS + u32(px.x);
    let prev = radial[idx];
    let d = max(dist, 1e-4);
    let d2 = d * d;
    let sample = vec4<f32>(d, d2, d2 * d, d2 * d2);
    if prev.w == 0.0 {
        radial[idx] = sample;
        return;
    }
    let k = select(0.05, 0.01, dist > prev.x);
    var next = prev + k * (sample - prev);
    next.y = max(next.y, next.x * next.x);
    next.w = max(next.w, next.y * next.y);
    radial[idx] = next;
}

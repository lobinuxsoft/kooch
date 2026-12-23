// The surfels' light (#2150, #2166), its rays after webgiya (MIT, github.com/jure/webgiya): every
// alive surfel, on screen or not, shoots rays into the world, guided toward where its light came
// from. A hit is lit by the sun and the surfels there, so bounces add up over frames; a miss reads
// the sky. Nothing reads the drawn frame, which made the light jump as the view moved. The average
// is kept as the radiance's mean and its mean times the direction: SH L1 over the hemisphere.

const SURFEL_SAMPLES_CAP: u32 = 50u;
// The short window of the multiscale mean estimator; its variance runs at half of it.
const SURFEL_SHORT_BLEND: f32 = 0.1;
// Wicked's ray boost: a surfel whose light disagrees draws extra rays from the frame's budget, up to
// the near cap close by and the far cap at SURFEL_RAY_FAR metres, where a ray costs more surfel area.
const SURFEL_RAYS_NEAR: f32 = 64.0;
const SURFEL_RAYS_FAR: f32 = 8.0;
const SURFEL_RAY_FAR: f32 = 100.0;
// Wicked's amortization: a settled surfel retraces every 1 frame near to every 8 at SURFEL_RAY_FAR,
// on a hashed phase so a region does not pulse. Newborn and disagreeing surfels trace every frame.
const SURFEL_PERIOD_MAX: f32 = 8.0;
const SURFEL_SETTLED: f32 = 0.25;
// Wicked's sleep: unseen this many frames, one ray a turn; unseen past the second, none.
const SURFEL_ASLEEP: u32 = 10u;
const SURFEL_DORMANT: u32 = 60u;
const SURFEL_LUMA: vec3<f32> = vec3<f32>(0.299, 0.587, 0.114);
// webgiya's guiding: nine rays in ten follow the lobes, once a surfel has 16 frames of them.
const SURFEL_GUIDE_MAX: f32 = 0.9;
const SURFEL_GUIDE_RAMP: f32 = 16.0;
// The radial depth's ceiling, in radii: past it a ray only says "open".
const SURFEL_DEPTH_REACH: f32 = 2.0;

// Kajiya's multiscale mean estimator, as Wicked runs it per surfel: a short mean and its deviation
// clamp fireflies at 8σ, and the long mean catches up only as fast as the two disagree beyond the
// noise. A dark surfel's deviation dwarfs its mean, so it keeps a long history instead of grain.
struct Estimate {
    short_mean: vec3<f32>,
    deviation: vec3<f32>,
    // Variance-based blend reduction and the running inconsistency.
    vbbr: f32,
    inconsistency: f32,
}

fn estimate_load(slot: u32) -> Estimate {
    let e = estimate[slot];
    let a = unpack2x16float(e.x);
    let b = unpack2x16float(e.y);
    let c = unpack2x16float(e.z);
    let d = unpack2x16float(e.w);
    return Estimate(vec3<f32>(a, b.x), vec3<f32>(b.y, c), d.x, d.y);
}

fn estimate_store(slot: u32, e: Estimate) {
    // Deviation, not variance: a squared radiance overflows f16.
    let m = min(e.short_mean, vec3<f32>(SURFEL_RADIANCE_CAP));
    let v = min(e.deviation, vec3<f32>(SURFEL_RADIANCE_CAP));
    estimate[slot] = vec4<u32>(
        pack2x16float(m.xy),
        pack2x16float(vec2<f32>(m.z, v.x)),
        pack2x16float(v.yz),
        pack2x16float(vec2<f32>(e.vbbr, min(e.inconsistency, 1000.0))),
    );
}

// One frame's mean `y` into the estimate; returns y with its firefly clamped off in xyz and how far
// the long mean moves toward it in w.
fn estimate_step(y_in: vec3<f32>, mean: vec3<f32>, e: ptr<function, Estimate>) -> vec4<f32> {
    let dev0 = max((*e).deviation, vec3<f32>(1e-3));
    let high = vec3<f32>(0.1) + (*e).short_mean + dev0 * 8.0;
    let y = y_in - max(y_in - high, vec3<f32>(0.0));
    let delta = y - (*e).short_mean;
    (*e).short_mean = mix((*e).short_mean, y, SURFEL_SHORT_BLEND);
    let delta2 = y - (*e).short_mean;
    let variance = mix(dev0 * dev0, max(delta * delta2, vec3<f32>(0.0)), SURFEL_SHORT_BLEND * 0.5);
    (*e).deviation = sqrt(max(variance, vec3<f32>(1e-6)));
    let dev = max((*e).deviation, vec3<f32>(1e-3));
    let relative = dot(SURFEL_LUMA, abs(mean - (*e).short_mean) / dev);
    (*e).inconsistency = mix((*e).inconsistency, relative, 0.08);
    let reduction = clamp(dot(SURFEL_LUMA, 0.5 * (*e).short_mean / dev), 1.0 / 32.0, 1.0);
    let catch_up = clamp(
        smoothstep(0.0, 1.0, relative * max(0.02, (*e).inconsistency - 0.2)),
        1.0 / 256.0,
        1.0,
    ) * (*e).vbbr;
    (*e).vbbr = mix((*e).vbbr, reduction, 0.1);
    return vec4<f32>(y, saturate(catch_up));
}
// f16's ceiling, under which an emissive surface stays a number.
const SURFEL_RADIANCE_CAP: f32 = 60000.0;

fn sky_radiance(dir: vec3<f32>) -> vec3<f32> {
    let s = surfels.sky;
    return max(s[0].rgb + s[1].rgb * dir.x + s[2].rgb * dir.y + s[3].rgb * dir.z, vec3<f32>(0.0));
}

// xy as uv, z the depth, w the clip w; w negative behind the eye.
fn clip_uv(m: mat4x4<f32>, world: vec3<f32>) -> vec4<f32> {
    let clip = m * vec4<f32>(world, 1.0);
    if clip.w <= 1e-4 {
        return vec4<f32>(-1.0);
    }
    let ndc = clip.xyz / clip.w;
    return vec4<f32>(ndc.x * 0.5 + 0.5, 0.5 - ndc.y * 0.5, ndc.z, clip.w);
}

fn in_frame(uv: vec4<f32>) -> bool {
    return uv.w > 0.0 && all(uv.xy >= vec2<f32>(0.0)) && all(uv.xy < vec2<f32>(1.0));
}

// Duff et al.'s branchless basis around `n`.
fn surfel_basis(n: vec3<f32>) -> mat3x3<f32> {
    let s = select(-1.0, 1.0, n.z >= 0.0);
    let a = -1.0 / (s + n.z);
    let b = n.x * n.y * a;
    return mat3x3<f32>(
        vec3<f32>(1.0 + s * n.x * n.x * a, s * b, -s * n.x),
        vec3<f32>(b, s + n.y * n.y * a, -n.y),
        n,
    );
}

fn sh_pack(v: vec4<f32>) -> vec2<u32> {
    let c = clamp(v, vec4<f32>(-SURFEL_RADIANCE_CAP), vec4<f32>(SURFEL_RADIANCE_CAP));
    return vec2<u32>(pack2x16float(c.xy), pack2x16float(c.zw));
}

fn sh_unpack(v: vec2<u32>) -> vec4<f32> {
    return vec4<f32>(unpack2x16float(v.x), unpack2x16float(v.y));
}

// Whether a lower slot facing the same way already sits within the thinning gap: the surplus of a
// camera backing away, recycled a little each frame by `gi_update`.
fn redundant(slot: u32, p: vec4<f32>, n: vec3<f32>) -> bool {
    let f = froxels_of(p);
    if any(f.lo > f.hi) {
        return false;
    }
    let gap = p.w * spacing(p.w) * SURFEL_THIN_HYSTERESIS;
    let k = froxel_of(p.xyz);
    let first = cell_first(k);
    let last = min(first + min(atomicLoad(&grid[k]), 2u * SURFEL_CELL_LIMIT), surfels.life.y);
    for (var i = first; i < last; i = i + 1u) {
        let other = items[i];
        if other >= slot {
            continue;
        }
        let d = p.xyz - place[other].xyz;
        if dot(d, d) < gap * gap && dot(n, oct_unpack(surfel_meta[other].x)) > 0.5 {
            return true;
        }
    }
    return false;
}

// Rays this frame, after Wicked (`surfel_updateCS.hlsl`) and W298/SurfelGI: a settled surfel only on
// its amortized turn, an unseen one a single ray, a disagreeing or newborn one the base plus what the
// budget still has. Every ray is counted under whoever asked for it.
fn ray_count(slot: u32, p: vec4<f32>, m: vec4<u32>, inconsistency: f32) -> u32 {
    let samples = m.w & 0xffu;
    let unseen = surfels.life.x - m.z;
    let newborn = samples < 4u;
    if !newborn && unseen > SURFEL_DORMANT {
        atomicAdd(&state[STATE_WAITED], 1);
        return 0u;
    }
    let far = saturate(distance(p.xyz, surfels.eye.xyz) / SURFEL_RAY_FAR);
    let unsettled = select(saturate(inconsistency), 1.0, newborn);
    let period = select(u32(exp2(floor(far * log2(SURFEL_PERIOD_MAX) + 0.5))), 1u, unsettled > SURFEL_SETTLED);
    if (surfels.life.x + surfel_hash(slot)) % max(period, 1u) != 0u {
        atomicAdd(&state[STATE_WAITED], 1);
        return 0u;
    }
    atomicAdd(&state[STATE_TRACED], 1);
    if !newborn && unseen > SURFEL_ASLEEP {
        atomicAdd(&state[STATE_ASLEEP], 1);
        return 1u;
    }
    let base = max(surfels.mode.y, 1u);
    let cap = max(u32(mix(SURFEL_RAYS_NEAR, SURFEL_RAYS_FAR, far)), base);
    let want = max(u32(f32(cap) * unsettled), base);
    let extra = want - base;
    var granted = 0u;
    if extra > 0u {
        let spent = atomicAdd(&state[STATE_RAYS], i32(extra));
        granted = select(0u, extra, u32(spent) + extra <= surfels.mode.w);
        atomicAdd(&state[STATE_DENIED], i32(extra - granted));
    }
    atomicAdd(&state[select(STATE_BASE, STATE_NEWBORN, newborn)], i32(base));
    atomicAdd(&state[select(STATE_BOOST, STATE_NEWBORN, newborn)], i32(granted));
    return base + granted;
}

struct TracedRay {
    dir: vec3<f32>,
    light: vec3<f32>,
    // Its weight toward the uniform hemisphere the SH averages over: 1 unguided, at most 10.
    weight: f32,
}

fn traced_ray(slot: u32, frame_basis: mat3x3<f32>, origin: vec3<f32>, k: u32, mass: f32, guide: f32, reach: f32) -> TracedRay {
    let h = surfel_hash(slot * 9781u + surfels.life.x * 6271u + k * 26699u);
    let h2 = surfel_hash(h);
    let h3 = surfel_hash(h2);
    let u = vec4<f32>(f32(h >> 8u), f32(h2 >> 8u), f32(h3 >> 8u), f32(surfel_hash(h3) >> 8u)) / 16777216.0;
    let s = slg_sample(slot, mass, guide, u);
    let dir = frame_basis * s.dir;
    let pdf = guide * slg_pdf(slot, s.uv, mass) + (1.0 - guide) / (2.0 * SURFEL_PI);
    let hit = ray_light(origin, dir);
    slg_learn(slot, s.uv, dot(SURFEL_LUMA, hit.rgb));
    depth_learn(slot, s.uv, select(reach, min(hit.w, reach), hit.w >= 0.0));
    return TracedRay(dir, hit.rgb, 1.0 / (2.0 * SURFEL_PI * max(pdf, 1e-4)));
}

// One frame's SH into the surfel's own through the estimator: noise and small jumps average out, a
// real change of light catches up.
fn blend_light(slot: u32, samples: u32, fresh_r: vec4<f32>, fresh_g: vec4<f32>, fresh_b: vec4<f32>) {
    var est = estimate_load(slot);
    let base = slot * 3u;
    let old_r = sh_unpack(sh[base]);
    let old_g = sh_unpack(sh[base + 1u]);
    let old_b = sh_unpack(sh[base + 2u]);
    let raw = max(vec3<f32>(fresh_r.x, fresh_g.x, fresh_b.x), vec3<f32>(0.0));
    let step = estimate_step(raw, vec3<f32>(old_r.x, old_g.x, old_b.x), &est);
    estimate_store(slot, est);
    // The firefly clamp scales each channel's direction with its mean.
    let kept = step.xyz / max(raw, vec3<f32>(1e-6));
    // A newborn averages its first frames plainly, before the estimator has a deviation to trust;
    // once grown, the estimator alone sets the history, or 1/cap would floor it at 50 frames.
    let alpha = select(step.w, max(1.0 / f32(samples + 1u), step.w), samples < SURFEL_SAMPLES_CAP);
    sh[base] = sh_pack(mix(old_r, vec4<f32>(step.x, fresh_r.yzw * kept.x), alpha));
    sh[base + 1u] = sh_pack(mix(old_g, vec4<f32>(step.y, fresh_g.yzw * kept.y), alpha));
    sh[base + 2u] = sh_pack(mix(old_b, vec4<f32>(step.z, fresh_b.yzw * kept.z), alpha));
}

// Per surfel in the next list, seen or not: one off screen keeps its light current (webgiya).
@compute @workgroup_size(SURFEL_GROUP)
fn gi_trace(@builtin(global_invocation_id) id: vec3<u32>) {
    if id.x >= u32(atomicLoad(&state[STATE_NEXT])) {
        return;
    }
    let slot = lists[surfels.life.w + id.x];
    let m = surfel_meta[slot];
    let p = place[slot];
    let n = oct_unpack(m.x);
    // Only a surfel the camera sees has a drawn colour under it.
    if m.z == surfels.life.x {
        learn_albedo(slot, p.xyz);
    }
    let frame_basis = surfel_basis(n);
    let origin = p.xyz + n * (p.w * 0.25);
    let samples = m.w & 0xffu;
    let rays = ray_count(slot, p, m, estimate_load(slot).inconsistency);
    if rays == 0u {
        return;
    }
    let mass = slg_mass(slot);
    let guide = select(0.0, SURFEL_GUIDE_MAX * saturate(f32(samples) / SURFEL_GUIDE_RAMP), mass > 1e-6);
    var mean = vec3<f32>(0.0);
    var r = vec3<f32>(0.0);
    var g = vec3<f32>(0.0);
    var b = vec3<f32>(0.0);
    for (var k = 0u; k < rays; k = k + 1u) {
        let ray = traced_ray(slot, frame_basis, origin, k, mass, guide, p.w * SURFEL_DEPTH_REACH);
        let l = ray.light * ray.weight;
        mean = mean + l;
        r = r + l.r * ray.dir;
        g = g + l.g * ray.dir;
        b = b + l.b * ray.dir;
    }
    let inv = 1.0 / f32(rays);
    let fresh_r = vec4<f32>(mean.r * inv, r * inv);
    let fresh_g = vec4<f32>(mean.g * inv, g * inv);
    let fresh_b = vec4<f32>(mean.b * inv, b * inv);
    blend_light(slot, samples, fresh_r, fresh_g, fresh_b);
    surfel_meta[slot].w = min(samples + 1u, SURFEL_SAMPLES_CAP);
    let traced = min((m.y & 0xffu) + 1u, 255u);
    let crowded = m.y & SURFEL_CROWDED;
    surfel_meta[slot].y = traced | crowded | select(0u, SURFEL_REDUNDANT, traced > 1u && redundant(slot, p, n));
}

// Irradiance over π facing `n`: `mean / 2 + (mean · ω) · n` is SH L1 convolved with the cosine,
// exact for a uniform hemisphere (both halves then give half of it).
fn surfel_irradiance(slot: u32, n: vec3<f32>) -> vec3<f32> {
    let base = slot * 3u;
    let r = sh_unpack(sh[base]);
    let g = sh_unpack(sh[base + 1u]);
    let b = sh_unpack(sh[base + 2u]);
    let e = vec3<f32>(
        0.5 * r.x + dot(r.yzw, n),
        0.5 * g.x + dot(g.yzw, n),
        0.5 * b.x + dot(b.yzw, n),
    );
    return max(e, vec3<f32>(0.0));
}

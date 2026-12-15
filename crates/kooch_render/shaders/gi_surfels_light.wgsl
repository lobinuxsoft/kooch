
// The surfels' light (#2150, #2151): each surfel the camera sees shoots a few rays over its
// hemisphere through the depth buffer after the shading; a hit reads the radiance just drawn there,
// which already carries the surfels' last bounce, so bounces add up over frames. A miss reads the
// sky. The average is kept as the radiance's mean and its mean times the direction, which is SH L1
// under uniform sampling.

const SURFEL_STEPS: u32 = 12u;
const SURFEL_SAMPLES_CAP: u32 = 50u;
// The short window of the multiscale mean estimator; its variance runs at half of it.
const SURFEL_SHORT_BLEND: f32 = 0.1;
// Wicked's ray boost: a surfel whose light disagrees draws extra rays from the frame's budget, up to
// the near cap close by and the far cap at SURFEL_RAY_FAR metres, where a ray costs more surfel area.
const SURFEL_BOOST_GAIN: f32 = 8.0;
const SURFEL_RAYS_NEAR: f32 = 64.0;
const SURFEL_RAYS_FAR: f32 = 8.0;
const SURFEL_RAY_FAR: f32 = 100.0;
const SURFEL_LUMA: vec3<f32> = vec3<f32>(0.299, 0.587, 0.114);
// Irradiance sharing (GIBS, SIGGRAPH 2021): a frame's few rays lean on the settled neighbours of the
// same cell, up to this share, which turns early blotches into a smooth field at a small spatial blur.
const SURFEL_SHARE: f32 = 0.5;
const SURFEL_SHARE_REACH: f32 = 2.0;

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
    return mix(surfels.ground.rgb, surfels.sky.rgb, dot(dir, surfels.up.xyz) * 0.5 + 0.5);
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

// The radiance drawn at `world`, or the sky along `dir` when it is off screen.
fn radiance_at(world: vec3<f32>, dir: vec3<f32>) -> vec3<f32> {
    let uv = clip_uv(surfels.clip_from_world, world);
    if !in_frame(uv) {
        return sky_radiance(dir);
    }
    let dims = vec2<f32>(textureDimensions(radiance_tex));
    let l = textureLoad(radiance_tex, vec2<u32>(uv.xy * dims), 0).rgb;
    // NaN fails every comparison, so it lands here too.
    if !all(l >= vec3<f32>(0.0)) {
        return vec3<f32>(0.0);
    }
    return min(l, vec3<f32>(SURFEL_RADIANCE_CAP));
}

// Steps squared in distance, dense near the surfel where contact matters. w the hit distance, or
// -1 when the ray left the screen or the reach and the rgb is the sky.
fn screen_trace(origin: vec3<f32>, dir: vec3<f32>) -> vec4<f32> {
    let reach = surfels.tune.z;
    var last = 0.0;
    for (var k = 1u; k <= SURFEL_STEPS; k = k + 1u) {
        let f = f32(k) / f32(SURFEL_STEPS);
        let t = reach * f * f;
        let p = origin + dir * t;
        let uv = clip_uv(surfels.clip_from_world, p);
        if !in_frame(uv) {
            return vec4<f32>(sky_radiance(dir), -1.0);
        }
        let pixel = min(vec2<u32>(uv.xy * vec2<f32>(surfels.size.xy)), surfels.size.xy - vec2<u32>(1u));
        let depth = textureLoad(depth_tex, vec2<i32>(pixel), 0);
        if depth > 0.0 {
            let surface = world_at(pixel, depth);
            let behind = distance(p, surfels.eye.xyz) - distance(surface, surfels.eye.xyz);
            // Thick enough to not slip between two steps, thin enough to pass behind an object.
            let thickness = max(2.0 * (t - last), 0.02 * distance(surface, surfels.eye.xyz));
            if behind > 0.0 && behind < thickness {
                return vec4<f32>(radiance_at(surface, dir), t);
            }
        }
        last = t;
    }
    return vec4<f32>(sky_radiance(dir), -1.0);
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
    let level = level_of_radius(p.w);
    let gap = p.w * spacing(level) * SURFEL_THIN_HYSTERESIS;
    let k = cell_index(cell_of(p.xyz, level), level);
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

struct Shared {
    r: vec4<f32>,
    g: vec4<f32>,
    b: vec4<f32>,
    weight: f32,
}

// The settled neighbours' light in `slot`'s cell, weighted by facing and distance.
fn shared_light(slot: u32, p: vec4<f32>, n: vec3<f32>) -> Shared {
    var out = Shared(vec4<f32>(0.0), vec4<f32>(0.0), vec4<f32>(0.0), 0.0);
    let level = level_of_radius(p.w);
    let reach = p.w * SURFEL_SHARE_REACH;
    let k = cell_index(cell_of(p.xyz, level), level);
    let first = cell_first(k);
    let last = min(first + min(atomicLoad(&grid[k]), 2u * SURFEL_CELL_LIMIT), surfels.life.y);
    for (var i = first; i < last; i = i + 1u) {
        let other = items[i];
        if other == slot || (surfel_meta[other].w & 0xffu) < 2u {
            continue;
        }
        let d = p.xyz - place[other].xyz;
        let facing = dot(n, oct_unpack(surfel_meta[other].x));
        let radial = 1.0 - dot(d, d) / (reach * reach);
        if !(facing > 0.0) || !(radial > 0.0) {
            continue;
        }
        let w = facing * facing * radial * radial;
        let base = other * 3u;
        out.r = out.r + w * sh_unpack(sh[base]);
        out.g = out.g + w * sh_unpack(sh[base + 1u]);
        out.b = out.b + w * sh_unpack(sh[base + 2u]);
        out.weight = out.weight + w;
    }
    return out;
}

// The base rays plus what the budget still has for a surfel that disagrees or is newborn.
fn ray_count(p: vec4<f32>, inconsistency: f32, samples: u32) -> u32 {
    let base = max(surfels.mode.y, 1u);
    let far = saturate(distance(p.xyz, surfels.eye.xyz) / SURFEL_RAY_FAR);
    let cap = mix(SURFEL_RAYS_NEAR, SURFEL_RAYS_FAR, far);
    let unsettled = select(saturate(inconsistency), 1.0, samples < 4u);
    let want = min(f32(base) * (1.0 + SURFEL_BOOST_GAIN * unsettled), max(cap, f32(base)));
    let extra = u32(want) - min(u32(want), base);
    if extra == 0u {
        return base;
    }
    let spent = atomicAdd(&state[STATE_RAYS], i32(extra));
    return base + select(0u, extra, u32(spent) + extra <= surfels.mode.w);
}

// Per surfel in the next list the camera saw this frame, newborns included.
@compute @workgroup_size(SURFEL_GROUP)
fn gi_trace(@builtin(global_invocation_id) id: vec3<u32>) {
    if id.x >= u32(atomicLoad(&state[STATE_NEXT])) {
        return;
    }
    let slot = lists[surfels.life.w + id.x];
    let m = surfel_meta[slot];
    // Only what the camera sees this frame: the rest keeps its history until it is seen again.
    if m.z != surfels.life.x {
        return;
    }
    let p = place[slot];
    let n = oct_unpack(m.x);
    learn_albedo(slot, p.xyz);
    let frame_basis = surfel_basis(n);
    let origin = p.xyz + n * (p.w * 0.25);
    let samples = m.w & 0xffu;
    var est = estimate_load(slot);
    let rays = ray_count(p, est.inconsistency, samples);
    var mean = vec3<f32>(0.0);
    var r = vec3<f32>(0.0);
    var g = vec3<f32>(0.0);
    var b = vec3<f32>(0.0);
    for (var k = 0u; k < rays; k = k + 1u) {
        let h = surfel_hash(slot * 9781u + surfels.life.x * 6271u + k * 26699u);
        let u = vec2<f32>(f32(h >> 8u), f32(surfel_hash(h) >> 8u)) / 16777216.0;
        // Uniform over the hemisphere: the weights below are then plain means.
        let ring = sqrt(max(1.0 - u.x * u.x, 0.0));
        let phi = 6.2831853 * u.y;
        let dir = frame_basis * vec3<f32>(ring * cos(phi), ring * sin(phi), u.x);
        let l = ray_light(origin, dir);
        mean = mean + l;
        r = r + l.r * dir;
        g = g + l.g * dir;
        b = b + l.b * dir;
    }
    let inv = 1.0 / f32(rays);
    var fresh_r = vec4<f32>(mean.r * inv, r * inv);
    var fresh_g = vec4<f32>(mean.g * inv, g * inv);
    var fresh_b = vec4<f32>(mean.b * inv, b * inv);
    let near = shared_light(slot, p, n);
    if near.weight > 0.0 {
        let share = SURFEL_SHARE * near.weight / (near.weight + 1.0);
        let inv_w = 1.0 / near.weight;
        fresh_r = mix(fresh_r, near.r * inv_w, share);
        fresh_g = mix(fresh_g, near.g * inv_w, share);
        fresh_b = mix(fresh_b, near.b * inv_w, share);
    }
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
    surfel_meta[slot].w = min(samples + 1u, SURFEL_SAMPLES_CAP);
    let traced = min((m.y & 0xffu) + 1u, 255u);
    surfel_meta[slot].y = traced | select(0u, SURFEL_REDUNDANT, traced > 1u && redundant(slot, p, n));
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

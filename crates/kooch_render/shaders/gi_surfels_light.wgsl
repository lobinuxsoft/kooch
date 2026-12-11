
// The surfels' light (#2150, #2151): each surfel the camera sees shoots a few rays over its
// hemisphere through the depth buffer after the shading; a hit reads the radiance just drawn there,
// which already carries the surfels' last bounce, so bounces add up over frames. A miss reads the
// sky. The average is kept as the
// radiance's mean and its mean times the direction, which is SH L1 under uniform sampling.

const SURFEL_STEPS: u32 = 12u;
// The average's weight bounds: a quiet surfel follows the light in ~10 frames, a noisy one keeps
// ~50, which is how its variance buys it history instead of grain.
const SURFEL_ALPHA_QUIET: f32 = 0.1;
const SURFEL_ALPHA_NOISY: f32 = 0.02;
const SURFEL_SAMPLES_CAP: u32 = 50u;
// Relative variance at which a surfel counts as fully noisy, and shoots twice the rays.
const SURFEL_NOISY: f32 = 0.25;
// f16's ceiling, under which an emissive surface stays a number.
const SURFEL_RADIANCE_CAP: f32 = 60000.0;

fn sky_radiance(dir: vec3<f32>) -> vec3<f32> {
    return mix(surfels.ground.rgb, surfels.sky.rgb, dir.y * 0.5 + 0.5);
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

// Steps squared in distance, dense near the surfel where contact matters.
fn trace(origin: vec3<f32>, dir: vec3<f32>) -> vec3<f32> {
    let reach = surfels.tune.z;
    var last = 0.0;
    for (var k = 1u; k <= SURFEL_STEPS; k = k + 1u) {
        let f = f32(k) / f32(SURFEL_STEPS);
        let t = reach * f * f;
        let p = origin + dir * t;
        let uv = clip_uv(surfels.clip_from_world, p);
        if !in_frame(uv) {
            return sky_radiance(dir);
        }
        let pixel = min(vec2<u32>(uv.xy * vec2<f32>(surfels.size.xy)), surfels.size.xy - vec2<u32>(1u));
        let depth = textureLoad(depth_tex, vec2<i32>(pixel), 0);
        if depth > 0.0 {
            let surface = world_at(pixel, depth);
            let behind = distance(p, surfels.eye.xyz) - distance(surface, surfels.eye.xyz);
            // Thick enough to not slip between two steps, thin enough to pass behind an object.
            let thickness = max(2.0 * (t - last), 0.02 * distance(surface, surfels.eye.xyz));
            if behind > 0.0 && behind < thickness {
                return radiance_at(surface, dir);
            }
        }
        last = t;
    }
    return sky_radiance(dir);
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

@compute @workgroup_size(SURFEL_GROUP)
fn gi_trace(@builtin(global_invocation_id) id: vec3<u32>) {
    let slot = id.x;
    if slot >= surfels.life.x {
        return;
    }
    let m = surfel_meta[slot];
    // Only what the camera sees this frame: the rest keeps its history until it is seen again.
    if m.y == 0u || m.z != surfels.life.z {
        return;
    }
    let p = place[slot];
    let n = oct_unpack(m.x);
    let frame_basis = surfel_basis(n);
    let origin = p.xyz + n * (p.w * 0.25);
    let samples = m.w & 0xffu;
    let variance = unpack2x16float(m.w >> 16u).x;
    let noise = saturate(variance / SURFEL_NOISY);
    // Twice the rays where the last frames disagreed, while it is still settling.
    let rays = max(surfels.mode.y, 1u) * select(1u, 2u, noise >= 1.0 || samples < 4u);
    var mean = vec3<f32>(0.0);
    var r = vec3<f32>(0.0);
    var g = vec3<f32>(0.0);
    var b = vec3<f32>(0.0);
    for (var k = 0u; k < rays; k = k + 1u) {
        let h = surfel_hash(slot * 9781u + surfels.life.z * 6271u + k * 26699u);
        let u = vec2<f32>(f32(h >> 8u), f32(surfel_hash(h) >> 8u)) / 16777216.0;
        // Uniform over the hemisphere: the weights below are then plain means.
        let ring = sqrt(max(1.0 - u.x * u.x, 0.0));
        let phi = 6.2831853 * u.y;
        let dir = frame_basis * vec3<f32>(ring * cos(phi), ring * sin(phi), u.x);
        let l = trace(origin, dir);
        mean = mean + l;
        r = r + l.r * dir;
        g = g + l.g * dir;
        b = b + l.b * dir;
    }
    let inv = 1.0 / f32(rays);
    let base = slot * 3u;
    let old_r = sh_unpack(sh[base]);
    let old_g = sh_unpack(sh[base + 1u]);
    let old_b = sh_unpack(sh[base + 2u]);
    // How far this frame's mean sits from the history, relative to it: f16 cannot hold a squared
    // radiance, a ratio it can.
    let luma = vec3<f32>(0.2126, 0.7152, 0.0722);
    let before = dot(vec3<f32>(old_r.x, old_g.x, old_b.x), luma);
    let now = dot(mean * inv, luma);
    let jump = (now - before) / max(before, 1e-3);
    var next_variance = min(jump * jump, 64.0);
    if samples > 0u {
        next_variance = mix(variance, next_variance, 0.1);
    }
    let alpha = max(1.0 / f32(samples + 1u), mix(SURFEL_ALPHA_QUIET, SURFEL_ALPHA_NOISY, noise));
    sh[base] = sh_pack(mix(old_r, vec4<f32>(mean.r, r) * inv, alpha));
    sh[base + 1u] = sh_pack(mix(old_g, vec4<f32>(mean.g, g) * inv, alpha));
    sh[base + 2u] = sh_pack(mix(old_b, vec4<f32>(mean.b, b) * inv, alpha));
    let packed = pack2x16float(vec2<f32>(next_variance, 0.0)) & 0xffffu;
    surfel_meta[slot].w = (packed << 16u) | min(samples + 1u, SURFEL_SAMPLES_CAP);
}

// Irradiance over π facing `n`: `mean / 2 + (mean · ω) · n` is SH L1 convolved with the cosine,
// exact for a uniform hemisphere (both halves then give half of it).
fn surfel_irradiance(i: u32, n: vec3<f32>) -> vec3<f32> {
    let r = sh_unpack(near_sh[i].xy);
    let g = sh_unpack(near_sh[i].zw);
    let b = sh_unpack(near_blue[i]);
    let e = vec3<f32>(
        0.5 * r.x + dot(r.yzw, n),
        0.5 * g.x + dot(g.yzw, n),
        0.5 * b.x + dot(b.yzw, n),
    );
    return max(e, vec3<f32>(0.0));
}

// One pixel's indirect light from the surfels whose spread reaches it, weighted by distance and
// facing; alpha the cover, so the shading falls back to the sky where it is thin.
fn resolve_pixel(pixel: vec2<u32>, listed: u32) -> vec4<f32> {
    let depth = textureLoad(depth_tex, vec2<i32>(pixel), 0);
    if depth <= 0.0 {
        return vec4<f32>(0.0);
    }
    let world = world_at(pixel, depth);
    let n = depth_normal(pixel, world);
    var sum = vec3<f32>(0.0);
    var weight = 0.0;
    for (var i = 0u; i < listed; i = i + 1u) {
        if (near_meta[i].w & 0xffu) == 0u {
            continue;
        }
        let w = surfel_spread(i, world) * max(dot(n, oct_unpack(near_meta[i].x)), 0.0);
        if w > 0.0 {
            sum = sum + w * surfel_irradiance(i, n);
            weight = weight + w;
        }
    }
    if !(weight > 0.0) {
        return vec4<f32>(0.0);
    }
    // Half a surfel's worth of cover is full GI: past it the sky would only dilute what is there.
    return vec4<f32>(sum / weight, saturate(weight * 2.0));
}

@compute @workgroup_size(SURFEL_TILE, SURFEL_TILE, 1)
fn gi_resolve(
    @builtin(workgroup_id) group: vec3<u32>,
    @builtin(local_invocation_id) local: vec3<u32>,
    @builtin(local_invocation_index) lane: u32,
) {
    let listed = load_tile(group.y * surfels.size.z + group.x, lane);
    let pixel = group.xy * SURFEL_TILE + local.xy;
    if all(pixel < surfels.size.xy) {
        textureStore(irradiance_out, vec2<i32>(pixel), resolve_pixel(pixel, listed));
    }
}

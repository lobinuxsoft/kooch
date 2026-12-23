
// #2178: the surfels' rays as Surfel Radiance Cascades, after src-dgi (MIT,
// github.com/mxcop/src-dgi, `surfels/{gather,merge}.slang`). Every surfel is a c0 probe of 4×4
// world octahedral intervals over [0, 2r]; every fourth slot is also a c1 probe of 8×8 over
// [2r, reach]. With two cascades c1 is the top: it alone sees the sky, and it runs to the hardware
// reach so far walls still occlude. src-dgi's TEMPORAL: one interval in each 4×4 block a frame.
// The merged c0 is averaged into the SH the cover pass already reads.

@group(0) @binding(38) var<storage, read_write> cascades: array<vec2<u32>>;

const CASCADE_C0_WIDTH: u32 = 4u;
const CASCADE_C1_WIDTH: u32 = 8u;
const CASCADE_C1_EVERY: u32 = 4u;
// c0 ends where the radial depth stops listening, in radii.
const CASCADE_C0_REACH: f32 = 2.0;
// src-dgi's merge drops a c1 probe farther than five of its radii.
const CASCADE_MERGE_RADII: f32 = 5.0;
// W298's irradiance sharing: how much of a frame's light is the neighbours', and how far they sit, in
// radii. A constant share, not its variance: these directions hold still, so theirs stays near zero.
const SURFEL_SHARE: f32 = 0.7;
const SURFEL_SHARE_RADII: f32 = 1.414;

fn cascade_c1_base() -> u32 {
    return capacity() * CASCADE_C0_WIDTH * CASCADE_C0_WIDTH;
}

fn cascade_c1_slot(slot: u32) -> u32 {
    return cascade_c1_base() + (slot / CASCADE_C1_EVERY) * CASCADE_C1_WIDTH * CASCADE_C1_WIDTH;
}

// src-dgi `octahedral.slang`: the equal-area octahedral map, uv in [-1, 1].
fn cascade_oct_decode(e: vec2<f32>) -> vec3<f32> {
    let v = abs(e);
    let sdist = 1.0 - (v.x + v.y);
    let r = 1.0 - abs(sdist);
    let phi = ((v.y - v.x) / max(r, 1e-6) + 1.0) * 0.785398;
    let r_sqr = r * r;
    let z = select(-(1.0 - r_sqr), 1.0 - r_sqr, sdist >= 0.0);
    let cos_phi = select(-abs(cos(phi)), abs(cos(phi)), e.x >= 0.0);
    let sin_phi = select(-abs(sin(phi)), abs(sin(phi)), e.y >= 0.0);
    let r_scl = r * sqrt(2.0 - r_sqr);
    return vec3<f32>(cos_phi * r_scl, sin_phi * r_scl, z);
}

// `at` is where in its cell the direction points, 0.5 the middle.
fn cascade_dir(id: vec2<u32>, width: u32, at: vec2<f32>) -> vec3<f32> {
    let uv = (vec2<f32>(id) + at) / f32(width);
    return cascade_oct_decode(uv * 2.0 - vec2<f32>(1.0));
}

// src-dgi's JITTER, held still per probe: probes that all look the same 64 ways miss the same light,
// and a jitter that moves every frame flickers.
fn cascade_jitter(slot: u32) -> vec2<f32> {
    return vec2<f32>(hash01(slot), hash01(slot ^ 0x9e3779b9u));
}

fn cascade_pack(v: vec4<f32>) -> vec2<u32> {
    let c = clamp(v, vec4<f32>(0.0), vec4<f32>(SURFEL_RADIANCE_CAP));
    return vec2<u32>(pack2x16float(c.xy), pack2x16float(c.zw));
}

fn cascade_load(i: u32) -> vec4<f32> {
    let v = cascades[i];
    return vec4<f32>(unpack2x16float(v.x), unpack2x16float(v.y));
}

// One interval: radiance and visibility, 1 where nothing was met; `t` how far its ray went, -1 on
// a miss. Below the probe's horizon the surface itself blocks it, so no ray is spent.
struct Interval {
    light: vec4<f32>,
    t: f32,
}

fn cascade_interval(origin: vec3<f32>, n: vec3<f32>, dir: vec3<f32>, span: vec2<f32>, top: bool) -> Interval {
    if !(dot(dir, n) > 0.0) {
        return Interval(vec4<f32>(0.0), 0.0);
    }
    let hit = ray_light_to(origin + dir * span.x, dir, span.y - span.x);
    if hit.w < 0.0 {
        return Interval(vec4<f32>(select(vec3<f32>(0.0), hit.rgb, top), 1.0), -1.0);
    }
    return Interval(vec4<f32>(hit.rgb, 0.0), span.x + hit.w);
}

// Whether this frame traces interval `id`: src-dgi's TEMPORAL, the same cell of every 4×4 block.
fn cascade_turn(id: vec2<u32>, every: bool) -> bool {
    let f = surfels.life.x;
    return every || all(id % 4u == vec2<u32>(f & 3u, (f >> 2u) & 3u));
}

@compute @workgroup_size(SURFEL_GROUP)
fn gi_cascade_trace(@builtin(global_invocation_id) id: vec3<u32>) {
    if id.x >= u32(atomicLoad(&state[STATE_NEXT])) {
        return;
    }
    let slot = lists[surfels.life.w + id.x];
    let m = surfel_meta[slot];
    let p = place[slot];
    let n = oct_unpack(m.x);
    if m.z == surfels.life.x {
        learn_albedo(slot, p.xyz);
    }
    let origin = p.xyz + n * (p.w * 0.25);
    let local = transpose(surfel_basis(n));
    // A newborn holds the last occupant's intervals, light from another place: it traces them all
    // once. By its traced frames, not its samples, which a spawn seeds above zero.
    let fresh = (m.y & 0xffu) == 0u;
    let c0_end = p.w * CASCADE_C0_REACH;
    var rays = 0u;
    for (var i = 0u; i < CASCADE_C0_WIDTH * CASCADE_C0_WIDTH; i = i + 1u) {
        let cell = vec2<u32>(i % CASCADE_C0_WIDTH, i / CASCADE_C0_WIDTH);
        if !cascade_turn(cell, fresh) {
            continue;
        }
        let dir = cascade_dir(cell, CASCADE_C0_WIDTH, vec2<f32>(0.5));
        let v = cascade_interval(origin, n, dir, vec2<f32>(0.0, c0_end), false);
        cascades[slot * 16u + i] = cascade_pack(v.light);
        if dot(dir, n) > 0.0 {
            rays = rays + 1u;
            depth_learn(slot, hemi_encode(local * dir), select(c0_end, v.t, v.t >= 0.0));
        }
    }
    if slot % CASCADE_C1_EVERY == 0u {
        let base = cascade_c1_slot(slot);
        let jitter = cascade_jitter(slot);
        let span = vec2<f32>(c0_end, max(surfels.hardware.y, c0_end * 2.0));
        for (var i = 0u; i < CASCADE_C1_WIDTH * CASCADE_C1_WIDTH; i = i + 1u) {
            let cell = vec2<u32>(i % CASCADE_C1_WIDTH, i / CASCADE_C1_WIDTH);
            if !cascade_turn(cell, fresh) {
                continue;
            }
            let dir = cascade_dir(cell, CASCADE_C1_WIDTH, jitter);
            cascades[base + i] = cascade_pack(cascade_interval(origin, n, dir, span, true).light);
            rays = rays + select(0u, 1u, dot(dir, n) > 0.0);
        }
    }
    atomicAdd(&state[STATE_TRACED], 1);
    atomicAdd(&state[select(STATE_BASE, STATE_NEWBORN, fresh)], i32(rays));
}

// src-dgi `merge.slang`: the four nearest c1 probes, by squared distance plus squared normal
// difference, weighted by its inverse.
struct Parents {
    slots: vec4<u32>,
    weights: vec4<f32>,
}

fn cascade_parents(p: vec4<f32>, n: vec3<f32>) -> Parents {
    var dists = vec4<f32>(1e30);
    var ptrs = vec4<u32>(0xffffffffu);
    let k = froxel_of(p.xyz);
    let first = cell_first(k);
    let last = min(first + min(atomicLoad(&grid[k]), 2u * SURFEL_CELL_LIMIT), surfels.life.y);
    for (var i = first; i < last; i = i + 1u) {
        var cand = items[i];
        if cand % CASCADE_C1_EVERY != 0u || any(ptrs == vec4<u32>(cand)) {
            continue;
        }
        let q = place[cand];
        let d2 = dot(p.xyz - q.xyz, p.xyz - q.xyz);
        if d2 > q.w * q.w * CASCADE_MERGE_RADII * CASCADE_MERGE_RADII {
            continue;
        }
        let diff = 1.0 - dot(n, oct_unpack(surfel_meta[cand].x));
        var dist = d2 + diff * diff;
        if dist > dists.w {
            continue;
        }
        for (var j = 0u; j < 4u; j = j + 1u) {
            if dist < dists[j] {
                let sd = dists[j];
                dists[j] = dist;
                dist = sd;
                let sp = ptrs[j];
                ptrs[j] = cand;
                cand = sp;
            }
        }
    }
    let w = select(vec4<f32>(0.0), vec4<f32>(1.0) / (dists + vec4<f32>(1e-4)), ptrs != vec4<u32>(0xffffffffu));
    return Parents(ptrs, w);
}

// src-dgi `merge_intervals`: far light only where the near interval saw nothing.
fn cascade_merge(near: vec4<f32>, far: vec4<f32>) -> vec4<f32> {
    return vec4<f32>(near.rgb + near.w * far.rgb, near.w * far.w);
}

struct Shared {
    r: vec4<f32>,
    g: vec4<f32>,
    b: vec4<f32>,
}

// W298's irradiance sharing (`SurfelIntegratePass`, MIT): the light of the surfels around, itself
// among them, weighted by distance, facing and what this one's rays say is behind a wall.
fn shared_light(slot: u32, p: vec4<f32>, n: vec3<f32>) -> Shared {
    let own = slot * 3u;
    var r = sh_unpack(sh[own]);
    var g = sh_unpack(sh[own + 1u]);
    var b = sh_unpack(sh[own + 2u]);
    var total = 1.0;
    let reach = p.w * SURFEL_SHARE_RADII;
    let k = froxel_of(p.xyz);
    let first = cell_first(k);
    let last = min(first + min(atomicLoad(&grid[k]), 2u * SURFEL_CELL_LIMIT), surfels.life.y);
    for (var i = first; i < last; i = i + 1u) {
        let other = items[i];
        let d = place[other].xyz - p.xyz;
        let d2 = dot(d, d);
        if other == slot || !(d2 < reach * reach) {
            continue;
        }
        let facing = dot(n, oct_unpack(surfel_meta[other].x));
        // Off its plane it lies on another surface: a step, or a thin wall's far side.
        let plane = saturate(1.0 - abs(dot(d, n)) / (p.w * SURFEL_SLAB_MAX));
        if !(facing > 0.0) || !(plane > 0.0) {
            continue;
        }
        let dist = sqrt(d2);
        var w = smoothstep(0.0, 1.0, facing * saturate(1.0 - dist / reach)) * plane;
        if dist > 1e-4 {
            w = w * radial_visibility(slot, d / dist, n, dist, false);
        }
        if !(w > 0.0) {
            continue;
        }
        let base = other * 3u;
        r = r + w * sh_unpack(sh[base]);
        g = g + w * sh_unpack(sh[base + 1u]);
        b = b + w * sh_unpack(sh[base + 2u]);
        total = total + w;
    }
    return Shared(r / total, g / total, b / total);
}

@compute @workgroup_size(SURFEL_GROUP)
fn gi_cascade_merge(@builtin(global_invocation_id) id: vec3<u32>) {
    if id.x >= u32(atomicLoad(&state[STATE_NEXT])) {
        return;
    }
    let slot = lists[surfels.life.w + id.x];
    let m = surfel_meta[slot];
    let p = place[slot];
    let n = oct_unpack(m.x);
    let parents = cascade_parents(p, n);
    var near_slots = parents.slots;
    var weights = parents.weights;
    let total = dot(weights, vec4<f32>(1.0));
    var mean = vec3<f32>(0.0);
    var r = vec3<f32>(0.0);
    var g = vec3<f32>(0.0);
    var b = vec3<f32>(0.0);
    for (var i = 0u; i < CASCADE_C0_WIDTH * CASCADE_C0_WIDTH; i = i + 1u) {
        let cell = vec2<u32>(i % CASCADE_C0_WIDTH, i / CASCADE_C0_WIDTH);
        let dir = cascade_dir(cell, CASCADE_C0_WIDTH, vec2<f32>(0.5));
        if !(dot(dir, n) > 0.0) {
            continue;
        }
        let near = cascade_load(slot * 16u + i);
        var merged = vec4<f32>(0.0);
        if total > 0.0 {
            for (var j = 0u; j < 4u; j = j + 1u) {
                if near_slots[j] == 0xffffffffu {
                    continue;
                }
                let base = cascade_c1_slot(near_slots[j]);
                var far = vec4<f32>(0.0);
                for (var c = 0u; c < 4u; c = c + 1u) {
                    let child = cell * 2u + vec2<u32>(c & 1u, c >> 1u);
                    let at = base + child.y * CASCADE_C1_WIDTH + child.x;
                    far = far + cascade_merge(near, cascade_load(at)) * 0.25;
                }
                merged = merged + far * weights[j];
            }
            merged = merged / total;
        } else {
            // No c1 probe in reach: the interval opens straight onto the sky.
            merged = cascade_merge(near, vec4<f32>(sky_radiance(dir), 1.0));
        }
        // Equal-area intervals, 4π/16 sr each, over the SH's 2π hemisphere.
        let l = merged.rgb * 0.125;
        mean = mean + l;
        r = r + l.r * dir;
        g = g + l.g * dir;
        b = b + l.b * dir;
    }
    let samples = m.w & 0xffu;
    // The c1 probes in reach change with the froxels as the view moves, and each looks its own way:
    // unshared and unaveraged, both read as light turning on and off in shadow.
    let shared_sh = shared_light(slot, p, n);
    blend_light(
        slot,
        samples,
        mix(vec4<f32>(mean.r, r), shared_sh.r, SURFEL_SHARE),
        mix(vec4<f32>(mean.g, g), shared_sh.g, SURFEL_SHARE),
        mix(vec4<f32>(mean.b, b), shared_sh.b, SURFEL_SHARE),
    );
    surfel_meta[slot].w = min(samples + 1u, SURFEL_SAMPLES_CAP);
    let traced = min((m.y & 0xffu) + 1u, 255u);
    let crowded = m.y & SURFEL_CROWDED;
    surfel_meta[slot].y = traced | crowded | select(0u, SURFEL_REDUNDANT, traced > 1u && redundant(slot, p, n));
}

// The "GI cascades" view: each surfel as a disc by which cascade lights it, green c0's near hits,
// blue c1's far light, dark unlit; magenta where no c1 probe is in reach and c0 opens onto the sky.
// A white dot marks a c1 probe, grey the whole view while the cascades are off.
fn cascades_color(world: vec3<f32>, n: vec3<f32>) -> vec3<f32> {
    if !(surfels.hardware.x > 0.0) {
        return vec3<f32>(0.35);
    }
    var nearest = 1e30;
    var slot = 0xffffffffu;
    let k = froxel_of(world);
    let first = cell_first(k);
    let last = min(first + min(atomicLoad(&grid[k]), 2u * SURFEL_CELL_LIMIT), surfels.life.y);
    for (var i = first; i < last; i = i + 1u) {
        let d = world - place[items[i]].xyz;
        if dot(d, d) < nearest && dot(n, oct_unpack(surfel_meta[items[i]].x)) > 0.5 {
            nearest = dot(d, d);
            slot = items[i];
        }
    }
    if slot == 0xffffffffu {
        return vec3<f32>(0.02);
    }
    let p = place[slot];
    let disc = 0.5 * spacing(p.w);
    if !(nearest < disc * disc) {
        return vec3<f32>(0.02);
    }
    if slot % CASCADE_C1_EVERY == 0u && nearest < disc * disc * 0.09 {
        return vec3<f32>(1.0);
    }
    let sn = oct_unpack(surfel_meta[slot].x);
    let parents = cascade_parents(p, sn);
    if !(dot(parents.weights, vec4<f32>(1.0)) > 0.0) {
        return vec3<f32>(1.0, 0.0, 1.0);
    }
    var c0 = 0.0;
    for (var i = 0u; i < CASCADE_C0_WIDTH * CASCADE_C0_WIDTH; i = i + 1u) {
        let cell = vec2<u32>(i % CASCADE_C0_WIDTH, i / CASCADE_C0_WIDTH);
        if dot(cascade_dir(cell, CASCADE_C0_WIDTH, vec2<f32>(0.5)), sn) > 0.0 {
            c0 = c0 + dot(SURFEL_LUMA, cascade_load(slot * 16u + i).rgb) * 0.125;
        }
    }
    let base = slot * 3u;
    let merged = vec3<f32>(sh_unpack(sh[base]).x, sh_unpack(sh[base + 1u]).x, sh_unpack(sh[base + 2u]).x);
    let total = dot(SURFEL_LUMA, merged);
    if !(total > 1e-6) {
        return vec3<f32>(0.08);
    }
    return mix(vec3<f32>(0.1, 0.35, 1.0), vec3<f32>(0.1, 0.9, 0.2), saturate(c0 / total));
}

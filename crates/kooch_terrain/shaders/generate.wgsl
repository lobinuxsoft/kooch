// Planet generation (#313 step 3): one workgroup per block, each sample evaluated by the
// generator's `fn planet(input: PlanetInput) -> f32`, the terrain's stamps applied over it (#1954),
// and stored in voxels of the block's level.
// Then `material_main` gives each sample its layers from `fn planet_material` (#1951).
//
// Concatenation order (built by `GeneratePass::new`):
//   PLANET_INPUT_WGSL (the struct the generator reads)
// + generator fragment (defines `fn planet`)
// + this file
// after the atlas sizes `TILES_X`, `TILES_Y` and `TILE_DIM` as consts. Not overrides: naga's override
// pass drops a generator's composed call argument out of scope ("Function 'planet' is invalid").

const WORKGROUP: u32 = 256u;
// Voxels kept either side of the surface; beyond it a meshing pass needs only the sign, and f16
// would lose a far value anyway.
const BAND: f32 = 64.0;
// Grid period of the altitude anchors. A tile spans 18 samples, so it meets at most two per axis.
const ANCHOR: i32 = 32;

struct Job {
    // The tile's first sample on the planet's grid, in voxels of this level.
    index: vec3<i32>,
    // The edge of one voxel at the tile's level.
    voxel: f32,
    radius: f32,
    slot: u32,
    planet: u32,
    // 1 for a plane: altitude is `y`, up is +Y (#1950).
    plane: u32,
    // |anchor|² − radius² for the eight anchors the tile meets, x fastest, taken in f64 on the CPU:
    // what keeps the altitude exact far out.
    excess: array<f32, 8>,
    // The finest level's voxel: the step the material measures slope with, at every level (#1951).
    fine: f32,
    // Its terrain's range of `stamps` (#1954).
    first: u32,
    count: u32,
    level: u32,
}

// Mirrors `GpuStamp` in stamp.rs.
struct Stamp {
    // The centre in finest voxels, and what that dropped in metres.
    centre: vec3<i32>,
    shape: u32,
    rest: vec3<f32>,
    operation: u32,
    // Rows of the turn into the stamp's space.
    x: vec3<f32>,
    smooth_radius: f32,
    y: vec3<f32>,
    opacity: f32,
    z: vec3<f32>,
    layer: u32,
    size: vec3<f32>,
    paint: f32,
    field: u32,
    gain: f32,
    pad: vec2<u32>,
}

@group(0) @binding(0) var<storage, read> jobs: array<Job>;
@group(0) @binding(1) var atlas: texture_storage_3d<r16float, write>;
// The material pass reads what the distance pass wrote, and writes each sample's layers (#1951).
@group(0) @binding(2) var samples: texture_3d<f32>;
@group(0) @binding(3) var materials: texture_storage_3d<r32uint, write>;
@group(0) @binding(4) var<storage, read> stamps: array<Stamp>;
// Every terrain's fields (#709): eight-word descriptors, then the texels they point into.
@group(0) @binding(5) var<storage, read> fields: array<u32>;

// The jobs this dispatch runs, a workgroup each (#2076): the CPU's whole batch, or the runtime's chunk.
struct Slice {
    first: u32,
    count: u32,
}
@group(0) @binding(6) var<storage, read> slice: Slice;

// Job `w`'s sample `v` as the generator reads it.
fn input_at(w: u32, v: vec3<u32>) -> PlanetInput {
    return input_near(w, v, vec3<f32>(0.0));
}

// The same, `delta` metres away: through the sample's anchor, so it stays exact far out.
fn input_near(w: u32, v: vec3<u32>, delta: vec3<f32>) -> PlanetInput {
    let job = jobs[w];
    let base = job.index & vec3<i32>(-ANCHOR);
    // From the grid index, and the altitude from an anchor fixed on the grid, not from the
    // tile: a neighbour reaches a shared sample through the same integers, so both store the
    // same bits and their meshes meet (#1933, #393).
    let grid = job.index + vec3<i32>(v);
    let position = vec3<f32>(grid) * job.voxel + delta;
    let distance = length(position);
    let anchor = grid & vec3<i32>(-ANCHOR);
    let k = vec3<u32>((anchor - base) / ANCHOR);
    let origin = vec3<f32>(anchor) * job.voxel;
    let local = vec3<f32>(grid - anchor) * job.voxel + delta;
    // |o + l| − R = (|o|² − R² + 2o·l + l²) / (|o + l| + R): no f32 radius is subtracted.
    let excess = jobs[w].excess[k.x + 2u * k.y + 4u * k.z];
    var input: PlanetInput;
    input.position = position;
    input.altitude = (excess + 2.0 * dot(origin, local) + dot(local, local))
        / (distance + job.radius);
    input.direction = position / max(distance, 1e-6);
    // `y` is an integer times the voxel, exact without anchors.
    if (job.plane == 1u) {
        input.altitude = position.y;
        input.direction = vec3<f32>(0.0, 1.0, 0.0);
    }
    input.radius = job.radius;
    input.planet = job.planet;
    return input;
}

// Sample `v` of job `w`, `delta` metres away, in stamp `s`'s space. The offset from the centre is
// taken in whole finest voxels first, so no large float is ever subtracted.
fn stamp_local(w: u32, v: vec3<u32>, delta: vec3<f32>, s: Stamp) -> vec3<f32> {
    let job = jobs[w];
    let fine_index = (job.index + vec3<i32>(v)) * i32(1u << job.level);
    let offset = vec3<f32>(fine_index - s.centre) * job.fine + delta - s.rest;
    return vec3<f32>(dot(s.x, offset), dot(s.y, offset), dot(s.z, offset));
}

// Íñigo Quílez's exact primitives; `size` as `GpuStamp` packs it.
fn stamp_distance(s: Stamp, p: vec3<f32>, planet: u32) -> f32 {
    let z = s.size;
    switch s.shape {
        case 1u: {
            let q = abs(p) - z;
            return length(max(q, vec3<f32>(0.0))) + min(max(q.x, max(q.y, q.z)), 0.0);
        }
        case 2u: {
            return length(p - vec3<f32>(0.0, clamp(p.y, -z.y, z.y), 0.0)) - z.x;
        }
        case 3u: {
            return length(vec2<f32>(length(p.xz) - z.x, p.y)) - z.y;
        }
        case 4u: {
            return stamp_cone(p, z.x, z.y);
        }
        // A `volume` shader in the stamp's space, kept inside its bounding sphere (#1957).
        case 5u: {
            var input: PlanetInput;
            input.position = p;
            input.altitude = p.y;
            input.direction = vec3<f32>(0.0, 1.0, 0.0);
            input.radius = z.x;
            input.planet = planet;
            input.slope = 0.0;
            return max(stamp_volume(s.field, input), length(p) - z.x);
        }
        case 6u: {
            return stamp_field(s, p);
        }
        default: {
            return length(p) - z.x;
        }
    }
}

// A `.kfield` over the stamp's box (#709), filtered by hand: `distance` in `field.rs` filters the
// same texels with the same weights, which a hardware sampler's fixed-point ones would not be.
fn stamp_field(s: Stamp, p: vec3<f32>) -> f32 {
    let half = max(s.size, vec3<f32>(1e-6));
    let q = clamp(p, -half, half);
    let t = q / half * 0.5 + 0.5;
    let d = s.field * 8u;
    let n = max(vec3<u32>(fields[d + 2u], fields[d + 3u], fields[d + 4u]), vec3<u32>(1u));
    let ax = field_along(t.x, n.x);
    let az = field_along(t.z, n.z);
    let x0 = ax.i;
    let x1 = ax.j;
    let z0 = az.i;
    let z1 = az.j;
    if (fields[d + 1u] == 0u) {
        let r0 = field_lerp(field_at(d, n, x0, 0u, z0), field_at(d, n, x1, 0u, z0), ax.w);
        let r1 = field_lerp(field_at(d, n, x0, 0u, z1), field_at(d, n, x1, 0u, z1), ax.w);
        let h = field_lerp(r0, r1, az.w);
        let surface = -half.y + 2.0 * half.y * h;
        let b = abs(p) - half;
        let boxed = length(max(b, vec3<f32>(0.0))) + min(max(b.x, max(b.y, b.z)), 0.0);
        return max((p.y - surface) * s.gain, boxed);
    }
    let ay = field_along(t.y, n.y);
    let y0 = ay.i;
    let y1 = ay.j;
    let a0 = field_lerp(field_at(d, n, x0, y0, z0), field_at(d, n, x1, y0, z0), ax.w);
    let a1 = field_lerp(field_at(d, n, x0, y0, z1), field_at(d, n, x1, y0, z1), ax.w);
    let b0 = field_lerp(field_at(d, n, x0, y1, z0), field_at(d, n, x1, y1, z0), ax.w);
    let b1 = field_lerp(field_at(d, n, x0, y1, z1), field_at(d, n, x1, y1, z1), ax.w);
    let v = field_lerp(field_lerp(a0, a1, az.w), field_lerp(b0, b1, az.w), ay.w);
    return v * s.gain + length(p - q);
}

// Texel indices stay integers: a float carrying them could drift a texel.
struct Along {
    i: u32,
    j: u32,
    w: f32,
}

// The two texels around `t` (0..1 over `n` texels) and how far between them.
fn field_along(t: f32, n: u32) -> Along {
    let x = t * f32(n - 1u);
    let i = min(u32(max(floor(x), 0.0)), max(n, 2u) - 2u);
    let j = min(i + 1u, n - 1u);
    return Along(i, j, clamp(x - f32(i), 0.0, 1.0));
}

fn field_lerp(a: f32, b: f32, f: f32) -> f32 {
    return a + (b - a) * f;
}

// Texel (x, y, z) of the field whose descriptor starts at word `d`: two `u16` per word.
fn field_at(d: u32, n: vec3<u32>, x: u32, y: u32, z: u32) -> f32 {
    let i = x + n.x * (y + n.y * z);
    let word = fields[fields[d] + i / 2u];
    let texel = (word >> ((i & 1u) * 16u)) & 0xffffu;
    let lo = bitcast<f32>(fields[d + 5u]);
    let hi = bitcast<f32>(fields[d + 6u]);
    return lo + (hi - lo) * (f32(texel) / 65535.0);
}

// Base radius `r` at `-h`, apex at `+h`.
fn stamp_cone(p: vec3<f32>, r: f32, h: f32) -> f32 {
    let q = vec2<f32>(length(p.xz), p.y);
    let k1 = vec2<f32>(0.0, h);
    let k2 = vec2<f32>(-r, 2.0 * h);
    let cap = select(0.0, r, q.y < 0.0);
    let ca = vec2<f32>(q.x - min(q.x, cap), abs(q.y) - h);
    let t = clamp(dot(k1 - q, k2) / max(dot(k2, k2), 1.0e-30), 0.0, 1.0);
    let cb = q - k1 + k2 * t;
    let sign = select(1.0, -1.0, cb.x < 0.0 && ca.y < 0.0);
    return sign * sqrt(min(dot(ca, ca), dot(cb, cb)));
}

// Íñigo Quílez's polynomial smooth minimum; `k` 0 is the hard one.
fn stamp_smooth_min(a: f32, b: f32, k: f32) -> f32 {
    if (!(k > 0.0)) {
        return min(a, b);
    }
    let h = max(k - abs(a - b), 0.0) / k;
    return min(a, b) - h * h * k * 0.25;
}

// The generator's SDF with the terrain's stamps applied, in order (#1954).
fn stamped(w: u32, v: vec3<u32>, delta: vec3<f32>) -> f32 {
    var d = planet(input_near(w, v, delta));
    let job = jobs[w];
    for (var i = 0u; i < job.count; i++) {
        let s = stamps[job.first + i];
        let at = stamp_distance(s, stamp_local(w, v, delta, s), job.planet);
        var applied = stamp_smooth_min(d, at, s.smooth_radius);
        if (s.operation == 1u) {
            applied = -stamp_smooth_min(-d, at, s.smooth_radius);
        } else if (s.operation == 2u) {
            applied = -stamp_smooth_min(-d, -at, s.smooth_radius);
        }
        d = d + (applied - d) * s.opacity;
    }
    return d;
}

// The layers `weights` with each painting stamp's layer laid over the surface it made.
fn stamp_paint(w: u32, v: vec3<u32>, delta: vec3<f32>, weights: array<f32, LAYERS>) -> array<f32, LAYERS> {
    var out = weights;
    let job = jobs[w];
    for (var i = 0u; i < job.count; i++) {
        let s = stamps[job.first + i];
        if (!(s.paint > 0.0)) {
            continue;
        }
        let at = abs(stamp_distance(s, stamp_local(w, v, delta, s), job.planet));
        let edge = max(s.smooth_radius, 2.0 * job.fine);
        let cover = (1.0 - smoothstep(0.0, edge, at)) * s.paint * s.opacity;
        for (var l = 0u; l < LAYERS; l++) {
            out[l] = out[l] * (1.0 - cover);
        }
        out[s.layer] = out[s.layer] + cover;
    }
    return out;
}

fn tile_corner(slot: u32) -> vec3<i32> {
    let tile = vec3<u32>(slot % TILES_X, (slot / TILES_X) % TILES_Y, slot / (TILES_X * TILES_Y));
    return vec3<i32>(tile * TILE_DIM);
}

fn voxel_of(i: u32) -> vec3<u32> {
    return vec3<u32>(i % TILE_DIM, (i / TILE_DIM) % TILE_DIM, i / (TILE_DIM * TILE_DIM));
}

@compute @workgroup_size(256)
fn generate_main(
    @builtin(workgroup_id) wid: vec3<u32>,
    @builtin(num_workgroups) groups: vec3<u32>,
    @builtin(local_invocation_id) lid: vec3<u32>,
) {
    let k = wid.x + wid.y * groups.x;
    if (k >= slice.count) {
        return;
    }
    let j = slice.first + k;
    let job = jobs[j];
    let corner = tile_corner(job.slot);
    for (var i = lid.x; i < TILE_DIM * TILE_DIM * TILE_DIM; i += WORKGROUP) {
        let v = voxel_of(i);
        let sdf = clamp(stamped(j, v, vec3<f32>(0.0)) / job.voxel, -BAND, BAND);
        textureStore(atlas, corner + vec3<i32>(v), vec4<f32>(sdf, 0.0, 0.0, 0.0));
    }
}

// Samples further from the surface than this, in voxels, give no vertex its material.
const NEAR: f32 = 2.0;

// The generator's gradient `delta` from sample `v`, over the finest voxel: the slope a level shows
// would smooth with its voxel, and the ground would change rock for grass as the camera moves.
fn gradient(w: u32, v: vec3<u32>, delta: vec3<f32>) -> vec3<f32> {
    let h = jobs[w].fine;
    var out = vec3<f32>(0.0);
    for (var axis = 0u; axis < 3u; axis++) {
        var e = vec3<f32>(0.0);
        e[axis] = h;
        out[axis] = stamped(w, v, delta + e) - stamped(w, v, delta - e);
    }
    return out;
}

// The four heaviest of a sample's layer weights, packed as `MATERIAL_FORMAT` in atlas.rs says:
// ids 5 bits each, then the first three weights over their sum in 4 bits each. None weighs: layer 0.
fn strongest(weights: array<f32, LAYERS>) -> u32 {
    var all = weights;
    var ids = vec4<u32>(0u);
    var top = vec4<f32>(0.0);
    for (var l = 0u; l < LAYERS; l++) {
        let w = all[l];
        if (w <= top.w) {
            continue;
        }
        // Insertion into a sorted four: each place takes the one above it until `w` fits.
        top.w = top.z;
        ids.w = ids.z;
        if (w <= top.z) {
            top.z = w;
            ids.z = l;
            continue;
        }
        top.z = top.y;
        ids.z = ids.y;
        if (w <= top.y) {
            top.y = w;
            ids.y = l;
            continue;
        }
        top.y = top.x;
        ids.y = ids.x;
        top.x = w;
        ids.x = l;
    }
    let sum = top.x + top.y + top.z + top.w;
    if (sum <= 0.0) {
        return 15u << 20u;
    }
    let share = vec3<u32>(round(top.xyz / sum * 15.0));
    return ids.x | (ids.y << 5u) | (ids.z << 10u) | (ids.w << 15u)
        | (share.x << 20u) | (share.y << 24u) | (share.z << 28u);
}

@compute @workgroup_size(256)
fn material_main(
    @builtin(workgroup_id) wid: vec3<u32>,
    @builtin(num_workgroups) groups: vec3<u32>,
    @builtin(local_invocation_id) lid: vec3<u32>,
) {
    let k = wid.x + wid.y * groups.x;
    if (k >= slice.count) {
        return;
    }
    let j = slice.first + k;
    let corner = tile_corner(jobs[j].slot);
    for (var i = lid.x; i < TILE_DIM * TILE_DIM * TILE_DIM; i += WORKGROUP) {
        let v = voxel_of(i);
        var packed = 0u;
        if (abs(textureLoad(samples, corner + vec3<i32>(v), 0).x) < NEAR) {
            // Measured on the surface the sample stands for, not at the sample: on a coarse level
            // that is metres off, and a height rule would paint it as a peak.
            let toward = gradient(j, v, vec3<f32>(0.0));
            let size = length(toward);
            var input = input_at(j, v);
            var delta = vec3<f32>(0.0);
            if (size > 1e-6) {
                let normal = toward / size;
                let up = input.direction;
                delta = -normal * stamped(j, v, delta);
                input = input_near(j, v, delta);
                input.slope = 1.0 - dot(normal, up);
            }
            packed = strongest(stamp_paint(j, v, delta, planet_material(input)));
        }
        textureStore(materials, corner + vec3<i32>(v), vec4<u32>(packed));
    }
}

// gi_surfels.wgsl — the GIBS surfel pool (#2149), after Wicked Engine's surfel GI (MIT,
// github.com/turanszkij/WickedEngine, shaders/surfel_*.hlsl). Surfels are listed in the camera's
// froxels, rebuilt every frame: a surfel keeps its size on screen and a froxel grows with depth,
// so each touches a bounded few. Alive and dead slots are index lists under atomics: nothing links
// one slot to another (#2114, #2130).

struct SurfelFrame {
    clip_from_world: mat4x4<f32>,
    world_from_clip: mat4x4<f32>,
    // Last frame's matrix and eye, which the history was written with.
    last_clip: mat4x4<f32>,
    last_eye: vec4<f32>,
    // xyz the eye, w the world size of one pixel one metre away.
    eye: vec4<f32>,
    // xy the render size, z the froxels, w the capacity.
    size: vec4<u32>,
    // x the frame, y the cell lists' capacity, z this frame's alive list, w the next frame's.
    life: vec4<u32>,
    // x the radius in pixels, y the exposure, z the decal slab in metres near the camera, w the spawn gap
    // near the camera, as a fraction of the radius.
    tune: vec4<f32>,
    // xy output pixels per render pixel, zw the output size.
    paint: vec4<f32>,
    // The sky a missed ray sees, as radiance `a + B·d`: rgb `a`, then B's x, y and z columns.
    // `inti_ambient`'s two colours, or the atmosphere's sky-view LUT projected on the GPU (#248).
    sky: array<vec4<f32>, 4>,
    // x the debug paint (0 off, 1 surfels, 2 irradiance), y rays a surfel on its turn, z 1 when last
    // frame's history matches this frame's view, w the boosted rays a frame may hand out.
    mode: vec4<u32>,
    // The casting sun: xyz where its light travels, w 1 when the scene has one; then its colour
    // times its intensity.
    sun: vec4<f32>,
    sun_color: vec4<f32>,
    // y how far a hardware ray looks for a hit (#2152), w 1 when the sun's shadow pages are bound.
    hardware: vec4<f32>,
    // The sky's up at the eye (#2162): away from the nearest planet's centre.
    up: vec4<f32>,
    // The nearest body: xyz its centre, w its radius, 0 without one.
    body: vec4<f32>,
}

// `MeshInstance` in scene.rs, field for field.
struct SurfelInstance {
    transform: mat4x4<f32>,
    mesh_id: u32,
    material_id: u32,
    lod_bias: f32,
    lod_force_level: i32,
    group_base: u32,
    flags: u32,
    layers: u32,
    // A hash of the draw key: the row's identity while the rows around it reorder.
    tint: u32,
}

const SURFEL_GROUP: u32 = 64u;
// `TRI_ID_BITS` in vbuf64.rs.
const SURFEL_TRI_BITS: u32 = 7u;
// Radius doublings past the smallest surfel: the radius cap, and the scale the spacing grows over.
const SURFEL_LEVELS: u32 = 16u;
// The smallest radius in metres.
const SURFEL_MIN_RADIUS: f32 = 0.05;
// Depth slices of the froxel grid, from `SURFEL_NEAR` metres, each as deep as a froxel is wide.
// Mirrors `SLICES` in pool.rs.
const SURFEL_SLICES: u32 = 128u;
const SURFEL_NEAR: f32 = 0.05;
// A froxel's side in pixels never drops under this, or a tiny radius makes millions of cells.
// Mirrors `FROXEL_MIN` in pool.rs.
const SURFEL_FROXEL_MIN: f32 = 16.0;
// A surfel is listed in at most this many froxels either side of its centre, per axis.
const SURFEL_SPAN: i32 = 4;
// A froxel stops spawning at this many surfels; a gather reads at most twice it.
const SURFEL_CELL_LIMIT: u32 = 256u;
const SURFEL_NO_KEY: u32 = 0xffffffffu;
// Set on `surfel_meta.y` when a lower slot already sits where this one does.
const SURFEL_REDUNDANT: u32 = 0x100u;
// Set by the cover pass on the surfel that most covers an over-covered tile: recycled next update.
const SURFEL_CROWDED: u32 = 0x200u;
// Mirrors `INSTANCE_PLANET` in kooch_render, and the tint's planet half.
const SURFEL_PLANET: u32 = 32u;
const SURFEL_PLANET_MASK: u32 = 0xffff0000u;
const SURFEL_THIN_HYSTERESIS: f32 = 0.75;
const SURFEL_THIN_RATE: f32 = 0.1;
// Frames unseen over which a surfel becomes worth recycling.
const SURFEL_RECENCY_MIN: f32 = 32.0;
const SURFEL_RECENCY_MAX: f32 = 200.0;
const SURFEL_RECYCLE_FAR: f32 = 200.0;
const SURFEL_RECYCLE_BOOST: f32 = 3.0;
const SURFEL_PRESSURE_FLOOR: f32 = 0.02;
// Off-screen surfels are kept until the pool is this full, so a look away and back keeps the light.
const SURFEL_TRICKLE_START: f32 = 0.75;
const SURFEL_OVERFLOW_GAIN: f32 = 0.25;
const SURFEL_LIVE_TARGET: f32 = 0.8;

const STATE_COUNT: u32 = 0u;
const STATE_NEXT: u32 = 1u;
const STATE_DEAD: u32 = 2u;
const STATE_CELLS: u32 = 3u;
const STATE_SPAWNED: u32 = 4u;
const STATE_DROPPED: u32 = 5u;
const STATE_RETIRED: u32 = 6u;
// Boosted rays handed out this frame against the budget.
const STATE_RAYS: u32 = 7u;
// Who asked for the rays (#2176), read back into the capture's `gi rays` note: surfels that traced
// and that waited for their turn, then rays by requester and the extra the budget refused.
const STATE_TRACED: u32 = 8u;
const STATE_WAITED: u32 = 9u;
const STATE_BASE: u32 = 10u;
const STATE_BOOST: u32 = 11u;
const STATE_NEWBORN: u32 = 12u;
const STATE_ASLEEP: u32 = 13u;
const STATE_DENIED: u32 = 14u;
const STATE_WORDS: u32 = 16u;

@group(0) @binding(0) var<uniform> surfels: SurfelFrame;
// xyz the position, w the radius, which is its level's cell size.
@group(0) @binding(1) var<storage, read_write> place: array<vec4<f32>>;
// x the octahedral normal, y the frames it was traced (low byte) and the redundant flag, z the frame
// it was last seen, w the frames of rays it has averaged (low byte) and its relative variance (f16).
@group(0) @binding(2) var<storage, read_write> surfel_meta: array<vec4<u32>>;
// Two alive lists, this frame's and the next's, then the dead stack: capacity each.
@group(0) @binding(3) var<storage, read_write> lists: array<u32>;
@group(0) @binding(4) var<storage, read_write> state: array<atomic<i32>>;
// Each cell's count, then its first item.
@group(0) @binding(5) var<storage, read_write> grid: array<atomic<u32>>;
@group(0) @binding(6) var<storage, read_write> items: array<u32>;
// Three entries a slot, one per colour channel: the incoming radiance's mean and its mean times the
// direction, as four f16 (see `gi_trace`).
@group(0) @binding(7) var<storage, read_write> sh: array<vec2<u32>>;
@group(0) @binding(8) var depth_tex: texture_depth_2d;
@group(0) @binding(9) var color_out: texture_storage_2d<rgba8unorm, write>;
// webgiya's guiding lobes, `SLG_FLOATS` a slot (#2166).
@group(0) @binding(10) var<storage, read_write> guiding: array<f32>;
// What the shading's ambient reads: irradiance over π, alpha the cover.
@group(0) @binding(11) var irradiance_out: texture_storage_2d<rgba16float, write>;
// Two entries a slot, what keeps a surfel on the mesh it spawned on as Wicked's primitive does:
// the local position's bits and the instance row, then the row's tint and the local normal.
@group(0) @binding(12) var<storage, read_write> anchor: array<vec4<u32>>;
@group(0) @binding(13) var vbuf: texture_storage_2d<r64uint, read>;
@group(0) @binding(14) var<storage, read> visible_meshlets: array<vec2<u32>>;
@group(0) @binding(15) var<storage, read> instances: array<SurfelInstance>;
// The multiscale mean estimator's state a slot, as f16 pairs (see `Estimate`).
@group(0) @binding(16) var<storage, read_write> estimate: array<vec4<u32>>;
// Last frame's gathered irradiance and this frame's, rgb the light and a its distance from the eye.
@group(0) @binding(17) var history_in: texture_2d<f32>;
@group(0) @binding(18) var history_out: texture_storage_2d<rgba16float, write>;
// Each pixel's shaded base colour this frame, alpha 0 where none was written (#2158).
@group(0) @binding(30) var albedo_tex: texture_2d<f32>;
// What each slot learnt of the albedo under it, `pack4x8unorm`, alpha 0 while it knows nothing.
@group(0) @binding(31) var<storage, read_write> surfel_albedo: array<u32>;
// webgiya's radial depth, `DEPTH_TEXELS`² moments a slot, against leaks (#2166).
@group(0) @binding(32) var<storage, read_write> radial: array<vec4<f32>>;

fn capacity() -> u32 {
    return surfels.size.w;
}

fn cell_total() -> u32 {
    return surfels.size.z;
}

fn dead_base() -> u32 {
    return 2u * capacity();
}

fn surfel_hash(x: u32) -> u32 {
    var h = x * 747796405u + 2891336453u;
    h = ((h >> ((h >> 28u) + 4u)) ^ h) * 277803737u;
    return (h >> 22u) ^ h;
}

fn hash01(x: u32) -> f32 {
    return f32(surfel_hash(x) & 0xffffffu) / 16777216.0;
}

fn world_at(pixel: vec2<u32>, depth: f32) -> vec3<f32> {
    let uv = (vec2<f32>(pixel) + vec2<f32>(0.5)) / vec2<f32>(surfels.size.xy);
    let hom = surfels.world_from_clip * vec4<f32>(uv.x * 2.0 - 1.0, 1.0 - uv.y * 2.0, depth, 1.0);
    if abs(hom.w) < 1e-12 {
        return vec3<f32>(1e30);
    }
    return hom.xyz / hom.w;
}

fn oct_pack(n: vec3<f32>) -> u32 {
    var p = n.xy / max(abs(n.x) + abs(n.y) + abs(n.z), 1e-12);
    if n.z < 0.0 {
        p = (vec2<f32>(1.0) - abs(p.yx)) * select(vec2<f32>(-1.0), vec2<f32>(1.0), p >= vec2<f32>(0.0));
    }
    return pack2x16snorm(p);
}

fn oct_unpack(packed: u32) -> vec3<f32> {
    let p = unpack2x16snorm(packed);
    var n = vec3<f32>(p, 1.0 - abs(p.x) - abs(p.y));
    let fold = max(-n.z, 0.0);
    n.x = n.x + select(fold, -fold, n.x >= 0.0);
    n.y = n.y + select(fold, -fold, n.y >= 0.0);
    return normalize(n);
}

fn cell_size(level: u32) -> f32 {
    return SURFEL_MIN_RADIUS * f32(1u << level);
}

// Two surfel radii on screen: a surfel spans about two froxels a side.
fn froxel_side() -> f32 {
    return max(2.0 * surfels.tune.x, SURFEL_FROXEL_MIN);
}

fn froxel_dims() -> vec3<i32> {
    let xy = vec2<i32>(ceil(vec2<f32>(surfels.size.xy) / froxel_side()));
    return vec3<i32>(xy, i32(SURFEL_SLICES));
}

// The slice of a view depth: each slice is as deep as a froxel is wide there.
fn slice_of(depth: f32) -> i32 {
    let ratio = log(1.0 + froxel_side() * surfels.eye.w);
    let slice = floor(log(max(depth, SURFEL_NEAR) / SURFEL_NEAR) / ratio);
    return i32(clamp(slice, 0.0, f32(SURFEL_SLICES - 1u)));
}

fn froxel_index(c: vec3<i32>) -> u32 {
    let dims = froxel_dims();
    let k = (u32(c.y) * u32(dims.x) + u32(c.x)) * SURFEL_SLICES + u32(c.z);
    return min(k, max(cell_total(), 1u) - 1u);
}

fn cell_first(k: u32) -> u32 {
    return atomicLoad(&grid[cell_total() + k]);
}

// `world` in render pixels, z its view depth; the pixel is clamped so a point far off screen stays
// in integer range.
fn froxel_pixel(world: vec3<f32>) -> vec3<f32> {
    let clip = surfels.clip_from_world * vec4<f32>(world, 1.0);
    let w = max(clip.w, SURFEL_NEAR);
    let uv = clip.xy / w * vec2<f32>(0.5, -0.5) + vec2<f32>(0.5);
    let pixel = clamp(uv * vec2<f32>(surfels.size.xy), vec2<f32>(-1e6), vec2<f32>(1e6));
    return vec3<f32>(pixel, clip.w);
}

// The froxel a point falls in, clamped onto the grid.
fn froxel_of(world: vec3<f32>) -> u32 {
    let at = froxel_pixel(world);
    let xy = clamp(vec2<i32>(floor(at.xy / froxel_side())), vec2<i32>(0), froxel_dims().xy - 1);
    return froxel_index(vec3<i32>(xy, slice_of(at.z)));
}

struct Froxels {
    lo: vec3<i32>,
    hi: vec3<i32>,
}

// The froxels a surfel's sphere overlaps, none (`lo` past `hi`) behind the eye or off screen.
fn froxels_of(p: vec4<f32>) -> Froxels {
    let at = froxel_pixel(p.xyz);
    if !(at.z + p.w > SURFEL_NEAR) {
        return Froxels(vec3<i32>(1), vec3<i32>(0));
    }
    let side = froxel_side();
    let reach = p.w / (surfels.eye.w * max(at.z, SURFEL_NEAR));
    let centre = vec3<i32>(vec2<i32>(floor(at.xy / side)), slice_of(at.z));
    var lo = vec3<i32>(vec2<i32>(floor((at.xy - reach) / side)), slice_of(at.z - p.w));
    var hi = vec3<i32>(vec2<i32>(floor((at.xy + reach) / side)), slice_of(at.z + p.w));
    lo = max(lo, max(centre - vec3<i32>(SURFEL_SPAN), vec3<i32>(0)));
    hi = min(hi, min(centre + vec3<i32>(SURFEL_SPAN), froxel_dims() - 1));
    return Froxels(lo, hi);
}

// The radius that keeps exactly `tune.x` pixels on screen at `p`, unquantised (#2185, W298
// SurfelGI's `calcSurfelRadius`, MIT): recomputed every frame, so every surfel looks the same size
// and their count follows the screen, not the distance.
fn surfel_radius(p: vec3<f32>) -> f32 {
    let dist = distance(p, surfels.eye.xyz);
    let want = surfels.tune.x * surfels.eye.w * dist;
    return clamp(want, SURFEL_MIN_RADIUS, cell_size(SURFEL_LEVELS - 1u));
}

// The radius at `p` in doublings of the smallest, unfloored.
fn level_continuous(p: vec3<f32>) -> f32 {
    let dist = distance(p, surfels.eye.xyz);
    let want = surfels.tune.x * surfels.eye.w * dist;
    return log2(max(want / SURFEL_MIN_RADIUS, 1.0));
}

fn radius_level(radius: f32) -> f32 {
    return log2(max(radius / SURFEL_MIN_RADIUS, 1.0));
}

// Past here a surfel would need more than twice the top radius to cover its pixels, or the far
// layer lights the ground instead (#2153): none spawn (#2158) and those there go.
fn beyond_reach(p: vec3<f32>) -> bool {
    return level_continuous(p) >= f32(SURFEL_LEVELS) || far_takes(p);
}

// The gap a spawn needs to its nearest neighbour, as a fraction of the radius: dense near, sparse
// far, growing smoothly so no distance shows a step.
fn spacing(radius: f32) -> f32 {
    let near = surfels.tune.w;
    let t = saturate(radius_level(radius) / f32(SURFEL_LEVELS - 1u));
    return mix(near, min(near + 0.3, 1.0), t);
}

fn inverse3(m: mat3x3<f32>) -> mat3x3<f32> {
    let a = cross(m[1], m[2]);
    let b = cross(m[2], m[0]);
    let c = cross(m[0], m[1]);
    let det = dot(m[0], a);
    if !(abs(det) > 1e-20) {
        return mat3x3<f32>(vec3<f32>(0.0), vec3<f32>(0.0), vec3<f32>(0.0));
    }
    return transpose(mat3x3<f32>(a, b, c)) * (1.0 / det);
}

fn linear_of(m: mat4x4<f32>) -> mat3x3<f32> {
    return mat3x3<f32>(m[0].xyz, m[1].xyz, m[2].xyz);
}

// The instance row drawn at `pixel`, or none over the sky.
fn row_at(pixel: vec2<u32>) -> u32 {
    let packed = textureLoad(vbuf, vec2<i32>(pixel)).x;
    if packed == 0lu {
        return SURFEL_NO_KEY;
    }
    let cluster = u32(packed) >> SURFEL_TRI_BITS;
    if cluster >= arrayLength(&visible_meshlets) {
        return SURFEL_NO_KEY;
    }
    let row = visible_meshlets[cluster].x;
    return select(SURFEL_NO_KEY, row, row < arrayLength(&instances));
}

// Pins a newborn to the row drawn under it, in that row's local space; on terrain, in its planet's,
// since the row is handed to another block whenever the LOD moves.
fn anchor_to(slot: u32, row: u32, world: vec3<f32>, n: vec3<f32>) {
    if row == SURFEL_NO_KEY {
        anchor[slot * 2u] = vec4<u32>(0u, 0u, 0u, SURFEL_NO_KEY);
        anchor[slot * 2u + 1u] = vec4<u32>(0u);
        return;
    }
    let m = instances[row].transform;
    if (instances[row].flags & SURFEL_PLANET) != 0u {
        let turn = linear_of(m);
        let planet = instances[row].tint & SURFEL_PLANET_MASK;
        anchor[slot * 2u] = vec4<u32>(bitcast<vec3<u32>>(transpose(turn) * world), row);
        anchor[slot * 2u + 1u] = vec4<u32>(planet, oct_pack(transpose(turn) * n), 1u, 0u);
        return;
    }
    let inv = inverse3(linear_of(m));
    let local = inv * (world - m[3].xyz);
    let local_n = normalize(transpose(linear_of(m)) * n);
    anchor[slot * 2u] = vec4<u32>(bitcast<vec3<u32>>(local), row);
    anchor[slot * 2u + 1u] = vec4<u32>(instances[row].tint, oct_pack(local_n), 0u, 0u);
}

// Where an anchored surfel's mesh holds it this frame: w 1 when it still stands, 0 when its row now
// draws something else or nothing, the Wicked surface load failing.
fn anchored(slot: u32, p: vec4<f32>, n: vec3<f32>, out_n: ptr<function, vec3<f32>>) -> vec4<f32> {
    let a = anchor[slot * 2u];
    *out_n = n;
    if a.w == SURFEL_NO_KEY {
        return vec4<f32>(p.xyz, 1.0);
    }
    if a.w >= arrayLength(&instances) {
        return vec4<f32>(p.xyz, 0.0);
    }
    let b = anchor[slot * 2u + 1u];
    let inst = instances[a.w];
    if b.z == 1u {
        // A row of another planet now: its turn would carry the surfel there.
        if (inst.flags & SURFEL_PLANET) == 0u || (inst.tint & SURFEL_PLANET_MASK) != b.x {
            return vec4<f32>(p.xyz, 0.0);
        }
        let turn = linear_of(inst.transform);
        *out_n = normalize(turn * oct_unpack(b.y));
        return vec4<f32>(turn * bitcast<vec3<f32>>(a.xyz), 1.0);
    }
    if inst.tint != b.x {
        return vec4<f32>(p.xyz, 0.0);
    }
    let lin = linear_of(inst.transform);
    let world_n = transpose(inverse3(lin)) * oct_unpack(b.y);
    if !(dot(world_n, world_n) > 1e-12) {
        return vec4<f32>(p.xyz, 0.0);
    }
    *out_n = normalize(world_n);
    return vec4<f32>(lin * bitcast<vec3<f32>>(a.xyz) + inst.transform[3].xyz, 1.0);
}

// The whole pool back to dead and every cell empty: the ledger's start.
@compute @workgroup_size(SURFEL_GROUP)
fn gi_reset(@builtin(global_invocation_id) id: vec3<u32>) {
    let i = id.x;
    if i < capacity() {
        surfel_meta[i] = vec4<u32>(0u);
        lists[dead_base() + i] = capacity() - 1u - i;
    }
    if i < cell_total() {
        atomicStore(&grid[i], 0u);
    }
    if i == 0u {
        atomicStore(&state[STATE_NEXT], 0);
        atomicStore(&state[STATE_DEAD], i32(capacity()));
    }
}

// Every cell empty; lane 0 turns last frame's next list into this frame's.
@compute @workgroup_size(SURFEL_GROUP)
fn gi_clear(@builtin(global_invocation_id) id: vec3<u32>) {
    if id.x < cell_total() {
        atomicStore(&grid[id.x], 0u);
    }
    if id.x == 0u {
        let cap = i32(capacity());
        atomicStore(&state[STATE_COUNT], clamp(atomicLoad(&state[STATE_NEXT]), 0, cap));
        atomicStore(&state[STATE_NEXT], 0);
        atomicStore(&state[STATE_DEAD], clamp(atomicLoad(&state[STATE_DEAD]), 0, cap));
        for (var i = STATE_CELLS; i < STATE_WORDS; i = i + 1u) {
            atomicStore(&state[i], 0);
        }
    }
}

// The chance a surfel is recycled this frame: long unseen while the pool fills, any surfel once it
// is over its target, and a redundant one always a little.
fn recycle_odds(p: vec4<f32>, m: vec4<u32>, alive: u32) -> f32 {
    let unseen = f32(min(surfels.life.x - m.z, 255u));
    let recency = smoothstep(SURFEL_RECENCY_MIN, SURFEL_RECENCY_MAX, unseen);
    let far = saturate(distance(p.xyz, surfels.eye.xyz) / SURFEL_RECYCLE_FAR);
    let bias = mix(1.0, SURFEL_RECYCLE_BOOST, far);
    let pressure = f32(alive) / (f32(capacity()) * SURFEL_LIVE_TARGET);
    let trickle = saturate((pressure - SURFEL_TRICKLE_START) / (1.0 - SURFEL_TRICKLE_START));
    var odds = max(
        recency * bias * SURFEL_PRESSURE_FLOOR * trickle,
        saturate(pressure - 1.0) * bias * SURFEL_OVERFLOW_GAIN,
    );
    if (m.y & SURFEL_REDUNDANT) != 0u {
        odds = max(odds, SURFEL_THIN_RATE);
    }
    if (m.y & SURFEL_CROWDED) != 0u {
        odds = 1.0;
    }
    return odds;
}

// Per alive surfel: recycled to the dead stack, or resized to its distance, moved to the next list and
// counted into the cells it touches. Past the surfels' reach a slot only holds the pool back from
// the near field, so it goes back at once; a spawn rewrites every buffer the slot owns.
@compute @workgroup_size(SURFEL_GROUP)
fn gi_update(@builtin(global_invocation_id) id: vec3<u32>) {
    let alive = u32(atomicLoad(&state[STATE_COUNT]));
    if id.x >= alive {
        return;
    }
    let slot = lists[surfels.life.z + id.x];
    var m = surfel_meta[slot];
    var p = place[slot];
    var n = oct_unpack(m.x);
    let held = anchored(slot, p, n, &n);
    p = vec4<f32>(held.xyz, p.w);
    m.x = oct_pack(n);
    let odds = recycle_odds(p, m, alive);
    if held.w == 0.0 || beyond_reach(p.xyz) || hash01(slot * 7919u + surfels.life.x * 104729u) < odds {
        surfel_meta[slot] = vec4<u32>(0u);
        surfel_albedo[slot] = 0u;
        anchor[slot * 2u] = vec4<u32>(0u, 0u, 0u, SURFEL_NO_KEY);
        anchor[slot * 2u + 1u] = vec4<u32>(0u);
        let top = atomicAdd(&state[STATE_DEAD], 1);
        if top >= 0 && u32(top) < capacity() {
            lists[dead_base() + u32(top)] = slot;
        }
        atomicAdd(&state[STATE_RETIRED], 1);
        return;
    }
    p.w = surfel_radius(p.xyz);
    place[slot] = p;
    surfel_meta[slot].x = m.x;
    let at = u32(atomicAdd(&state[STATE_NEXT], 1));
    lists[surfels.life.w + at] = slot;
    let f = froxels_of(p);
    for (var z = f.lo.z; z <= f.hi.z; z = z + 1) {
        for (var y = f.lo.y; y <= f.hi.y; y = y + 1) {
            for (var x = f.lo.x; x <= f.hi.x; x = x + 1) {
                atomicAdd(&grid[froxel_index(vec3<i32>(x, y, z))], 1u);
            }
        }
    }
}

// Counts to first items; the count goes back to zero to serve as the binning's cursor.
@compute @workgroup_size(SURFEL_GROUP)
fn gi_offsets(@builtin(global_invocation_id) id: vec3<u32>) {
    let k = id.x;
    if k >= cell_total() {
        return;
    }
    let count = atomicLoad(&grid[k]);
    if count == 0u {
        return;
    }
    let first = atomicAdd(&state[STATE_CELLS], i32(count));
    atomicStore(&grid[cell_total() + k], u32(first));
    atomicStore(&grid[k], 0u);
}

// Each survivor written into the cells it was counted in.
@compute @workgroup_size(SURFEL_GROUP)
fn gi_bin(@builtin(global_invocation_id) id: vec3<u32>) {
    if id.x >= u32(atomicLoad(&state[STATE_NEXT])) {
        return;
    }
    let slot = lists[surfels.life.w + id.x];
    let p = place[slot];
    // The same froxels `gi_update` counted it in: the camera and the radius are this frame's.
    let f = froxels_of(p);
    for (var z = f.lo.z; z <= f.hi.z; z = z + 1) {
        for (var y = f.lo.y; y <= f.hi.y; y = y + 1) {
            for (var x = f.lo.x; x <= f.hi.x; x = x + 1) {
                let k = froxel_index(vec3<i32>(x, y, z));
                let at = cell_first(k) + atomicAdd(&grid[k], 1u);
                if at < surfels.life.y {
                    items[at] = slot;
                } else {
                    atomicAdd(&state[STATE_DROPPED], 1);
                }
            }
        }
    }
}

// The normal of the depth at `pixel`, from whichever neighbour on each axis is nearer: the far one
// across a silhouette would tilt it.
fn depth_normal(pixel: vec2<u32>, world: vec3<f32>) -> vec3<f32> {
    let top = surfels.size.xy - vec2<u32>(1u);
    let r = min(pixel + vec2<u32>(1u, 0u), top);
    let l = vec2<u32>(max(pixel.x, 1u) - 1u, pixel.y);
    let d = min(pixel + vec2<u32>(0u, 1u), top);
    let u = vec2<u32>(pixel.x, max(pixel.y, 1u) - 1u);
    let dr = world_at(r, textureLoad(depth_tex, vec2<i32>(r), 0)) - world;
    let dl = world - world_at(l, textureLoad(depth_tex, vec2<i32>(l), 0));
    let dd = world_at(d, textureLoad(depth_tex, vec2<i32>(d), 0)) - world;
    let du = world - world_at(u, textureLoad(depth_tex, vec2<i32>(u), 0));
    let dx = select(dl, dr, dot(dr, dr) < dot(dl, dl));
    let dy = select(du, dd, dot(dd, dd) < dot(du, du));
    let toward = surfels.eye.xyz - world;
    var n = cross(dx, dy);
    if !(dot(n, n) > 1e-20) {
        return normalize(toward);
    }
    n = normalize(n);
    return select(-n, n, dot(n, toward) >= 0.0);
}

// The ground's layers (#1951, #2067), laid on a generation's meshes once they are written. Every
// vertex takes them where it stands. A face of a distant mesh also gets a tile, 4 × 4 texels of
// layers and normal: a kilometre away a mesh has a vertex every 16 m, and the ground changes
// every 5.
// Appended to generate.wgsl, whose `jobs` are here the meshes' blocks, their `slot` the generator
// that paints them.

// Mirrors `Near` in nets.wgsl.
struct Near {
    cell: array<i32, 3>,
    sides: array<u32, 26>,
}

// Mirrors `WriteJob` in common.wgsl and mesh.rs.
struct WriteJob {
    slot: u32,
    voxel: f32,
    first_meshlet: u32,
    vertices: u32,
    meshlets: u32,
    meshlet_vertices: u32,
    bytes: u32,
    near: Near,
    cuts: array<u32, 16>,
    part: u32,
    detail: u32,
    pages: array<u32, 64>,
}

// Its layers as `strongest` packs them.
struct Texel {
    layers: u32,
    normal: u32,
}

@group(0) @binding(7) var<storage, read> meshes: array<WriteJob>;
// `JobMeta`: the third word is the mesh's tiled faces plus one, 0 when it was not written.
@group(0) @binding(8) var<storage, read> metas: array<vec4<u32>>;
@group(0) @binding(9) var<storage, read_write> pool_vertices: array<f32>;
@group(0) @binding(10) var<storage, read_write> pool_tiles: array<u32>;
// The tiles' work, cut by `queue_tiles` in alloc.wgsl.
@group(0) @binding(11) var<storage, read> units: array<u32>;

const NONE: u32 = 0xffffffffu;
// Threads of a workgroup, and vertices or tiles of a page.
const PAGE: u32 = 64u;
// Points of the ground a thread looks at in a unit of tiles.
const POINTS: u32 = 16u;
// Mirror `VERTEX_FLOATS` and `TILE_WORDS` in write.wgsl.
const VERTEX_FLOATS: u32 = 8u;
const TILE_WORDS: u32 = 16u;
// Cosine and sine of how far a tile's normal may lean from its face's: 60°, as Godot Voxel's.
const LEAN: vec2<f32> = vec2<f32>(0.5, 0.8660254);

var<workgroup> texels: array<Texel, 1024>;

fn unit_or(v: vec3<f32>, other: vec3<f32>) -> vec3<f32> {
    let size = length(v);
    if (!(size > 1e-6)) {
        return other;
    }
    return v / size;
}

// The ground nearest a point along `n`: `step` metres of it, there, and which way it faces.
struct Ground {
    delta: vec3<f32>,
    step: f32,
    normal: vec3<f32>,
}

// Looks at the field from the corners of a tetrahedron around `start` (Quilez): their differences
// are its gradient, over the finest voxel at every level, and their mean how far the ground is.
fn ground_at(j: u32, v: vec3<u32>, start: vec3<f32>, n: vec3<f32>) -> Ground {
    let h = jobs[j].fine;
    let reach = jobs[j].voxel;
    var far = 0.0;
    var rise = vec3<f32>(0.0);
    for (var i = 0u; i < 4u; i++) {
        let corner = vec3<u32>((i + 3u) >> 1u, i >> 1u, i) & vec3<u32>(1u);
        let e = 0.5773503 * (2.0 * vec3<f32>(corner) - 1.0);
        let d = stamped(j, v, start + e * h);
        far += 0.25 * d;
        rise += e * d;
    }
    // A field measured straight down overstates the way to a slope; one that faces away from `n`
    // says nothing of it.
    let rate = max(dot(rise, n) * 0.75 / h, 0.5);
    var out: Ground;
    out.step = clamp(-far / rate, -reach, reach);
    out.delta = start + n * out.step;
    out.normal = unit_or(rise, n);
    return out;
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

// The ground's layers at `delta`. The slope is the finest voxel's at every level: a level's own would
// smooth with its voxel, and the ground would change rock for grass as the camera moves.
fn layers_at(j: u32, v: vec3<u32>, delta: vec3<f32>, normal: vec3<f32>) -> array<f32, LAYERS> {
    var input = input_near(j, v, delta);
    input.slope = 1.0 - dot(normal, input.direction);
    return stamp_paint(j, v, delta, planet_material(input));
}

// The sample nearest `p`, metres from the block's corner, which is sample 1.
fn sample_near(j: u32, p: vec3<f32>) -> vec3<u32> {
    let last = f32(TILE_DIM - 1u);
    return vec3<u32>(clamp(round(p / jobs[j].voxel) + 1.0, vec3<f32>(0.0), vec3<f32>(last)));
}

fn past_sample(j: u32, p: vec3<f32>, v: vec3<u32>) -> vec3<f32> {
    return p - (vec3<f32>(v) - 1.0) * jobs[j].voxel;
}

// The four heaviest layers: their ids, heaviest first, 5 bits each, then `fifteenths` of their
// weights. None weighs: layer 0.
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
    return ids.x | (ids.y << 5u) | (ids.z << 10u) | (ids.w << 15u) | (fifteenths(top) << 20u);
}

// Four weights as shares in 15ths, 4 bits each for the first three; the fourth is what they leave.
// Rounded as running sums, so they add to 15 and a layer without weight gets none.
fn fifteenths(weights: vec4<f32>) -> u32 {
    let sum = weights.x + weights.y + weights.z + weights.w;
    if (!(sum > 0.0)) {
        return 15u;
    }
    let upto = vec3<f32>(weights.x, weights.x + weights.y, weights.x + weights.y + weights.z);
    let edge = min(vec3<u32>(round(upto / sum * 15.0)), vec3<u32>(15u));
    return edge.x | ((edge.y - edge.x) << 4u) | ((edge.z - edge.y) << 8u);
}

// The weights `fifteenths` packed at bit 20 of `packed`.
fn weights_of(packed: u32) -> vec4<f32> {
    let share = vec3<f32>(vec3<u32>(packed >> 20u, packed >> 24u, packed >> 28u) & vec3<u32>(15u));
    return vec4<f32>(share, max(15.0 - share.x - share.y - share.z, 0.0));
}

fn pool_vec3(at: u32) -> vec3<f32> {
    return vec3<f32>(pool_vertices[at], pool_vertices[at + 1u], pool_vertices[at + 2u]);
}

fn paint_vertex(j: u32, vertex: u32) {
    let o = vertex * VERTEX_FLOATS;
    let p = pool_vec3(o);
    let n = pool_vec3(o + 3u);
    let v = sample_near(j, p);
    let ground = ground_at(j, v, past_sample(j, p, v), n);
    let packed = strongest(layers_at(j, v, ground.delta, ground.normal));
    // Both halves are exact in f32, and a terrain's uv is free: its ground is projected.
    pool_vertices[o + 6u] = f32(packed & 0xfffffu);
    pool_vertices[o + 7u] = f32(packed >> 20u);
}

// How much each corner of a face weighs at texel `t`, over the face's own two triangles. The outer
// texels sit on its edges, so two faces agree where they meet.
fn texel_weights(t: u32) -> vec4<f32> {
    let at = vec2<f32>(f32(t % 4u), f32(t / 4u)) / 3.0;
    if (at.x >= at.y) {
        return vec4<f32>(1.0 - at.x, at.x - at.y, at.y, 0.0);
    }
    return vec4<f32>(1.0 - at.y, 0.0, at.x, at.y - at.x);
}

// Two directions square to `n` (Duff et al. 2017).
fn tangents(n: vec3<f32>) -> mat2x3<f32> {
    let s = select(-1.0, 1.0, n.z >= 0.0);
    let a = -1.0 / (s + n.z);
    let b = n.x * n.y * a;
    return mat2x3<f32>(
        vec3<f32>(1.0 + s * n.x * n.x * a, s * b, -s * n.x),
        vec3<f32>(b, s + n.y * n.y * a, -n.y),
    );
}

// `normal` leaning no further from `n` than `LEAN`.
fn leaning(normal: vec3<f32>, n: vec3<f32>) -> vec3<f32> {
    let along = dot(normal, n);
    if (along >= LEAN.x) {
        return normal;
    }
    let side = normal - n * along;
    if (!(length(side) > 1e-4)) {
        return n;
    }
    return n * LEAN.x + normalize(side) * LEAN.y;
}

// Octahedral, 8 bits an axis, an axis' own direction exact; terrain_tiles.wgsl unpacks it.
fn pack_normal(n: vec3<f32>) -> u32 {
    let p = n.xy / (abs(n.x) + abs(n.y) + abs(n.z));
    let folded = (1.0 - abs(p.yx)) * select(vec2<f32>(-1.0), vec2<f32>(1.0), p >= vec2<f32>(0.0));
    let u = vec2<u32>(round(select(folded, p, n.z >= 0.0) * 127.0) + 127.0);
    return u.x | (u.y << 8u);
}

// Where point `s` of a texel looks, in texels from its middle: a rotated grid of four, so their
// heights also tell its slope.
fn spot_of(s: u32, points: u32) -> vec2<f32> {
    if (points == 1u) {
        return vec2<f32>(0.0);
    }
    let turned = array<vec2<f32>, 4>(
        vec2<f32>(-0.375, -0.125),
        vec2<f32>(0.375, 0.125),
        vec2<f32>(0.125, -0.375),
        vec2<f32>(-0.125, 0.375),
    );
    return turned[s & 3u];
}

// Texel `t` of face tile `tile`, whose first words name its corners' vertices. What is finer than
// a texel shows as the mean of `points` of it.
fn texel_at(j: u32, tile: u32, t: u32, points: u32) -> Texel {
    let weights = texel_weights(t);
    var at = vec3<f32>(0.0);
    var lean = vec3<f32>(0.0);
    for (var k = 0u; k < 4u; k++) {
        let o = pool_tiles[tile * TILE_WORDS + k] * VERTEX_FLOATS;
        at += pool_vec3(o) * weights[k];
        lean += pool_vec3(o + 3u) * weights[k];
    }
    let n = unit_or(lean, vec3<f32>(0.0, 1.0, 0.0));
    let plane = tangents(n);
    let v = sample_near(j, at);
    let start = past_sample(j, at, v);
    let width = jobs[j].voxel / 3.0;
    var layers = array<f32, LAYERS>();
    var normal = vec3<f32>(0.0);
    var slope = vec2<f32>(0.0);
    for (var s = 0u; s < points; s++) {
        let spot = spot_of(s, points);
        let ground = ground_at(j, v, start + plane * (spot * width), n);
        let found = layers_at(j, v, ground.delta, ground.normal);
        for (var l = 0u; l < LAYERS; l++) {
            layers[l] += found[l];
        }
        normal += ground.normal;
        slope += spot * ground.step;
    }
    if (points == 4u) {
        // The plane through the four: its own bumps would shade a wide texel at random. 0.3125 is
        // the sum of the spots' squares along either axis.
        normal = n - plane * (slope / (0.3125 * width));
    }
    return Texel(strongest(layers), pack_normal(leaning(unit_or(normal, n), n)));
}

// The texel's shares among the four layers its tile keeps.
fn shares_among(packed: u32, ids: u32) -> u32 {
    let own = weights_of(packed);
    var kept = vec4<f32>(0.0);
    for (var k = 0u; k < 4u; k++) {
        let id = (packed >> (5u * k)) & 31u;
        for (var m = 0u; m < 4u; m++) {
            if (((ids >> (5u * m)) & 31u) == id) {
                kept[m] += own[k];
                break;
            }
        }
    }
    return fifteenths(kept);
}

// Writes `tile` from its 16 texels, `texels[first]` on: each its normal (16 bits), its shares of the
// tile's four layers (12) and, in the first five, 4 bits of those layers' ids.
fn seal_tile(tile: u32, first: u32) {
    var totals = array<f32, LAYERS>();
    for (var t = 0u; t < TILE_WORDS; t++) {
        let packed = texels[first + t].layers;
        let own = weights_of(packed);
        for (var k = 0u; k < 4u; k++) {
            totals[(packed >> (5u * k)) & 31u] += own[k];
        }
    }
    let ids = strongest(totals) & 0xfffffu;
    for (var t = 0u; t < TILE_WORDS; t++) {
        let texel = texels[first + t];
        let some = select(0u, (ids >> (4u * min(t, 4u))) & 15u, t < 5u);
        pool_tiles[tile * TILE_WORDS + t] =
            texel.normal | (shares_among(texel.layers, ids) << 16u) | (some << 28u);
    }
}

// A workgroup a mesh: every vertex.
@compute @workgroup_size(64)
fn paint_main(
    @builtin(workgroup_id) wid: vec3<u32>,
    @builtin(num_workgroups) groups: vec3<u32>,
    @builtin(local_invocation_index) lid: u32,
) {
    let at = wid.x + wid.y * groups.x;
    let j = slice.first + at;
    if (at >= slice.count || metas[j].z == 0u || jobs[j].slot != slice.generator) {
        return;
    }
    for (var i = lid; i < meshes[j].vertices; i += PAGE) {
        paint_vertex(j, meshes[j].pages[i / PAGE] * PAGE + lid);
    }
}

// A workgroup a unit: part of a page of faces, the fewer the more points their texels take, so
// every unit costs the same.
@compute @workgroup_size(64)
fn tile_main(
    @builtin(workgroup_id) wid: vec3<u32>,
    @builtin(num_workgroups) groups: vec3<u32>,
    @builtin(local_invocation_index) lid: u32,
) {
    let at = wid.x + wid.y * groups.x;
    if (at >= slice.count) {
        return;
    }
    let unit = units[slice.first + at];
    let j = unit & 0xffffu;
    if (unit == NONE || jobs[j].slot != slice.generator) {
        return;
    }
    let page = (unit >> 16u) & 63u;
    let points = 1u << ((unit >> 22u) & 7u);
    let faces = PAGE / points;
    let first = page * PAGE + (unit >> 25u) * faces;
    let tile = meshes[j].pages[page] * PAGE + first % PAGE;
    // The mesh's last faces may leave the unit short.
    let tiled = max(metas[j].z, 1u) - 1u;
    let live = min(max(tiled, first) - first, faces);
    let each = POINTS / points;
    for (var i = lid * each; i < min((lid + 1u) * each, live * TILE_WORDS); i++) {
        texels[i] = texel_at(j, tile + i / TILE_WORDS, i % TILE_WORDS, points);
    }
    // The corners' names, read above, give way to the texels here.
    storageBarrier();
    workgroupBarrier();
    if (lid < live) {
        seal_tile(tile + lid, lid * TILE_WORDS);
    }
}

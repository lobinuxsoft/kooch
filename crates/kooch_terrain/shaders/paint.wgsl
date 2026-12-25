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

// Four layers' ids, heaviest first, 5 bits each, and their weights.
struct Heaviest {
    ids: u32,
    weights: vec4<f32>,
}

// A texel until its tile is sealed, in the 8 KB that let most units run at once: `pack_normal`'s 16
// bits, 8 of each of the first three weights and 20 of ids.
struct Texel {
    normal: u32,
    ids: u32,
}

// What a face's 16 texels say together, among the four layers its tile keeps.
struct Face {
    ids: u32,
    // How much of its texels' differences is the ground's.
    keep: f32,
    // The variance of a texel's layers that comes of its four points being few.
    doubt: f32,
    // The variance of its texels around `mean`: that one and the ground's own.
    spread: f32,
    mean: vec4<f32>,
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
// Variances two faces' means stand apart before chance is ruled out: three deviations.
const APART: f32 = 9.0;

var<workgroup> texels: array<Texel, 1024>;
// Faces of a unit whose texels take four points each.
const CROWD: u32 = 16u;
var<workgroup> faces: array<Face, CROWD>;
// The sum of each one's texels' variances, in 4096ths.
var<workgroup> doubts: array<atomic<u32>, CROWD>;

fn unit_or(v: vec3<f32>, other: vec3<f32>) -> vec3<f32> {
    let size = length(v);
    if (!(size > 1e-6)) {
        return other;
    }
    return v / size;
}

// Looks a point takes on its way to the ground, before the four that measure it: a face sinks
// voxel² / 8 radii under a round planet, too far for one step.
fn looks_of(j: u32) -> u32 {
    let sunk = jobs[j].voxel * jobs[j].voxel / (8.0 * jobs[j].radius * jobs[j].fine);
    return select(u32(sunk > 0.2) + u32(sunk > 2.0), 0u, jobs[j].plane == 1u);
}

// The ground nearest a point along `n`: `step` metres of it, there, and which way it faces.
struct Ground {
    delta: vec3<f32>,
    step: f32,
    normal: vec3<f32>,
}

// How far along `n` the ground is from `start`, by the secant through the last two looks. One step of
// tens of metres does not find it: the field's noise is another there.
fn walk(j: u32, v: vec3<u32>, start: vec3<f32>, n: vec3<f32>, looks: u32) -> f32 {
    let reach = jobs[j].voxel;
    var at = 0.0;
    var rate = 1.0;
    var last = 0.0;
    var gone = 0.0;
    for (var i = 0u; i < looks; i++) {
        let d = stamped(j, v, start + n * at);
        if (abs(gone) > 1e-3) {
            rate = clamp((d - last) / gone, 0.5, 2.0);
        }
        let to = clamp(at - d / rate, -reach, reach);
        gone = to - at;
        last = d;
        at = to;
    }
    return at;
}

// Walks to the ground, then looks at the field from the corners of a tetrahedron (Quilez): their
// differences are its gradient, over the finest voxel at every level, and their mean how far the
// ground still is.
fn ground_at(j: u32, v: vec3<u32>, start: vec3<f32>, n: vec3<f32>) -> Ground {
    let h = jobs[j].fine;
    let reach = jobs[j].voxel;
    let walked = walk(j, v, start, n, looks_of(j));
    let near = start + n * walked;
    var far = 0.0;
    var rise = vec3<f32>(0.0);
    for (var i = 0u; i < 4u; i++) {
        let corner = vec3<u32>((i + 3u) >> 1u, i >> 1u, i) & vec3<u32>(1u);
        let e = 0.5773503 * (2.0 * vec3<f32>(corner) - 1.0);
        let d = stamped(j, v, near + e * h);
        far += 0.25 * d;
        rise += e * d;
    }
    // A field measured straight down overstates the way to a slope; one that faces away from `n`
    // says nothing of it.
    let rate = max(dot(rise, n) * 0.75 / h, 0.5);
    var out: Ground;
    out.step = clamp(walked - far / rate, -reach, reach);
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

// None weighs: layer 0.
fn heaviest(weights: array<f32, LAYERS>) -> Heaviest {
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
    return Heaviest(ids.x | (ids.y << 5u) | (ids.z << 10u) | (ids.w << 15u), whole(top));
}

// Weights that sum to one; the first alone when none weighs.
fn whole(weights: vec4<f32>) -> vec4<f32> {
    let sum = dot(weights, vec4<f32>(1.0));
    if (!(sum > 0.0)) {
        return vec4<f32>(1.0, 0.0, 0.0, 0.0);
    }
    return weights / sum;
}

// Weights that sum to one as shares in 15ths, 4 bits each for the first three; the fourth is what
// they leave. Cut as running sums `at` 0..1 into a 15th, so they add to 15.
fn fifteenths(w: vec4<f32>, at: f32) -> u32 {
    let upto = vec3<f32>(w.x, w.x + w.y, w.x + w.y + w.z);
    let edge = min(vec3<u32>(floor(upto * 15.0 + at)), vec3<u32>(15u));
    return edge.x | ((edge.y - edge.x) << 4u) | ((edge.z - edge.y) << 8u);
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
    let found = heaviest(layers_at(j, v, ground.delta, ground.normal));
    // Both are exact in f32, and a terrain's uv is free: its ground is projected.
    pool_vertices[o + 6u] = f32(found.ids);
    pool_vertices[o + 7u] = f32(fifteenths(found.weights, 0.5));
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
fn texel_at(j: u32, tile: u32, f: u32, t: u32, points: u32) -> Texel {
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
    // The first two points less the other two, which sit across: no slope of the ground's own moves it.
    var cross = array<f32, LAYERS>();
    var normal = vec3<f32>(0.0);
    var slope = vec2<f32>(0.0);
    for (var s = 0u; s < points; s++) {
        let spot = spot_of(s, points);
        let ground = ground_at(j, v, start + plane * (spot * width), n);
        let found = layers_at(j, v, ground.delta, ground.normal);
        for (var l = 0u; l < LAYERS; l++) {
            layers[l] += found[l];
            cross[l] += select(-found[l], found[l], s < 2u);
        }
        normal += ground.normal;
        slope += spot * ground.step;
    }
    if (points == 4u) {
        // The plane through the four: its own bumps would shade a wide texel at random. 0.3125 is
        // the sum of the spots' squares along either axis.
        normal = n - plane * (slope / (0.3125 * width));
    }
    var sum = 0.0;
    var odd = 0.0;
    for (var l = 0u; l < LAYERS; l++) {
        sum += layers[l];
        odd += cross[l] * cross[l];
    }
    // The variance of the mean of four.
    let doubt = select(0.0, odd / max(sum * sum, 1e-12), points == 4u);
    if (points == 4u) {
        atomicAdd(&doubts[f], u32(round(min(doubt, 1.0) * 4096.0)));
    }
    let found = heaviest(layers);
    let shares = pack4x8unorm(found.weights);
    let facing = pack_normal(leaning(unit_or(normal, n), n));
    return Texel(facing | (shares << 16u), found.ids | (((shares >> 16u) & 0xffu) << 20u));
}

// 0..1 from what a texel holds, so two faces cut the ones they share alike. PCG2D (Jarzynski &
// Olano 2020).
fn dither(t: Texel) -> f32 {
    var h = vec2<u32>(t.normal, t.ids) * 1664525u + 1013904223u;
    h.x += h.y * 1664525u;
    h.y += h.x * 1664525u;
    h ^= h >> vec2<u32>(16u);
    h.x += h.y * 1664525u;
    return (f32(h.x >> 16u) + 0.5) / 65536.0;
}

fn weights_of(t: Texel) -> vec4<f32> {
    let three = vec3<f32>(vec3<u32>(t.normal >> 16u, t.normal >> 24u, t.ids >> 20u) & vec3<u32>(255u)) / 255.0;
    return vec4<f32>(three, max(1.0 - three.x - three.y - three.z, 0.0));
}

// Weights `own` of the layers `from`, as weights of the layers `ids`, not made whole.
fn among(own: vec4<f32>, own_ids: u32, ids: u32) -> vec4<f32> {
    if ((own_ids & 0xfffffu) == ids) {
        return own;
    }
    var kept = vec4<f32>(0.0);
    for (var k = 0u; k < 4u; k++) {
        let id = (own_ids >> (5u * k)) & 31u;
        for (var m = 0u; m < 4u; m++) {
            if (((ids >> (5u * m)) & 31u) == id) {
                kept[m] += own[k];
                break;
            }
        }
    }
    return kept;
}

fn texel_weights_among(i: u32, ids: u32) -> vec4<f32> {
    return whole(among(weights_of(texels[i]), texels[i].ids, ids));
}

// The four layers a tile keeps: the heaviest of its 16 texels, from `first`.
fn tile_ids(first: u32) -> u32 {
    var totals = array<f32, LAYERS>();
    for (var t = 0u; t < TILE_WORDS; t++) {
        let own = weights_of(texels[first + t]);
        for (var k = 0u; k < 4u; k++) {
            totals[(texels[first + t].ids >> (5u * k)) & 31u] += own[k];
        }
    }
    return heaviest(totals).ids;
}

fn face_of(f: u32) -> Face {
    var out: Face;
    out.ids = tile_ids(f * TILE_WORDS);
    out.doubt = f32(atomicLoad(&doubts[f])) / (4096.0 * 16.0);
    var squares = 0.0;
    for (var t = 0u; t < TILE_WORDS; t++) {
        let own = texel_weights_among(f * TILE_WORDS + t, out.ids);
        out.mean += own / 16.0;
        squares += dot(own, own);
    }
    out.spread = max(squares - 16.0 * dot(out.mean, out.mean), 0.0) / 15.0;
    return out;
}

// Face `f` and those of the unit's `live` that only chance tells from it, taken together. Four points
// of a texel wider than the ground's pattern are a throw of dice; a stamp's edge is not.
fn settled(f: u32, live: u32) -> Face {
    let face = faces[f];
    var out = face;
    var squares = dot(face.mean, face.mean);
    var alike = 1.0;
    for (var i = 0u; i < live; i++) {
        let mean = whole(among(faces[i].mean, faces[i].ids, face.ids));
        let apart = mean - face.mean;
        if (i == f || dot(apart, apart) > APART * (face.doubt + faces[i].doubt) / 16.0) {
            continue;
        }
        out.mean += mean;
        out.doubt += faces[i].doubt;
        out.spread += faces[i].spread;
        squares += dot(mean, mean);
        alike += 1.0;
    }
    let mean = out.mean / alike;
    let between = max(squares - alike * dot(mean, mean), 0.0) / max(alike - 1.0, 1.0);
    // Means that differ by more than chance gives them are a slope of the ground's, which the texels
    // of each go on with.
    let slope = 1.0 - saturate(out.doubt / (16.0 * alike) / max(between, 1e-9));
    out.mean = mix(mean, face.mean, slope);
    out.keep = max(sqrt(1.0 - saturate(out.doubt / max(out.spread, 1e-9))), slope);
    return out;
}

// Writes `tile` from the 16 texels from `first`: each its normal (16 bits), its shares of the four
// layers `ids` (12) and, in the first five, 4 bits of those. Its weights are `keep` of its own, the
// rest `mean`.
fn seal_tile(tile: u32, first: u32, ids: u32, keep: f32, mean: vec4<f32>) {
    for (var t = 0u; t < TILE_WORDS; t++) {
        let own = mix(mean, texel_weights_among(first + t, ids), keep);
        let shares = fifteenths(whole(own), dither(texels[first + t]));
        let some = select(0u, (ids >> (4u * min(t, 4u))) & 15u, t < 5u);
        pool_tiles[tile * TILE_WORDS + t] = (texels[first + t].normal & 0xffffu) | (shares << 16u) | (some << 28u);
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
    let part = PAGE / points;
    let first = page * PAGE + (unit >> 25u) * part;
    let tile = meshes[j].pages[page] * PAGE + first % PAGE;
    // The mesh's last faces may leave the unit short.
    let tiled = max(metas[j].z, 1u) - 1u;
    let live = min(max(tiled, first) - first, part);
    let each = POINTS / points;
    for (var i = lid * each; i < min((lid + 1u) * each, live * TILE_WORDS); i++) {
        texels[i] = texel_at(j, tile + i / TILE_WORDS, i / TILE_WORDS, i % TILE_WORDS, points);
    }
    // The corners' names, read above, give way to the texels below.
    storageBarrier();
    workgroupBarrier();
    if (points < 4u) {
        if (lid < live) {
            seal_tile(tile + lid, lid * TILE_WORDS, tile_ids(lid * TILE_WORDS), 1.0, vec4<f32>(0.0));
        }
        return;
    }
    if (lid < live) {
        faces[lid] = face_of(lid);
    }
    workgroupBarrier();
    if (lid < live) {
        let face = settled(lid, live);
        // What its texels differ by beyond chance is the ground's, and worth showing. Mixing them
        // with a mean, not moving theirs, leaves two faces the same edge.
        seal_tile(tile + lid, lid * TILE_WORDS, face.ids, face.keep, face.mean);
    }
}

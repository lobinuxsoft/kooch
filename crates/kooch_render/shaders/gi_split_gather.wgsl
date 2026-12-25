// The light of every pixel (#2202), after three.js PR 35349: a grid of points reads the maps of the
// probes around it, and each pixel takes that of the points on its own surface.

// What the shading reads, by pixel.
@group(1) @binding(2) var light_out: texture_storage_2d<rgba16float, write>;

// Words of a point, after every tile's hit.
const POINT_WORDS: u32 = 2u;
// Pixels each way of a workgroup, and points it may need at the finest grid that has any: its 4 and
// one around.
const GATHER_SIDE: u32 = 8u;
const POINTS_SIDE: u32 = 6u;
const POINTS: u32 = 36u;
// How far off a pixel's plane a point may lie, as a share of its distance to the eye.
const POINT_GAP: f32 = 0.02;
// Where the GI starts giving way to the sky's ambient, as a share of the last level's reach.
const GI_FADE: f32 = 0.5;

// The light of four probes with those shares, no branch on a missing one so that their reads go out
// together.
fn four_light(slots: vec4<u32>, share: vec4<f32>, place: vec2<f32>) -> vec4<f32> {
    var sum = vec4<f32>(0.0);
    for (var i = 0u; i < 4u; i = i + 1u) {
        let held = slots[i] != SPLIT_NONE;
        let slot = select(0u, slots[i], held);
        sum = sum + map_light(slot, place) * select(0.0, share[i] * quality[slot], held);
    }
    return sum;
}

// The light on a spot from the finest probes around it, in each of its levels. w is how much of the
// levels had any.
fn gather_light(spot: Spot) -> vec4<f32> {
    if spot.lod.level < 0 {
        return vec4<f32>(0.0);
    }
    let place = map_place(spot.normal);
    var total = vec4<f32>(0.0);
    for (var l = 0; l < 2; l = l + 1) {
        let share = select(1.0 - spot.lod.coarse, spot.lod.coarse, l == 1);
        if !(share > 0.0) {
            continue;
        }
        let level = spot.lod.level + l;
        let spacing = cell_spacing(level, 0u);
        let grid = (spot.local + spot.normal * (spacing * SPLIT_LIFT)) / spacing - vec3<f32>(0.5);
        let low = vec3<i32>(floor(grid));
        let f = grid - vec3<f32>(low);
        let face = vec4<f32>(1.0 - f.x, f.x, 1.0 - f.x, f.x)
            * vec4<f32>(1.0 - f.y, 1.0 - f.y, f.y, f.y);
        let near = find_four(0u, four_keys(low, level, spot.body));
        let far = find_four(0u, four_keys(low + vec3<i32>(0, 0, 1), level, spot.body));
        let sum = four_light(near, face * (1.0 - f.z), place) + four_light(far, face * f.z, place);
        if sum.w > 0.0 {
            total = total + vec4<f32>(sum.rgb / sum.w, 1.0) * share;
        }
    }
    return vec4<f32>(total.rgb / max(total.w, 1e-5), total.w);
}

fn point_words(cell: vec2<u32>) -> u32 {
    return split.tiles.x * split.tiles.y * (SPLIT_RECORD + HIT_WORDS)
        + (cell.y * split.mode.w + cell.x) * POINT_WORDS;
}

fn point_pixel(cell: vec2<u32>) -> vec2<u32> {
    return min(cell * split.mode.y + vec2<u32>(split.mode.y / 2u), split.size.xy - vec2<u32>(1u));
}

fn point_grid() -> vec2<u32> {
    return (split.size.xy + vec2<u32>(split.mode.y - 1u)) / split.mode.y;
}

// The point before a pixel's centre, on the grid.
fn point_before(centre: vec2<f32>) -> vec2<i32> {
    return vec2<i32>(floor(centre / f32(split.mode.y) - vec2<f32>(0.5)));
}

// The light of one pixel in `mode.y` each way.
@compute @workgroup_size(8, 8)
fn split_points(@builtin(global_invocation_id) id: vec3<u32>) {
    if any(id.xy >= point_grid()) {
        return;
    }
    let pixel = point_pixel(id.xy);
    let depth = textureLoad(depth_tex, vec2<i32>(pixel), 0);
    var light = vec4<f32>(0.0);
    if depth > 0.0 {
        light = gather_light(spot_at(world_at(pixel, depth), surface_normal(pixel)));
    }
    let at = point_words(id.xy);
    records[at] = pack2x16float(light.rg);
    records[at + 1u] = pack2x16float(vec2<f32>(light.b, select(0.0, 1.0, light.w > 0.0)));
}

struct Point {
    light: vec3<f32>,
    lit: f32,
    normal: vec3<f32>,
    place: vec3<f32>,
}

var<workgroup> points: array<Point, POINTS>;

fn point_at(cell: vec2<u32>) -> Point {
    let at = point_words(cell);
    let rest = unpack2x16float(records[at + 1u]);
    let pixel = point_pixel(cell);
    // From the eye, as the pixels are.
    let place = world_at(pixel, textureLoad(depth_tex, vec2<i32>(pixel), 0)) - split.eye.xyz;
    return Point(
        vec3<f32>(unpack2x16float(records[at]), rest.x),
        rest.y,
        surface_normal(pixel),
        place,
    );
}

// The four points' light with no regard to their surfaces: nearer the truth than none.
fn plain_mean(nearest: u32, share: vec4<f32>) -> vec4<f32> {
    var sum = vec4<f32>(0.0);
    for (var i = 0u; i < 4u; i = i + 1u) {
        let held = points[nearest + (i & 1u) + (i >> 1u) * POINTS_SIDE];
        sum = sum + vec4<f32>(held.light, 1.0) * (held.lit * share[i]);
    }
    return sum;
}

// Every pixel's light, from the four points around it that lie on its own surface; one unlike them
// all, on an edge or something thin, gathers its own.
@compute @workgroup_size(8, 8)
fn split_resolve(
    @builtin(workgroup_id) group: vec3<u32>,
    @builtin(global_invocation_id) id: vec3<u32>,
    @builtin(local_invocation_index) lane: u32,
) {
    let first = point_before(vec2<f32>(group.xy * GATHER_SIDE) + vec2<f32>(0.5));
    if split.mode.y > 1u && lane < POINTS {
        let cell = first + vec2<i32>(vec2<u32>(lane % POINTS_SIDE, lane / POINTS_SIDE));
        let last = vec2<i32>(point_grid()) - vec2<i32>(1);
        points[lane] = point_at(vec2<u32>(clamp(cell, vec2<i32>(0), last)));
    }
    workgroupBarrier();
    let pixel = id.xy;
    if any(pixel >= split.size.xy) {
        return;
    }
    let depth = textureLoad(depth_tex, vec2<i32>(pixel), 0);
    if depth <= 0.0 {
        textureStore(light_out, vec2<i32>(pixel), vec4<f32>(0.0));
        return;
    }
    let place = world_at(pixel, depth) - split.eye.xyz;
    let normal = surface_normal(pixel);
    var sum = vec4<f32>(0.0);
    var nearest = 0u;
    var share = vec4<f32>(0.0);
    if split.mode.y > 1u {
        let centre = vec2<f32>(pixel) + vec2<f32>(0.5);
        let low = point_before(centre);
        let f = centre / f32(split.mode.y) - vec2<f32>(0.5) - vec2<f32>(low);
        share = vec4<f32>(1.0 - f.x, f.x, 1.0 - f.x, f.x)
            * vec4<f32>(1.0 - f.y, 1.0 - f.y, f.y, f.y);
        let at = vec2<u32>(low - first);
        nearest = at.y * POINTS_SIDE + at.x;
        let plane = dot(normal, place);
        let sharp = -1.0 / max(length(place) * POINT_GAP, 1e-4);
        for (var i = 0u; i < 4u; i = i + 1u) {
            let held = points[nearest + (i & 1u) + (i >> 1u) * POINTS_SIDE];
            let faces = max(dot(normal, held.normal), 0.0);
            let square = faces * faces;
            let off = exp(abs(dot(normal, held.place) - plane) * sharp);
            let w = held.lit * share[i] * off * square * square;
            sum = sum + vec4<f32>(held.light, 1.0) * w;
        }
    }
    if !(sum.w > 1e-3) {
        sum = gather_light(spot_at(place + split.eye.xyz, normal));
    }
    if !(sum.w > 0.0) {
        sum = plain_mean(nearest, share);
    }
    // Gone before the last level ends, or its edge is a line across the ground (#2164).
    let end = split.tune.y * exp2(f32(SPLIT_LEVELS - 1) - split.tune.w);
    let lit = select(0.0, 1.0 - smoothstep(end * GI_FADE, end, length(place)), sum.w > 0.0);
    let light = min(sum.rgb / max(sum.w, 1e-5), vec3<f32>(65000.0));
    textureStore(light_out, vec2<i32>(pixel), vec4<f32>(light, lit));
}

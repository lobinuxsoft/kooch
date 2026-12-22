
// The far layer's clipmap (#2153), shared by its light pass and the surfels' gather. The module that
// appends this declares `far: GiFar`. Mirrors `gi/far.rs`.

const FAR_LEVELS: u32 = 4u;
const FAR_SIDE: f32 = 128.0;

struct FarLevel {
    lo: vec2<f32>,
    texel: f32,
    ready: u32,
}

struct GiFar {
    levels: array<FarLevel, 4>,
    to_planet: array<vec4<f32>, 3>,
    origin: vec4<f32>,
    up: vec4<f32>,
    east: vec4<f32>,
    north: vec4<f32>,
    count: u32,
    pad0: u32,
    pad1: u32,
    pad2: u32,
}

fn far_flat() -> bool {
    return far.east.w > 0.5;
}

fn far_planet(world: vec3<f32>) -> vec3<f32> {
    let m = mat3x3<f32>(far.to_planet[0].xyz, far.to_planet[1].xyz, far.to_planet[2].xyz);
    return far.origin.xyz + m * world;
}

// A render direction in planet space, unit length.
fn far_turn(dir: vec3<f32>) -> vec3<f32> {
    let m = mat3x3<f32>(far.to_planet[0].xyz, far.to_planet[1].xyz, far.to_planet[2].xyz);
    return normalize(m * dir);
}

// Planet-space `p` → its window coordinates in metres and its altitude; z is NaN-free but the
// caller rejects points on the far side of the anchor's hemisphere.
fn far_coords(p: vec3<f32>) -> vec3<f32> {
    if far_flat() {
        return vec3<f32>(dot(p, far.east.xyz), dot(p, far.north.xyz), dot(p, far.up.xyz));
    }
    let r = length(p);
    let dir = p / max(r, 1e-6);
    let g = dir / max(dot(dir, far.up.xyz), 1e-3) * far.up.w;
    return vec3<f32>(dot(g, far.east.xyz), dot(g, far.north.xyz), r - far.up.w);
}

fn far_point(xy: vec2<f32>, altitude: f32) -> vec3<f32> {
    let tangent = far.east.xyz * xy.x + far.north.xyz * xy.y;
    if far_flat() {
        return tangent + far.up.xyz * altitude;
    }
    return normalize(far.up.xyz * far.up.w + tangent) * (far.up.w + altitude);
}

fn far_up_at(p: vec3<f32>) -> vec3<f32> {
    return select(normalize(p), far.up.xyz, far_flat());
}

// Texels from `xy` to the nearest edge of level `k`'s window; negative outside, -1 unfilled.
fn far_edge(k: u32, xy: vec2<f32>) -> f32 {
    let l = far.levels[k];
    if l.ready == 0u {
        return -1.0;
    }
    let t = xy / l.texel - l.lo;
    let room = min(t, vec2<f32>(FAR_SIDE) - t);
    return min(room.x, room.y);
}

// Where the texel holding `xy` sits in level `k`'s wrapped texture.
fn far_texel(k: u32, xy: vec2<f32>) -> vec2<i32> {
    let t = floor(xy / far.levels[k].texel);
    return vec2<i32>(t - FAR_SIDE * floor(t / FAR_SIDE));
}

// The finest level whose window holds `xy` with `margin` texels to spare, FAR_LEVELS for none.
fn far_level_of(xy: vec2<f32>, margin: f32) -> u32 {
    for (var k = 0u; k < FAR_LEVELS; k++) {
        if far_edge(k, xy) >= margin {
            return k;
        }
    }
    return FAR_LEVELS;
}

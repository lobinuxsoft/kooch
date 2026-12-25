// The GI field's fill (#2158, from #2026's far field): one thread per cascade texel, the distance in
// metres from its centre to the nearest planet's ground, read from the committed leaf's tile.
// Appended to common.wgsl.

struct FieldFill {
    // The window's lowest corner in render space, and metres per texel.
    lo_render: vec3<f32>,
    texel: f32,
    // The window's lowest texel, wrapped into the texture.
    wrap: vec3<u32>,
    side: u32,
    // The box this dispatch fills, window-relative.
    first: vec3<u32>,
    _pad0: u32,
    size: vec3<u32>,
    _pad1: u32,
}

@group(0) @binding(0) var<uniform> fill: FieldFill;
@group(0) @binding(1) var<storage, read_write> nodes: array<Node>;
@group(0) @binding(2) var<storage, read> planets: array<Planet>;
@group(0) @binding(3) var<storage, read> levels: array<Level>;
@group(0) @binding(4) var<storage, read> held: array<Held>;
@group(0) @binding(5) var atlas: texture_3d<f32>;
@group(0) @binding(6) var atlas_sampler: sampler;
@group(0) @binding(7) var cascade: texture_storage_3d<r16float, write>;
@group(0) @binding(8) var<storage, read> boxes: array<Box>;

// R16Float's largest finite value is 65504: a texel further than this is simply far.
const FIELD_CLAMP: f32 = 60000.0;
const TILE_DIM: u32 = 18u;

// The distance from planet `p`'s shell, in planet metres: a lower bound above it, an upper one
// (negative, solid) below it, and the altitude itself inside the band the ground lives in.
fn shell(planet: Planet, at: vec3<f32>) -> f32 {
    var altitude = length(at) - planet.radius;
    var aside = 0.0;
    if ((planet.flags & P_PLANE) != 0u) {
        altitude = at.y;
        aside = max(max(abs(at.x), abs(at.z)) - planet.extent, 0.0);
    }
    if (altitude > planet.relief) {
        return length(vec2<f32>(aside, altitude - planet.relief));
    }
    if (altitude < -planet.depth) {
        return select(altitude + planet.depth, aside, aside > 0.0);
    }
    return select(altitude, aside, aside > 0.0);
}

// The distance from planet-space `at` to the nearest of planet `p`'s stamp boxes: stamps rise past
// the shell, so the shell alone is no bound where one stands.
fn stamp_gap(p: u32, at: vec3<f32>) -> f32 {
    let planet = planets[p];
    var gap = FIELD_CLAMP;
    for (var i = 0u; i < planet.box_count; i++) {
        let b = boxes[planet.boxes + i];
        gap = min(gap, length(max(max(b.lo - at, at - b.hi), vec3<f32>(0.0))));
    }
    return gap;
}

// Planet `p`'s ground from render-space `w`, in render metres.
fn planet_distance(p: u32, w: vec3<f32>) -> f32 {
    let planet = planets[p];
    let turn = mat3x3<f32>(planet.turn_x.xyz, planet.turn_y.xyz, planet.turn_z.xyz);
    let scale = length(planet.turn_x.xyz);
    if (!(scale > 0.0)) {
        return FIELD_CLAMP;
    }
    // Rotation · uniform scale: the inverse is the transpose over the scale squared.
    let rel = (transpose(turn) * w) / (scale * scale);
    let row0 = levels[p * LEVELS];
    let at = rel + row0.origin_frac + vec3<f32>(row0.origin_cell) * row0.side;
    let gap = stamp_gap(p, at);
    // A stamp also digs under the shell: no bound reaches past the nearest one, either way.
    let outside = clamp(shell(planet, at), -gap, gap);
    // Well clear of the band and of every stamp, or no tree: the bound is the answer.
    let h = held[p];
    if (min(abs(outside), gap) > row0.side * 16.0 || h.roots == NONE) {
        return outside * scale;
    }
    let blocks = (rel + row0.origin_frac) / row0.side;
    let cell0 = row0.origin_cell + vec3<i32>(floor(blocks));
    let frac0 = fract(blocks);
    let rc = coarser(cell0, h.level);
    if (any(rc < vec3<i32>(-1)) || any(rc > vec3<i32>(0))) {
        return outside * scale;
    }
    // Roots are the brood `held.roots`: eight nodes from `roots · 8`.
    var a = h.roots * 8u + octant_of(rc + vec3<i32>(1));
    for (var guard = 0u; guard < 64u; guard++) {
        let la = level_of(nodes[a].tag);
        let b = nodes[a].brood;
        if (la == 0u || b == NONE) {
            break;
        }
        a = b * 8u + octant_of(coarser(cell0, la - 1u));
    }
    let la = level_of(nodes[a].tag);
    let row = levels[p * LEVELS + la];
    let within = (vec3<f32>(cell0 - (nodes[a].cell << vec3<u32>(la))) + frac0) / f32(1u << la);
    let flags = nodes[a].flags;
    let slot = nodes[a].slot;
    if (slot == NONE || (flags & (STALE_TILE | TILELESS)) != 0u || (flags & PRESENT) == 0u) {
        // No surface here, or none readable yet: at least as far as the leaf's own walls.
        let wall = min(within, vec3<f32>(1.0) - within);
        return max(min(min(wall.x, wall.y), wall.z) * row.side, abs(outside)) * scale;
    }
    let tiles = textureDimensions(atlas) / TILE_DIM;
    let tile = vec3<u32>(slot % tiles.x, (slot / tiles.x) % tiles.y, slot / (tiles.x * tiles.y));
    // Sample `i` sits at voxel `cell·16 − 1 + i`, so a block's corner is sample 1.
    let texel = vec3<f32>(tile * TILE_DIM) + vec3<f32>(1.5) + within * BLOCK_SAMPLES;
    let voxels = textureSampleLevel(atlas, atlas_sampler, texel / vec3<f32>(textureDimensions(atlas)), 0.0).x;
    return voxels * row.voxel * scale;
}

@compute @workgroup_size(4, 4, 4)
fn field_fill_main(@builtin(global_invocation_id) id: vec3<u32>) {
    if (any(id >= fill.size)) {
        return;
    }
    let t = fill.first + id;
    let w = fill.lo_render + (vec3<f32>(t) + vec3<f32>(0.5)) * fill.texel;
    var d = FIELD_CLAMP;
    for (var p = 0u; p < arrayLength(&planets); p++) {
        if ((planets[p].flags & P_ALIVE) == 0u) {
            continue;
        }
        d = min(d, planet_distance(p, w));
    }
    let at = (fill.wrap + t) % vec3<u32>(fill.side);
    textureStore(cascade, vec3<i32>(at), vec4<f32>(clamp(d, -FIELD_CLAMP, FIELD_CLAMP), 0.0, 0.0, 0.0));
}

// terrain_tiles.wgsl: a distant terrain face drawn finer than its mesh (#2067). Its tile holds
// 4 × 4 texels of layers and normal, painted by kooch_terrain's paint.wgsl with the outer ones on
// its edges, and a fragment reads them as if the face were nine.
// Appended after meshlet_terrain.wgsl wherever a surface is reconstructed.

const NO_TILE: u32 = 0xffffffffu;
// Mirrors `TILE_WORDS` in kooch_terrain's write.wgsl: a word a texel.
const FACE_TILE_WORDS: u32 = 16u;
// Tiles of a page: a meshlet's run on from its first one, and past the page's end in another.
const FACE_TILE_PAGE: u32 = 64u;

@group(1) @binding(8) var<storage, read> terrain_tiles: array<u32>;

// Where a fragment sits in its face's tile: the texels around it and how much of each it shows.
struct FacePoint {
    // The tile's first word; NO_TILE for a face without one.
    tile: u32,
    texels: vec3<u32>,
    shares: vec3<f32>,
}

// Meshlet `m`'s triangle `tri` at barycentrics `b`. A face is two triangles, corners 0 1 2 then
// 0 2 3, at (0,0), (1,0), (1,1) and (0,1) of its tile.
fn face_point(m: u32, desc: MeshletDescriptor, tri: u32, b: vec3<f32>) -> FacePoint {
    var out: FacePoint;
    out.tile = NO_TILE;
    if ((m & TERRAIN_MESHLET) == 0u || desc.tile == 0u) {
        return out;
    }
    let first = desc.tile - 1u;
    var tile = first + tri / 2u;
    if (tile / FACE_TILE_PAGE != first / FACE_TILE_PAGE) {
        tile = desc.tile_page + tile % FACE_TILE_PAGE;
    }
    out.tile = tile * FACE_TILE_WORDS;
    var at = vec2<f32>(b.y + b.z, b.z);
    if ((tri & 1u) == 1u) {
        at = vec2<f32>(b.y, b.y + b.z);
    }
    at = clamp(at, vec2<f32>(0.0), vec2<f32>(1.0)) * 3.0;
    let cell = min(vec2<u32>(at), vec2<u32>(2u));
    let f = at - vec2<f32>(cell);
    let t = cell.x + cell.y * 4u;
    // Split as the face is, from corner 0 to 2, so two faces blend the same along their edge.
    if (f.x >= f.y) {
        out.texels = vec3<u32>(t, t + 1u, t + 5u);
        out.shares = vec3<f32>(1.0 - f.x, f.x - f.y, f.y);
    } else {
        out.texels = vec3<u32>(t, t + 5u, t + 4u);
        out.shares = vec3<f32>(1.0 - f.y, f.x, f.y - f.x);
    }
    return out;
}

// Octahedral, 8 bits an axis: `pack_normal` in paint.wgsl.
fn texel_normal(word: u32) -> vec3<f32> {
    let p = (vec2<f32>(vec2<u32>(word, word >> 8u) & vec2<u32>(255u)) - 127.0) / 127.0;
    var n = vec3<f32>(p, 1.0 - abs(p.x) - abs(p.y));
    let fold = max(-n.z, 0.0);
    n.x += select(fold, -fold, n.x >= 0.0);
    n.y += select(fold, -fold, n.y >= 0.0);
    return normalize(n);
}

// The ground's normal there, in the mesh's space, not to unit length.
fn face_normal(at: FacePoint) -> vec3<f32> {
    var n = vec3<f32>(0.0);
    for (var k = 0u; k < 3u; k++) {
        n += texel_normal(terrain_tiles[at.tile + at.texels[k]]) * at.shares[k];
    }
    return n;
}

// The three texels' layers, each packed as a vertex's uv packs them (#1951): the tile's four ids,
// spread over its first five texels, and the texel's shares of them.
fn face_layers(at: FacePoint) -> array<vec2<f32>, 3> {
    var ids = 0u;
    for (var t = 0u; t < 5u; t++) {
        ids |= (terrain_tiles[at.tile + t] >> 28u) << (4u * t);
    }
    var out: array<vec2<f32>, 3>;
    for (var k = 0u; k < 3u; k++) {
        let shares = (terrain_tiles[at.tile + at.texels[k]] >> 16u) & 0xfffu;
        out[k] = vec2<f32>(f32(ids), f32(shares));
    }
    return out;
}

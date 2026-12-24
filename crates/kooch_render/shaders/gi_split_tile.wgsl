// What a tile of the screen asks the probes for (#2202): the surface of one of its pixels, and where
// its last ray hit.

// Words of a tile's hit, after the bins of every tile: where, in its body's space, then `hit_pack`.
const HIT_WORDS: u32 = 4u;
const HIT_COARSER: i32 = 2;
const HIT_SIDE: f32 = 8191.0;

// A tile's surface this frame.
struct TileSpot {
    seen: bool,
    world: vec3<f32>,
    normal: vec3<f32>,
    spot: Spot,
}

// Another pixel of the tile every frame, so what falls between tiles is seen within a few. The
// insert, the count and the ray all ask here, and get the same one.
fn tile_spot(tile: vec2<u32>) -> TileSpot {
    var out: TileSpot;
    let corner = tile * split.tiles.w;
    if any(corner >= split.size.xy) {
        return out;
    }
    let seed = mix_key(tile.y * split.tiles.x + tile.x);
    let random = vec2<u32>(seed, mix_key(seed)) + split.clock.x * vec2<u32>(3242174889u, 2447445413u);
    let within = ((random >> vec2<u32>(16u)) * split.tiles.w) >> vec2<u32>(16u);
    let pixel = min(corner + within, split.size.xy - vec2<u32>(1u));
    let depth = textureLoad(depth_tex, vec2<i32>(pixel), 0);
    if depth <= 0.0 {
        return out;
    }
    out.world = world_at(pixel, depth);
    out.normal = surface_normal(pixel);
    out.spot = spot_at(out.world, out.normal);
    out.seen = out.spot.lod.level >= 0;
    return out;
}

fn tile_keys(tile: vec2<u32>) -> vec2<u32> {
    let own = tile_spot(tile);
    if !own.seen {
        return vec2<u32>(SPLIT_NONE);
    }
    return spot_keys(own.spot);
}

fn hit_words(tile: vec2<u32>) -> u32 {
    return split.tiles.x * split.tiles.y * SPLIT_RECORD + (tile.y * split.tiles.x + tile.x) * HIT_WORDS;
}

struct TileHit {
    seen: bool,
    spot: Spot,
}

// The tile's hit of the last frame, on the frames it is its turn to bounce.
fn tile_hit(tile: vec2<u32>) -> TileHit {
    var out: TileHit;
    let every = ray_frame.lamps_at.y;
    if every == 0u || any(tile >= split.tiles.xy) {
        return out;
    }
    // A workgroup's tiles take their turn together: a lane left out costs as much as one that traces.
    if (mix_key((tile.y >> 3u) * split.tiles.x + (tile.x >> 3u)) + split.clock.x) % every != 0u {
        return out;
    }
    let at = hit_words(tile);
    let packed = records[at + 3u];
    let body = (packed >> 26u) & 15u;
    if (packed & 0x80000000u) == 0u || !body_stands(body) {
        return out;
    }
    let local = vec3<f32>(
        bitcast<f32>(records[at]),
        bitcast<f32>(records[at + 1u]),
        bitcast<f32>(records[at + 2u]),
    );
    let q = vec2<f32>(vec2<u32>(packed & 8191u, (packed >> 13u) & 8191u)) / HIT_SIDE;
    out.spot = Spot(local, octa_decode(q), body, lod_at(local, body));
    out.seen = out.spot.lod.level >= 0 && out.spot.lod.level + HIT_COARSER < SPLIT_LEVELS;
    return out;
}
